// SPDX-License-Identifier: GPL-3.0-or-later

//! File access for the viewer: a `memmap2` memory map of the whole file,
//! so opening costs nothing and only the pages actually shown or searched
//! are read by the kernel. The map is read-only; the hex editor writes
//! through a separate handle that is proven to be the open file
//! ([`Source::open_for_write`], see `hexedit`), never past the mapped
//! length, so its own writes cannot shrink the file under the map.
//!
//! # Files that change underneath (ruling)
//!
//! A mapped file that another process truncates makes every access to a
//! page past the new end raise `SIGBUS`, which would kill the process.
//!
//! 1. **SIGBUS handler (the actual protection, Linux).** [`Source::get`]
//!    hands out slices of the map that live for a whole row layout, index
//!    block or search chunk, so a truncation can always land while they
//!    are being read. A process-wide `SIGBUS` handler catches exactly
//!    that: for a `BUS_ADRERR` fault inside a registered viewer map, the
//!    page is replaced by an anonymous zero page (`mmap(MAP_FIXED)`) and
//!    the read resumes, returning zeros. Every other fault goes to the
//!    previously installed handler (Rust's stack overflow handler) or the
//!    default action, unchanged. Maps are registered in a table of
//!    [`MAX_MAPS`] slots; when it is full, opening is refused ("too many
//!    open viewers") rather than mapping without protection.
//! 2. **Size check (detection and clamping).** Every [`Source::get`]
//!    `fstat`s the open file first and never hands out bytes past its
//!    current size, so after a truncation no new reads touch the missing
//!    pages, and a shrunken (or grown) file sets [`Source::changed`]; the
//!    viewer shows that and F3 reloads. It does not protect reads already
//!    in flight; the handler does.
//!
//! Calling `mmap` in a signal handler is not formally async-signal-safe
//! in POSIX; on Linux it is a plain system call and this is an
//! established technique. A later alternative is a `pread`-based source
//! without a map (no signals at all, at the cost of copying).
//!
//! Only regular files are opened: directories, devices and FIFOs are
//! refused before opening (a FIFO would block), and the open itself uses
//! `O_NONBLOCK`. Empty files are not mapped at all.

use std::cell::Cell;
use std::fs::File;
use std::io;
use std::path::Path;

use memmap2::Mmap;

use crate::durable::Stamp;

/// Maps protected by the SIGBUS handler at the same time.
pub const MAX_MAPS: usize = 256;

/// The mapped file.
pub(crate) struct Source {
    file: Option<File>,
    map: Option<Mmap>,
    /// Size of the file when it was mapped (the map length).
    len: usize,
    /// The file as it was read (from the open file, not the path).
    stamp: Option<Stamp>,
    /// An access found the file size different from `len`.
    changed: Cell<bool>,
    /// Number of size checks (test hook).
    fstats: Cell<u64>,
    /// Registration with the SIGBUS backstop.
    slot: Option<usize>,
}

impl Source {
    pub(crate) fn open(path: &Path) -> io::Result<Source> {
        // Look before opening: opening a FIFO for reading blocks until a
        // writer appears, a device may have side effects.
        let meta = std::fs::metadata(path)?;
        if meta.is_dir() {
            return Err(io::Error::other("is a directory"));
        }
        if !meta.is_file() {
            return Err(io::Error::other("not a regular file"));
        }
        Source::from_file(open_nonblocking(path)?)
    }

    /// Maps the open `file` (a new map, a new stamp).
    fn from_file(file: File) -> io::Result<Source> {
        let meta = file.metadata()?;
        if meta.is_dir() {
            return Err(io::Error::other("is a directory"));
        }
        if !meta.is_file() {
            return Err(io::Error::other("not a regular file"));
        }
        let stamp = Stamp::content(&tzw_sys::Stat::from(&meta));
        let len =
            usize::try_from(meta.len()).map_err(|_| io::Error::other("file too large to map"))?;
        if len == 0 {
            return Ok(Source {
                file: Some(file),
                map: None,
                len: 0,
                stamp: Some(stamp),
                changed: Cell::new(false),
                fstats: Cell::new(0),
                slot: None,
            });
        }
        sigbus::install();
        // SAFETY: the map is read-only and private to this Source. Another
        // process may still change the file; truncation is handled as
        // described in the module docs, other changes only change the
        // bytes read (they are copied out and treated as plain data).
        let map = unsafe { Mmap::map(&file)? };
        let len = map.len();
        let Some(slot) = sigbus::register(map.as_ptr() as usize, len) else {
            // Never map without the backstop.
            return Err(io::Error::other(format!(
                "too many open viewers (at most {MAX_MAPS})"
            )));
        };
        let slot = Some(slot);
        Ok(Source {
            file: Some(file),
            map: Some(map),
            len,
            stamp: Some(stamp),
            changed: Cell::new(false),
            fstats: Cell::new(0),
            slot,
        })
    }

    /// A new map of the same open file (not of its path: whatever the
    /// path names now), with a new stamp. Used after the hex editor wrote
    /// to it.
    pub(crate) fn reopen(&self) -> io::Result<Source> {
        let file = self
            .file
            .as_ref()
            .ok_or_else(|| io::Error::other("no file"))?;
        Source::from_file(file.try_clone()?)
    }

    /// `Ok` while the open file is still as it was read (see
    /// [`Stamp::content`]; inode numbers are compared exactly: the open
    /// file keeps its inode, and its number, alive).
    pub(crate) fn check_unchanged(&self) -> io::Result<()> {
        let (Some(file), Some(stamp)) = (&self.file, &self.stamp) else {
            return Err(changed_since_read());
        };
        if self.changed() || !stamp.holds(&tzw_sys::Stat::from(&file.metadata()?), &|| false) {
            return Err(changed_since_read());
        }
        Ok(())
    }

    /// `Ok` while `path` (links followed, as when it was opened) names the
    /// open file, unchanged since it was read.
    pub(crate) fn check_path(&self, path: &Path) -> io::Result<()> {
        self.check_unchanged()?;
        let now = std::fs::metadata(path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => changed_since_read(),
            _ => e,
        })?;
        self.check_meta(&now)
    }

    fn check_meta(&self, now: &std::fs::Metadata) -> io::Result<()> {
        match &self.stamp {
            Some(s) if now.is_file() && s.holds(&tzw_sys::Stat::from(now), &|| false) => Ok(()),
            _ => Err(changed_since_read()),
        }
    }

    /// Opens `path` for writing in place, only if it is the open file as
    /// it was read. Links are followed as when the file was opened for
    /// reading; the identity of the handles is what counts. Never creates
    /// or truncates.
    ///
    /// 1. The path's status is checked (a quick refusal).
    /// 2. The path is opened with `O_PATH`, which opens no object (no
    ///    FIFO, device or terminal sees an open), and that handle's status
    ///    is checked: from here on it is the file that was read.
    /// 3. The write handle is opened through `/proc/self/fd/<O_PATH fd>`,
    ///    which reaches exactly that inode whatever the path names now.
    ///    Without `/proc` the path itself is opened (`O_NONBLOCK`,
    ///    `O_NOCTTY`); in the short window between 2 and that open a
    ///    swapped-in device or FIFO could then see an open, though never a
    ///    write.
    /// 4. The write handle's status is checked again (the proof), and the
    ///    read handle's.
    ///
    /// `before_open` runs between 1 and 2 (test hook).
    pub(crate) fn open_for_write(&self, path: &Path, before_open: fn(&Path)) -> io::Result<File> {
        self.check_path(path)?;
        before_open(path);
        let gone = |e: io::Error| match e.kind() {
            io::ErrorKind::NotFound => changed_since_read(),
            _ => e,
        };
        let handle = open_path_only(path).map_err(gone)?;
        self.check_meta(&handle.metadata()?)?;
        let f = match open_for_writing(&fd_path(&handle)) {
            Ok(f) => f,
            Err(e)
                if e.kind() == io::ErrorKind::NotFound && !Path::new("/proc/self/fd").is_dir() =>
            {
                open_for_writing(path).map_err(gone)?
            }
            Err(e) => return Err(e),
        };
        self.check_meta(&f.metadata()?)?;
        self.check_unchanged()?;
        Ok(f)
    }

    /// Marks the source as changed on disk (F3 reloads).
    pub(crate) fn mark_changed(&self) {
        self.changed.set(true);
    }

    /// Reads `buf.len()` bytes at `off` from the open file (not the map).
    pub(crate) fn read_exact_at(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        use std::os::unix::fs::FileExt;
        match &self.file {
            Some(f) => f.read_exact_at(buf, off),
            None => Err(io::Error::other("no file")),
        }
    }

    pub(crate) fn fstat_count(&self) -> u64 {
        self.fstats.get()
    }

    /// True for a file that reports no size but has content (as in /proc):
    /// nothing of it is mapped.
    pub(crate) fn has_unsized_content(&self) -> bool {
        use std::io::Read;
        self.len == 0
            && self
                .file
                .as_ref()
                .is_some_and(|mut f| !matches!(f.read(&mut [0]), Ok(0)))
    }

    /// Size of the mapped file.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// True once an access found the file shorter or longer than when it
    /// was mapped (or a page had to be replaced after a truncation).
    pub(crate) fn changed(&self) -> bool {
        self.changed.get() || self.slot.is_some_and(sigbus::was_hit)
    }

    /// Bytes that can be read safely right now: the map length, capped by
    /// the current file size.
    pub(crate) fn safe_len(&self) -> usize {
        let Some(file) = &self.file else {
            return 0;
        };
        self.fstats.set(self.fstats.get() + 1);
        match file.metadata() {
            Ok(m) => {
                let now = usize::try_from(m.len()).unwrap_or(usize::MAX);
                if now != self.len {
                    self.changed.set(true);
                }
                now.min(self.len)
            }
            Err(_) => {
                self.changed.set(true);
                0
            }
        }
    }

    /// Bytes `start..end`, cut to what can be read safely now (possibly
    /// empty).
    pub(crate) fn get(&self, start: usize, end: usize) -> &[u8] {
        let Some(map) = &self.map else {
            return &[];
        };
        let end = end.min(self.safe_len());
        if start >= end {
            return &[];
        }
        &map[start..end]
    }

    /// One byte, if it can be read safely.
    pub(crate) fn byte(&self, at: usize) -> Option<u8> {
        self.get(at, at.saturating_add(1)).first().copied()
    }

    /// Reads one byte of the map without the size check (test hook for
    /// the SIGBUS backstop). Out-of-map offsets read as 0.
    pub(crate) fn read_unchecked(&self, at: usize) -> u8 {
        match &self.map {
            // SAFETY: `at` is inside the map; a page made invalid by a
            // truncation is handled by the SIGBUS backstop.
            Some(map) if at < map.len() => unsafe { std::ptr::read_volatile(map.as_ptr().add(at)) },
            _ => 0,
        }
    }
}

/// Opens read-only; `O_NONBLOCK` keeps a file swapped for a FIFO between
/// the check and the open from blocking (regular files ignore it).
#[cfg(unix)]
fn open_nonblocking(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
}

/// Opens an existing file for writing: no `O_CREAT`, no `O_TRUNC`;
/// `O_NONBLOCK` and `O_NOCTTY` so that a FIFO or terminal swapped in after
/// the check neither blocks nor becomes the controlling terminal (the
/// handle is checked right after and dropped).
fn open_for_writing(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

/// An `O_PATH` handle of `path` (links followed): it names the inode
/// without opening the object.
fn open_path_only(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(path)
}

/// `/proc/self/fd/<fd>` of an open handle.
fn fd_path(f: &File) -> std::path::PathBuf {
    use std::os::fd::AsRawFd;
    format!("/proc/self/fd/{}", f.as_raw_fd()).into()
}

/// The reason a save is refused: the file is not the one that was read.
pub(crate) fn changed_since_read() -> io::Error {
    io::Error::other(CHANGED_SINCE_READ)
}

/// The text of [`changed_since_read`].
pub(crate) const CHANGED_SINCE_READ: &str = "the file changed on disk since it was read";

#[cfg(not(unix))]
fn open_nonblocking(path: &Path) -> io::Result<File> {
    File::open(path)
}

impl Drop for Source {
    fn drop(&mut self) {
        // Unregister before the map field is dropped (unmapped).
        if let Some(s) = self.slot.take() {
            sigbus::unregister(s);
        }
    }
}

#[cfg(target_os = "linux")]
mod sigbus {
    //! The process-wide SIGBUS backstop (see the module docs above).

    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Once, OnceLock};

    const SLOTS: usize = super::MAX_MAPS;

    static STARTS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
    static LENS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
    static HIT: [AtomicBool; SLOTS] = [const { AtomicBool::new(false) }; SLOTS];
    static PAGE: AtomicUsize = AtomicUsize::new(4096);
    static PREVIOUS: OnceLock<libc::sigaction> = OnceLock::new();
    static INSTALL: Once = Once::new();

    /// Installs the handler once per process.
    pub(super) fn install() {
        INSTALL.call_once(|| {
            // SAFETY: plain libc calls with valid, zero-initialised structs.
            unsafe {
                let page = libc::sysconf(libc::_SC_PAGESIZE);
                if page > 0 {
                    PAGE.store(page as usize, Ordering::Relaxed);
                }
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = handler as *const () as usize;
                action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                libc::sigemptyset(&mut action.sa_mask);
                let mut previous: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(libc::SIGBUS, &action, &mut previous) == 0 {
                    let _ = PREVIOUS.set(previous);
                }
            }
        });
    }

    /// Registers a mapped range; `None` if all slots are taken (the size
    /// check still applies then).
    pub(super) fn register(start: usize, len: usize) -> Option<usize> {
        for i in 0..SLOTS {
            if STARTS[i]
                .compare_exchange(0, usize::MAX, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
            {
                HIT[i].store(false, Ordering::Relaxed);
                LENS[i].store(len, Ordering::Release);
                STARTS[i].store(start, Ordering::Release);
                return Some(i);
            }
        }
        None
    }

    pub(super) fn unregister(slot: usize) {
        LENS[slot].store(0, Ordering::Release);
        STARTS[slot].store(0, Ordering::Release);
    }

    pub(super) fn was_hit(slot: usize) -> bool {
        HIT[slot].load(Ordering::Acquire)
    }

    extern "C" fn handler(sig: libc::c_int, info: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
        // SAFETY: the kernel passes a valid siginfo for SA_SIGINFO handlers.
        let (addr, code) = unsafe { ((*info).si_addr() as usize, (*info).si_code) };
        let page = PAGE.load(Ordering::Relaxed);
        // Only "nonexistent physical address" (access past the end of the
        // file) is ours; other bus errors are chained.
        let ours = code == libc::BUS_ADRERR;
        for i in 0..SLOTS {
            if !ours {
                break;
            }
            let start = STARTS[i].load(Ordering::Acquire);
            let len = LENS[i].load(Ordering::Acquire);
            if start == 0 || start == usize::MAX || addr < start || addr - start >= len {
                continue;
            }
            let at = addr & !(page - 1);
            // SAFETY: replaces one page of our own read-only map with a
            // zero page; mmap is a plain system call on Linux.
            let r = unsafe {
                libc::mmap(
                    at as *mut libc::c_void,
                    page,
                    libc::PROT_READ,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED,
                    -1,
                    0,
                )
            };
            if r != libc::MAP_FAILED {
                HIT[i].store(true, Ordering::Release);
                return;
            }
        }
        // Not ours: hand over to the previous handler or the default.
        if let Some(prev) = PREVIOUS.get() {
            let f = prev.sa_sigaction;
            if f != libc::SIG_DFL && f != libc::SIG_IGN {
                // SAFETY: the previous handler was installed with these
                // signatures (SA_SIGINFO decides which).
                unsafe {
                    if prev.sa_flags & libc::SA_SIGINFO != 0 {
                        let f: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) =
                            std::mem::transmute(f);
                        f(sig, info, ctx);
                    } else {
                        let f: extern "C" fn(libc::c_int) = std::mem::transmute(f);
                        f(sig);
                    }
                }
                return;
            }
        }
        // Default action: restore it; the faulting access repeats and
        // terminates the process as it would have without us.
        // SAFETY: plain libc call with a zero-initialised struct.
        unsafe {
            let mut dfl: libc::sigaction = std::mem::zeroed();
            dfl.sa_sigaction = libc::SIG_DFL;
            libc::sigaction(libc::SIGBUS, &dfl, std::ptr::null_mut());
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod sigbus {
    //! No backstop on other systems: only the size check applies.
    pub(super) fn install() {}
    pub(super) fn register(_start: usize, _len: usize) -> Option<usize> {
        Some(0)
    }
    pub(super) fn unregister(_slot: usize) {}
    pub(super) fn was_hit(_slot: usize) -> bool {
        false
    }
}
