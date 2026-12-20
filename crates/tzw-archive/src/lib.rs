// SPDX-License-Identifier: GPL-3.0-or-later

//! TZreeWin archive handling: listing, safe extraction and creation of
//! ZIP, TAR (plain, gzip, xz, bzip2) and 7z archives with pure-Rust
//! libraries.
//!
//! The format specific code sits behind [`ArchiveBackend`] (one per
//! container: `zip`, `tar`, `sevenz`), so the libraries can later be
//! replaced (e.g. by libarchive) without touching the callers. Everything
//! that touches the destination of an extraction lives in `safe` and is
//! shared by all backends; the backends never write to the disk while
//! extracting, they only hand out members and their data.
//!
//! # Safety model of [`extract_with`]
//! - Member names are raw bytes and are checked by [`safe_member_path`]:
//!   empty names, NUL bytes, names over [`MAX_NAME_LEN`] bytes or
//!   [`MAX_NAME_DEPTH`] components, absolute paths, drive prefixes (`C:`
//!   alone or before `/` or `\`) and any `..` component (with `/` *or* `\`
//!   read as a separator) are refused with [`ArchiveError::UnsafePath`]
//!   (or, with [`ExtractOptions::skip_unsafe`], left out and counted). All
//!   names are checked in a first pass before anything is written (for
//!   TAR that pass reads the whole archive); the same pass works out the
//!   selection ([`extract_picks`]: exact files, whole branches, the last
//!   member of a path wins). A backslash in an otherwise safe name is
//!   part of the file name (a ZIP made on Windows with `a\b.txt` names
//!   gives one file `a\b.txt`).
//! - Symbolic links, devices, FIFOs and other special members are never
//!   created; they are skipped and listed in [`ExtractReport::skipped`].
//!   A hard link member is never created as a link either: if its target
//!   (a safe name) was written as a regular file earlier in the same run,
//!   it becomes an independent copy of that file (subject to the same
//!   conflict policy and size cap); otherwise it is skipped with the
//!   reason. So no member can make a later member escape the destination.
//! - The destination is opened once; every directory below it is entered
//!   with `openat(O_NOFOLLOW | O_DIRECTORY)`, so a symlink that already
//!   exists inside the destination is never followed (the member fails).
//! - Files are written to a fresh temporary file (`O_CREAT | O_EXCL |
//!   O_NOFOLLOW`) and renamed into place: without replacing anything
//!   (`renameat2(RENAME_NOREPLACE)`) unless the [`Conflict`] policy decided
//!   to replace an existing file. A cancelled or failed member leaves no
//!   partial file behind.
//! - Modes are reduced to the permission bits (`& 0o777`, no setuid,
//!   setgid or sticky bit) and the umask applies; directories are created
//!   with `0o755` (minus the umask).
//! - Resource use is bounded: data is copied in 64 KiB chunks with the
//!   [`Cancel`] check between chunks, and every read of the archive file
//!   and of a decompressed stream checks it too (a stop or deadline takes
//!   effect inside a member, also while only listing); the total size
//!   written is capped by [`ExtractOptions::max_bytes`] or, by default, by
//!   the free space of the destination's file system at the start minus a
//!   headroom of min(max(5 %, 1 GiB), 10 %) ([`space_limit`]), where every created
//!   file and directory costs at least one block (`f_frsize`) besides its
//!   data, and the free inodes minus max(5 %, [`INODE_HEADROOM_MIN`])
//!   ([`inode_limit`]) bound how many files and directories are created
//!   (exceeding either is
//!   [`ArchiveError::NoSpace`], "not enough free space left for
//!   extraction, stopped": the members completed so far stay, the partial
//!   one is removed), which stops decompression bombs; no buffer is ever
//!   sized from a length read from the archive; decoder memory is limited
//!   (`MEMORY_LIMIT` for extraction; listing parses 7z headers under
//!   [`LIST_MEMORY_LIMIT`]); creating directories checks [`Cancel`] at every
//!   level.
//!
//! # Names
//! Member names are bytes (Unix file names). ZIP: names with the UTF-8
//! flag or that are valid UTF-8 are used as they are; other names are
//! taken as raw bytes, not decoded from CP437 (ruling: on Linux such names
//! come from Unix tools with a legacy 8-bit locale far more often than
//! from DOS, and raw bytes never lose information). 7z stores UTF-16, so
//! non-UTF-8 file names cannot be put into a 7z archive (they are skipped
//! with a warning by [`create_with`]).

mod safe;
mod sevenz;
mod tar;
mod zip;

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

pub use safe::safe_member_path;

/// Decoder memory limit (dictionary sizes of LZMA/LZMA2/xz, 7z headers).
pub const MEMORY_LIMIT: usize = 512 * 1024 * 1024;

/// Most members [`list`] and the extraction accept from one archive.
pub const MAX_ENTRIES: usize = 2_000_000;

/// Size of the copy buffer; the cancel check runs between chunks.
pub const CHUNK: usize = 64 * 1024;

/// Longest member name accepted (bytes); longer ones are
/// [`ArchiveError::UnsafePath`] when listing, extracting and creating.
pub const MAX_NAME_LEN: usize = 4096;

/// Most path components in a member name; deeper ones are
/// [`ArchiveError::UnsafePath`] like overlong names.
pub const MAX_NAME_DEPTH: usize = 128;

/// Most name bytes [`list`] collects in total (all members together)
/// before giving [`ArchiveError::TooManyEntries`].
pub const MAX_LIST_NAME_BYTES: usize = 256 * 1024 * 1024;

/// Archive formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarBz2,
    SevenZ,
    /// Recognised (extension or magic) but not supported: there is no free
    /// RAR library. [`list`], [`extract`] return
    /// [`ArchiveError::Unsupported`], [`create`] too.
    Rar,
}

impl Format {
    /// All formats [`create`] can write, in the order the UI cycles them.
    pub const WRITABLE: [Format; 6] = [
        Format::Zip,
        Format::Tar,
        Format::TarGz,
        Format::TarXz,
        Format::TarBz2,
        Format::SevenZ,
    ];

    /// The usual file name extension (without the leading dot).
    pub fn extension(self) -> &'static str {
        match self {
            Format::Zip => "zip",
            Format::Tar => "tar",
            Format::TarGz => "tar.gz",
            Format::TarXz => "tar.xz",
            Format::TarBz2 => "tar.bz2",
            Format::SevenZ => "7z",
            Format::Rar => "rar",
        }
    }

    /// Short name for messages ("ZIP", "TAR.GZ").
    pub fn name(self) -> &'static str {
        match self {
            Format::Zip => "ZIP",
            Format::Tar => "TAR",
            Format::TarGz => "TAR.GZ",
            Format::TarXz => "TAR.XZ",
            Format::TarBz2 => "TAR.BZ2",
            Format::SevenZ => "7Z",
            Format::Rar => "RAR",
        }
    }

    pub fn is_supported(self) -> bool {
        self != Format::Rar
    }

    /// The format a file name's extension stands for (case-insensitive):
    /// `.zip`, `.tar`, `.tar.gz`/`.tgz`, `.tar.xz`/`.txz`,
    /// `.tar.bz2`/`.tbz2`/`.tbz`, `.7z`, `.rar`.
    pub fn from_name(name: &OsStr) -> Option<Format> {
        let lower = name.as_bytes().to_ascii_lowercase();
        let ends = |s: &str| lower.ends_with(s.as_bytes()) && lower.len() > s.len();
        if ends(".tar.gz") || ends(".tgz") {
            Some(Format::TarGz)
        } else if ends(".tar.xz") || ends(".txz") {
            Some(Format::TarXz)
        } else if ends(".tar.bz2") || ends(".tbz2") || ends(".tbz") {
            Some(Format::TarBz2)
        } else if ends(".tar") {
            Some(Format::Tar)
        } else if ends(".zip") {
            Some(Format::Zip)
        } else if ends(".7z") {
            Some(Format::SevenZ)
        } else if ends(".rar") {
            Some(Format::Rar)
        } else {
            None
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One member as [`list`] reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntry {
    /// The member name as stored (bytes, `/`-separated, trailing `/` of
    /// directories removed). Not checked: use [`safe_member_path`] before
    /// touching the disk with it.
    pub path: PathBuf,
    pub size: u64,
    /// `UNIX_EPOCH` if the archive has no time for the member.
    pub mtime: SystemTime,
    pub is_dir: bool,
    pub kind: EntryKind,
}

/// What a member is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
    Hardlink,
    /// Device, FIFO, sparse or another special member.
    Other,
}

/// Errors of this crate. Public functions return `io::Error`s that carry
/// one of these; get it back with [`ArchiveError::of`].
#[derive(Debug)]
pub enum ArchiveError {
    /// A member name that would leave the destination (or is malformed).
    /// Holds the raw name.
    UnsafePath(PathBuf),
    /// The archive is damaged or not of the expected format.
    Corrupt(String),
    /// A format or feature that is not supported (RAR, encryption, ...).
    Unsupported(String),
    /// The output archive already exists (and replacing it was not asked
    /// for).
    Exists(PathBuf),
    /// Extraction would write more than [`ExtractOptions::max_bytes`].
    TooLarge(u64),
    /// Too many members (see [`MAX_ENTRIES`]).
    TooManyEntries,
    /// Extraction stopped to keep free space on the destination's file
    /// system (see [`space_limit`]). Holds the limit in bytes.
    NoSpace(u64),
    /// The [`Cancel`] check said stop.
    Cancelled,
    Io(io::Error),
}

impl ArchiveError {
    /// The [`ArchiveError`] inside an error returned by this crate.
    pub fn of(e: &io::Error) -> Option<&ArchiveError> {
        e.get_ref()?.downcast_ref::<ArchiveError>()
    }

    /// True if `e` reports a cancellation.
    pub fn is_cancelled(e: &io::Error) -> bool {
        matches!(ArchiveError::of(e), Some(ArchiveError::Cancelled))
    }
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArchiveError::UnsafePath(p) => {
                write!(f, "unsafe member name refused: {}", p.display())
            }
            ArchiveError::Corrupt(m) => write!(f, "damaged archive: {m}"),
            ArchiveError::Unsupported(m) => write!(f, "{m}"),
            ArchiveError::Exists(p) => write!(f, "{} already exists", p.display()),
            ArchiveError::TooLarge(n) => {
                write!(
                    f,
                    "extraction stopped: more than {n} bytes (not enough space)"
                )
            }
            ArchiveError::TooManyEntries => write!(f, "too many members"),
            ArchiveError::NoSpace(_) => {
                write!(f, "not enough free space left for extraction, stopped")
            }
            ArchiveError::Cancelled => write!(f, "cancelled"),
            ArchiveError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ArchiveError {}

impl From<ArchiveError> for io::Error {
    fn from(e: ArchiveError) -> io::Error {
        let kind = match &e {
            ArchiveError::Io(inner) => {
                // Keep plain I/O errors as they are, unless they carry ours.
                if ArchiveError::of(inner).is_some() {
                    return match e {
                        ArchiveError::Io(inner) => inner,
                        _ => unreachable!(),
                    };
                }
                inner.kind()
            }
            ArchiveError::UnsafePath(_) | ArchiveError::Corrupt(_) => io::ErrorKind::InvalidData,
            ArchiveError::Unsupported(_) => io::ErrorKind::Unsupported,
            ArchiveError::Exists(_) => io::ErrorKind::AlreadyExists,
            ArchiveError::TooLarge(_) | ArchiveError::NoSpace(_) => io::ErrorKind::StorageFull,
            ArchiveError::TooManyEntries => io::ErrorKind::InvalidData,
            ArchiveError::Cancelled => io::ErrorKind::Other,
        };
        io::Error::new(kind, e)
    }
}

pub(crate) fn corrupt(msg: impl fmt::Display) -> io::Error {
    ArchiveError::Corrupt(msg.to_string()).into()
}

pub(crate) fn unsupported(msg: impl Into<String>) -> io::Error {
    ArchiveError::Unsupported(msg.into()).into()
}

pub(crate) fn cancelled() -> io::Error {
    ArchiveError::Cancelled.into()
}

/// A stop request, checked between members and between data chunks.
///
/// Implemented for `AtomicBool`, for closures `Fn() -> bool` and by the
/// caller's own token types (tzw-core implements it for its
/// `CancelToken`, so this crate does not depend on tzw-core).
pub trait Cancel {
    fn is_cancelled(&self) -> bool;
}

impl Cancel for AtomicBool {
    fn is_cancelled(&self) -> bool {
        self.load(Ordering::Relaxed)
    }
}

impl<F: Fn() -> bool> Cancel for F {
    fn is_cancelled(&self) -> bool {
        self()
    }
}

/// Never cancels.
pub struct NoCancel;

impl Cancel for NoCancel {
    fn is_cancelled(&self) -> bool {
        false
    }
}

/// What to do when a member's target already exists (the vocabulary of
/// the copy/move "Automatically replace existing files?" menu).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Conflict {
    /// Leave the existing file alone and report it in
    /// [`ExtractReport::conflicts`] (no prompt inside the extraction).
    #[default]
    Ask,
    /// Replace existing files (never a directory).
    Overwrite,
    /// Leave existing files alone (counted as skipped).
    Skip,
    /// Replace only files older than the member.
    Newer,
    /// Replace files with a different size or time.
    Diff,
    /// Extract under the next free numbered name, `name(2).ext`.
    Rename,
}

/// Options of [`extract_with`].
#[derive(Debug, Clone, Default)]
pub struct ExtractOptions {
    pub conflict: Conflict,
    /// Leave members with an unsafe name out (they are counted in
    /// [`ExtractReport::unsafe_names`] and never written) instead of
    /// refusing the whole archive with [`ArchiveError::UnsafePath`]
    /// (the default). For an archive browsed as a tree, which shows only
    /// the safe names.
    pub skip_unsafe: bool,
    /// Most bytes to write in total. `None`: the free space of the
    /// destination file system at the start (statvfs).
    pub max_bytes: Option<u64>,
    /// Free space provider `(available, total)` bytes for the destination
    /// (default: `statvfs`); a test hook.
    pub space_probe: Option<SpaceProbe>,
}

/// What a file system has left (statvfs).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Space {
    /// Bytes available to an unprivileged user.
    pub avail: u64,
    /// Size of the file system in bytes.
    pub total: u64,
    /// Block size (`f_frsize`): the least a file or directory costs.
    pub block: u64,
    /// Inodes available to an unprivileged user (`f_favail`).
    pub files_avail: u64,
    /// All inodes (`f_files`); 0 means not reported (no inode limit).
    pub files_total: u64,
}

/// Free space provider for the file system of a path, `None` if unknown.
pub type SpaceProbe = fn(&Path) -> Option<Space>;

/// Inodes always left free: at least this many ...
pub const INODE_HEADROOM_MIN: u64 = 10_000;

/// ... or this percentage of all inodes, whichever is more.
pub const INODE_HEADROOM_PERCENT: u64 = 5;

/// Most files and directories an extraction may create given the free
/// inodes: `available` minus the inode headroom (never below zero);
/// unlimited if the file system reports no inode count (`total` 0).
pub fn inode_limit(available: u64, total: u64) -> u64 {
    if total == 0 {
        return u64::MAX;
    }
    let headroom = (total / 100)
        .saturating_mul(INODE_HEADROOM_PERCENT)
        .max(INODE_HEADROOM_MIN);
    available.saturating_sub(headroom)
}

/// Memory limit for parsing an archive's header while *listing* (V runs
/// on the UI thread): 7z headers (with their entry table) needing more
/// are refused with an error. Extraction (a background job) keeps
/// [`MEMORY_LIMIT`], which also bounds the 7z decoder dictionaries.
/// (sevenz-rust2 0.28 keeps its entry-count limit crate-private; its
/// header memory limit charges the entry table and bounds it instead.)
pub const LIST_MEMORY_LIMIT: usize = 64 * 1024 * 1024;

/// Free space always left on the destination's file system: at least
/// this many bytes ...
pub const HEADROOM_MIN: u64 = 1 << 30;
/// ... or this percentage of the file system, whichever is more ...
pub const HEADROOM_PERCENT: u64 = 5;
/// ... but never more than this percentage of the file system (small
/// media would otherwise keep half of their size or more free).
pub const HEADROOM_MAX_PERCENT: u64 = 10;

/// Most bytes an extraction may write given the free space: `available`
/// minus the headroom min(max(5 %, 1 GiB), 10 %) of the file system
/// (never below zero).
pub fn space_limit(available: u64, total: u64) -> u64 {
    let headroom = (total / 100)
        .saturating_mul(HEADROOM_PERCENT)
        .max(HEADROOM_MIN)
        .min((total / 100).saturating_mul(HEADROOM_MAX_PERCENT));
    available.saturating_sub(headroom)
}

/// Progress of a running extraction or creation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// Members handled so far (while checking: members checked).
    pub entries: u64,
    /// Bytes of member data handled so far.
    pub bytes: u64,
    /// The member (extraction, its safe path; the raw name of an unsafe
    /// one) or source file (creation) just handled.
    pub path: PathBuf,
    /// What happened to it.
    pub step: Step,
}

/// What a [`Progress`] report is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Extraction: the names are checked and the selection is worked out
    /// before anything is written (nothing written yet).
    Checking,
    /// Extraction: a member that is not extracted because it is not
    /// selected, has an unsafe name that is skipped, or is replaced by a
    /// later member of the same name.
    Unselected,
    /// Extraction: a selected file member that was written.
    Extracted,
    /// Extraction: a selected directory member that was made or entered.
    Made,
    /// Extraction: a selected member that was not written (skipped,
    /// conflict or failure; the report says which).
    NotExtracted,
    /// Creation: a source about to be stored.
    Stored,
}

/// Outcome of [`extract_with`] (all paths relative to the destination).
#[derive(Debug, Default)]
pub struct ExtractReport {
    /// Files written.
    pub files: Vec<PathBuf>,
    /// Directories created or entered by directory members.
    pub dirs: Vec<PathBuf>,
    /// Members not extracted on purpose: links, special files, encrypted
    /// members, members left alone by [`Conflict::Skip`]/`Newer`/`Diff`.
    pub skipped: Vec<(PathBuf, String)>,
    /// Members whose target existed under [`Conflict::Ask`].
    pub conflicts: Vec<PathBuf>,
    /// Members that failed (the extraction went on with the next one).
    pub failed: Vec<(PathBuf, io::Error)>,
    /// Bytes written.
    pub bytes: u64,
    /// First components of every path written (to refresh a file list).
    pub top_level: Vec<PathBuf>,
    /// Members left out for an unsafe name ([`ExtractOptions::skip_unsafe`]).
    pub unsafe_names: usize,
}

/// Options of [`create_with`].
#[derive(Debug, Clone, Default)]
pub struct CreateOptions {
    /// Replace an existing output file (atomically, at the end).
    pub overwrite: bool,
}

/// Outcome of [`create_with`].
#[derive(Debug, Default)]
pub struct CreateReport {
    /// Sources stored (files and directories).
    pub added: Vec<PathBuf>,
    /// Sources not stored: symlinks, special files, duplicate or
    /// unrepresentable names (source path, reason).
    pub skipped: Vec<(PathBuf, String)>,
}

/// One member as a backend hands it out.
#[derive(Debug, Clone)]
pub struct Member {
    /// The member's place in the archive's own order, counted from 0 (the
    /// order [`ArchiveBackend::list`] hands the members out in). `read`
    /// gives a member the same index even where it hands the members out
    /// in another order (7z: by block, members without data last).
    pub index: usize,
    /// Raw name bytes as stored (may be unsafe).
    pub name: Vec<u8>,
    pub kind: EntryKind,
    pub size: u64,
    pub mtime: Option<SystemTime>,
    /// Unix mode (permission bits) if the archive has one.
    pub mode: Option<u32>,
    /// Encrypted data the backend cannot read.
    pub encrypted: bool,
    /// The target name of a hard link member (raw, may be unsafe).
    pub link: Option<Vec<u8>>,
}

/// Visitor decision for [`ArchiveBackend::read`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Stop,
}

/// A source prepared for [`ArchiveBackend::write`]: already checked by
/// [`create_with`] (regular file or directory, safe relative name).
#[derive(Debug, Clone)]
pub struct Source {
    pub path: PathBuf,
    /// In-archive name, `/`-separated, relative, without trailing `/`.
    pub name: Vec<u8>,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: SystemTime,
    pub mode: u32,
    /// Device and inode at preparation (the file opened must be the same).
    pub dev: u64,
    pub ino: u64,
}

/// The format specific part. Backends read members and write archives;
/// they never write extracted data themselves.
pub trait ArchiveBackend {
    /// Calls `visit` with every member in archive order. `data` reads the
    /// member's content (nothing for non-files); a visitor may leave it
    /// unread.
    ///
    /// `cancel` is checked on every read of the archive file (and of the
    /// decompressed stream), so a stop or deadline takes effect inside a
    /// member too, not only between members.
    fn read(
        &self,
        archive: &Path,
        cancel: &dyn Cancel,
        visit: &mut dyn FnMut(&Member, &mut dyn Read) -> io::Result<Flow>,
    ) -> io::Result<()>;

    /// Calls `visit` with every member without their data. The default
    /// goes through [`ArchiveBackend::read`] (a full pass for streams).
    fn list(
        &self,
        archive: &Path,
        cancel: &dyn Cancel,
        visit: &mut dyn FnMut(&Member) -> io::Result<Flow>,
    ) -> io::Result<()> {
        self.read(archive, cancel, &mut |m, _| visit(m))
    }

    /// True if [`ArchiveBackend::list`] is cheap
    /// (a central directory), so extraction checks every name first.
    fn cheap_listing(&self) -> bool;

    /// Writes `sources` as a new archive into `out` (an empty file).
    /// `open` opens a source for reading (checked, cancellable).
    fn write<'a>(&self, out: File, sources: &[Source], open: &mut SourceOpen<'a>)
        -> io::Result<()>;
}

/// A reader that checks a [`Cancel`] before every read: wraps the archive
/// file and decompressed streams so a deadline or stop also ends a long
/// read inside one member.
pub(crate) struct Guarded<'c, R> {
    pub(crate) inner: R,
    pub(crate) cancel: &'c dyn Cancel,
}

impl<'c, R> Guarded<'c, R> {
    pub(crate) fn new(inner: R, cancel: &'c dyn Cancel) -> Self {
        Guarded { inner, cancel }
    }
}

impl<R: Read> Read for Guarded<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(cancelled());
        }
        self.inner.read(buf)
    }
}

impl<R: Seek> Seek for Guarded<'_, R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.inner.seek(pos)
    }
}

/// The backend of `format`.
pub fn backend(format: Format) -> io::Result<Box<dyn ArchiveBackend>> {
    backend_with(format, MEMORY_LIMIT)
}

/// The backend of `format` with `memory_limit` (bytes) for headers and
/// decoders where the library supports one (7z).
fn backend_with(format: Format, memory_limit: usize) -> io::Result<Box<dyn ArchiveBackend>> {
    Ok(match format {
        Format::Zip => Box::new(zip::ZipBackend),
        Format::Tar | Format::TarGz | Format::TarXz | Format::TarBz2 => {
            Box::new(tar::TarBackend(format))
        }
        Format::SevenZ => Box::new(sevenz::SevenZBackend { memory_limit }),
        Format::Rar => return Err(rar_unsupported()),
    })
}

fn rar_unsupported() -> io::Error {
    unsupported("RAR archives are not supported (no free RAR library)")
}

// -- detection ----------------------------------------------------------------

/// The archive format of `path`, by its first bytes (magic) and, if they
/// say nothing, by its extension ([`Format::from_name`]). Magic wins over
/// the extension. Compressed data (gzip, xz, bzip2) counts as a TAR
/// archive only if it decompresses to a TAR header or its name says
/// `.tar.*`/`.t?z`. RAR is recognised (to say it is not supported).
pub fn detect(path: &Path) -> Option<Format> {
    let by_name = path.file_name().and_then(Format::from_name);
    let mut head = Vec::new();
    if let Ok(f) = File::open(path) {
        let _ = f.take(512).read_to_end(&mut head);
    }
    match detect_magic(&head) {
        Magic::Format(f) => Some(f),
        Magic::Compressed(f) => {
            if by_name == Some(f) || decompresses_to_tar(path, f) {
                Some(f)
            } else {
                None
            }
        }
        Magic::Unknown => by_name.filter(|_| head.is_empty() || !looks_like_other(&head)),
    }
}

enum Magic {
    Format(Format),
    Compressed(Format),
    Unknown,
}

fn detect_magic(head: &[u8]) -> Magic {
    let starts = |m: &[u8]| head.starts_with(m);
    if starts(b"PK\x03\x04") || starts(b"PK\x05\x06") || starts(b"PK\x07\x08") {
        Magic::Format(Format::Zip)
    } else if starts(b"7z\xBC\xAF\x27\x1C") {
        Magic::Format(Format::SevenZ)
    } else if starts(b"Rar!\x1A\x07") {
        Magic::Format(Format::Rar)
    } else if starts(&[0x1F, 0x8B]) {
        Magic::Compressed(Format::TarGz)
    } else if starts(&[0xFD, b'7', b'z', b'X', b'Z', 0]) {
        Magic::Compressed(Format::TarXz)
    } else if starts(b"BZh") {
        Magic::Compressed(Format::TarBz2)
    } else if tar::is_tar_header(head) {
        Magic::Format(Format::Tar)
    } else {
        Magic::Unknown
    }
}

/// Some other well-known binary type the extension must not override
/// (only a few cheap checks: an all-zero block may be an empty tar).
fn looks_like_other(head: &[u8]) -> bool {
    head.len() >= 4 && head.iter().any(|&b| b != 0) && !tar::is_tar_header(head)
}

fn decompresses_to_tar(path: &Path, f: Format) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let Ok(r) = tar::decoder(f, io::BufReader::new(file)) else {
        return false;
    };
    let mut head = Vec::new();
    let _ = r.take(512).read_to_end(&mut head);
    tar::is_tar_header(&head)
}

fn supported_format(path: &Path) -> io::Result<Format> {
    if fs::metadata(path)?.len() == 0 {
        return Err(corrupt("empty file"));
    }
    match detect(path) {
        Some(Format::Rar) => Err(rar_unsupported()),
        Some(f) => Ok(f),
        None => Err(unsupported(format!(
            "{} is not a supported archive",
            path.display()
        ))),
    }
}

// -- listing -------------------------------------------------------------------

/// All members of the archive at `path` (format by [`detect`]).
pub fn list(path: &Path) -> io::Result<Vec<ArchiveEntry>> {
    list_with(path, &NoCancel)
}

/// [`list`] that stops with [`ArchiveError::Cancelled`] when `cancel`
/// says so; the entries found until then are returned in the `Err` case
/// through [`list_partial`].
pub fn list_with(path: &Path, cancel: &dyn Cancel) -> io::Result<Vec<ArchiveEntry>> {
    let (entries, res) = list_partial(path, cancel);
    res.map(|()| entries)
}

/// Lists as far as possible: the entries read and the error, if any (a
/// damaged tail or a cancellation still yields the members before it).
pub fn list_partial(path: &Path, cancel: &dyn Cancel) -> (Vec<ArchiveEntry>, io::Result<()>) {
    let mut out = Vec::new();
    let mut name_bytes = 0usize;
    let res = for_each_entry(path, cancel, &mut |e| {
        if out.len() >= MAX_ENTRIES {
            return Err(ArchiveError::TooManyEntries.into());
        }
        name_bytes = name_bytes.saturating_add(e.path.as_os_str().len());
        if name_bytes > MAX_LIST_NAME_BYTES {
            return Err(ArchiveError::TooManyEntries.into());
        }
        out.push(e);
        Ok(Flow::Continue)
    });
    (out, res)
}

/// Calls `visit` with each member of the archive in order, without
/// collecting them (the caller decides what to keep). Names longer than
/// [`MAX_NAME_LEN`] or deeper than [`MAX_NAME_DEPTH`] stop the listing
/// with [`ArchiveError::UnsafePath`]; `cancel` is checked between members
/// and on every read of the archive (see [`ArchiveBackend::read`]), and
/// a stop gives [`ArchiveError::Cancelled`].
pub fn for_each_entry(
    path: &Path,
    cancel: &dyn Cancel,
    visit: &mut dyn FnMut(ArchiveEntry) -> io::Result<Flow>,
) -> io::Result<()> {
    for_each_entry_limited(path, cancel, LIST_MEMORY_LIMIT, visit)
}

/// [`for_each_entry`] with another header memory limit (bytes) than
/// [`LIST_MEMORY_LIMIT`].
pub fn for_each_entry_limited(
    path: &Path,
    cancel: &dyn Cancel,
    memory_limit: usize,
    visit: &mut dyn FnMut(ArchiveEntry) -> io::Result<Flow>,
) -> io::Result<()> {
    let res = (|| {
        let format = supported_format(path)?;
        let be = backend_with(format, memory_limit)?;
        be.list(path, cancel, &mut |m| {
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            safe::check_name_bounds(&m.name)?;
            visit(entry_of(m))
        })
    })();
    match res {
        Err(_) if cancel.is_cancelled() => Err(cancelled()),
        r => r,
    }
}

/// Calls `visit` with each member as the backend hands it out (raw name
/// bytes, kind, size, time, mode, encryption), in archive order and
/// without its data. Unlike [`for_each_entry`] the names are *not*
/// checked: an overlong or too deep name does not stop the listing, so a
/// caller that shows the members (the archive tree) can leave out the
/// unsafe ones and go on. Such a caller must check every name with
/// [`safe_member_path`] before it uses it. Header memory is limited by
/// [`LIST_MEMORY_LIMIT`]; `cancel` is checked between members and on
/// every read of the archive, a stop gives [`ArchiveError::Cancelled`].
pub fn for_each_member(
    path: &Path,
    cancel: &dyn Cancel,
    visit: &mut dyn FnMut(&Member) -> io::Result<Flow>,
) -> io::Result<()> {
    let res = (|| {
        let format = supported_format(path)?;
        let be = backend_with(format, LIST_MEMORY_LIMIT)?;
        be.list(path, cancel, &mut |m| {
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            visit(m)
        })
    })();
    match res {
        Err(_) if cancel.is_cancelled() => Err(cancelled()),
        r => r,
    }
}

fn entry_of(m: &Member) -> ArchiveEntry {
    let mut name = m.name.as_slice();
    while name.len() > 1 && name.ends_with(b"/") {
        name = &name[..name.len() - 1];
    }
    ArchiveEntry {
        path: PathBuf::from(OsStr::from_bytes(name)),
        size: m.size,
        mtime: m.mtime.unwrap_or(SystemTime::UNIX_EPOCH),
        is_dir: m.kind == EntryKind::Dir,
        kind: m.kind,
    }
}

// -- extraction ----------------------------------------------------------------

/// Extracts the archive at `path` into the existing directory `dest`;
/// `entries` limits it to these members (paths as [`safe_member_path`]
/// returns them; a directory selects everything below it). Existing files
/// are left alone ([`Conflict::Ask`]) and reported as an error at the end
/// if there were any, like failed members.
pub fn extract(
    path: &Path,
    entries: Option<&[PathBuf]>,
    dest: &Path,
    cancel: &dyn Cancel,
) -> io::Result<()> {
    let r = extract_with(
        path,
        entries,
        dest,
        &ExtractOptions::default(),
        cancel,
        &mut |_| {},
    )?;
    if let Some((p, e)) = r.failed.into_iter().next() {
        return Err(io::Error::new(e.kind(), format!("{}: {e}", p.display())));
    }
    if let Some(p) = r.conflicts.first() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", p.display()),
        ));
    }
    Ok(())
}

/// Extracts with a [`Conflict`] policy and a size cap (see the module
/// docs for the safety rules). `entries` selects members by their safe
/// path ([`safe_member_path`]): a file path selects exactly that member, a
/// directory path that directory and everything below it, nothing selects
/// the whole archive. Each member is written at its own path below `dest`
/// (see [`extract_picks`] for other places). Fatal problems (unsafe name,
/// damaged archive, cancel, size cap, unreadable destination) end it with
/// `Err`; files completed until then stay. Per-member problems are
/// collected in the report.
pub fn extract_with(
    path: &Path,
    entries: Option<&[PathBuf]>,
    dest: &Path,
    opts: &ExtractOptions,
    cancel: &dyn Cancel,
    progress: &mut dyn FnMut(&Progress),
) -> io::Result<ExtractReport> {
    let picks: Vec<Pick> = match entries {
        Some(list) => list
            .iter()
            .map(|e| Pick {
                member: e.clone(),
                target: e.clone(),
            })
            .collect(),
        None => vec![Pick {
            member: PathBuf::new(),
            target: PathBuf::new(),
        }],
    };
    extract_picks(path, &picks, dest, opts, cancel, progress)
}

/// A selection of [`extract_picks`]: a member or a branch and where it
/// goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    /// A member path as [`safe_member_path`] gives it. A file path selects
    /// exactly that member (nothing below it); a directory path (a
    /// directory member, or a path other members lie below) selects the
    /// directory and everything below it; the empty path the whole
    /// archive.
    pub member: PathBuf,
    /// Where it goes, relative to the destination: normal components only;
    /// empty means the destination itself (for a directory: its contents
    /// go straight into the destination). A member below a directory pick
    /// goes to `target` joined with its path below `member`.
    pub target: PathBuf,
}

/// [`extract_with`] with a place for every selection: the members of
/// `picks` (a member selected by several picks takes the first) are
/// written at their pick's target below `dest`.
///
/// The selection follows what a listing of the archive shows (the archive
/// tree): for a path that several members have (a member appended again
/// to a TAR, `x` and `./x`) only the *last* member counts, its kind
/// included (TAR semantics), the earlier ones are passed over; a file,
/// link or special member whose path a directory has (`a/b` a file and
/// `a/b/c`, in either order) is left out and reported as skipped. All
/// names are checked in a first pass over the archive (for TAR a full
/// read of the archive) before anything is written: an unsafe name
/// refuses the archive, or with [`ExtractOptions::skip_unsafe`] is
/// counted and passed over. The second pass gives every member the same
/// place as the first; an archive that changes between the two is
/// refused ([`ArchiveError::Corrupt`]).
pub fn extract_picks(
    path: &Path,
    picks: &[Pick],
    dest: &Path,
    opts: &ExtractOptions,
    cancel: &dyn Cancel,
    progress: &mut dyn FnMut(&Progress),
) -> io::Result<ExtractReport> {
    for p in picks {
        let raw = p.target.as_os_str().as_bytes();
        let ok = raw.is_empty() || safe_member_path(raw).is_ok_and(|t| t == p.target);
        if !ok {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a relative path of plain names: {}", p.target.display()),
            ));
        }
    }
    let format = supported_format(path)?;
    let be = backend(format)?;
    let res = (|| {
        let plan = Plan::make(be.as_ref(), path, picks, opts.skip_unsafe, cancel, progress)?;
        let mut sink = safe::Sink::open(dest, opts)?;
        sink.report.unsafe_names = plan.unsafe_names;
        let mut count = 0usize;
        let res = be.read(path, cancel, &mut |m, data| {
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            count += 1;
            if count > plan.names.len() {
                return Err(changed());
            }
            if plan.names.get(m.index) != Some(&name_hash(m)) {
                return Err(changed());
            }
            let rel = safe_member_path(&m.name).ok();
            let mut step = Step::Unselected;
            if let Some(rel) = rel.as_ref() {
                match plan.decide(rel, m) {
                    Decision::Pass => {}
                    Decision::Shadowed(target) => {
                        sink.skip_member(&target, "a directory in the archive has its name");
                        step = Step::NotExtracted;
                    }
                    Decision::Take(target) if target.as_os_str().is_empty() => {
                        // The destination itself (a branch's top, relative).
                    }
                    Decision::Take(target) => {
                        let (files, dirs) = (sink.report.files.len(), sink.report.dirs.len());
                        sink.member(&target, rel, m, data, cancel)?;
                        step = if sink.report.files.len() > files {
                            Step::Extracted
                        } else if sink.report.dirs.len() > dirs {
                            Step::Made
                        } else {
                            Step::NotExtracted
                        };
                    }
                }
            }
            progress(&Progress {
                entries: count as u64,
                bytes: sink.report.bytes,
                path: rel.unwrap_or_else(|| PathBuf::from(OsStr::from_bytes(&m.name))),
                step,
            });
            Ok(Flow::Continue)
        });
        sink.finish();
        res.map(|()| sink.report)
    })();
    match res {
        Err(_) if cancel.is_cancelled() => Err(cancelled()),
        r => r,
    }
}

fn changed() -> io::Error {
    corrupt("the archive changed during the extraction")
}

/// What identifies a member between the two passes of [`extract_picks`].
fn name_hash(m: &Member) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    m.name.hash(&mut h);
    (m.kind as u8).hash(&mut h);
    h.finish()
}

/// What [`Plan::decide`] says about a member.
enum Decision {
    /// Not selected, or replaced by a later member of its path.
    Pass,
    /// Selected, but a directory of the archive has its path: reported as
    /// skipped (at this target).
    Shadowed(PathBuf),
    /// Selected: written at this target.
    Take(PathBuf),
}

/// The first pass of [`extract_picks`]: every name checked, the last
/// member of each path and the paths that are directories.
struct Plan<'p> {
    picks: &'p [Pick],
    /// Per member (by [`Member::index`]): what identifies it.
    names: Vec<u64>,
    /// Safe path -> index of its last member that is not a directory.
    last: HashMap<PathBuf, usize>,
    /// Safe path -> index of its last directory member.
    last_dir: HashMap<PathBuf, usize>,
    /// Paths other members lie below.
    parents: HashSet<PathBuf>,
    /// Per pick: does it select a branch.
    branch: Vec<bool>,
    unsafe_names: usize,
}

impl<'p> Plan<'p> {
    fn make(
        be: &dyn ArchiveBackend,
        path: &Path,
        picks: &'p [Pick],
        skip_unsafe: bool,
        cancel: &dyn Cancel,
        progress: &mut dyn FnMut(&Progress),
    ) -> io::Result<Plan<'p>> {
        let mut plan = Plan {
            picks,
            names: Vec::new(),
            last: HashMap::new(),
            last_dir: HashMap::new(),
            parents: HashSet::new(),
            branch: Vec::new(),
            unsafe_names: 0,
        };
        // Names kept for the selection, bounded like a listing.
        let mut bytes = 0usize;
        let mut charge = |p: &Path| -> io::Result<()> {
            bytes = bytes.saturating_add(p.as_os_str().len() + 32);
            if bytes > MAX_LIST_NAME_BYTES {
                return Err(ArchiveError::TooManyEntries.into());
            }
            Ok(())
        };
        be.list(path, cancel, &mut |m| {
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            let i = plan.names.len();
            if i >= MAX_ENTRIES {
                return Err(ArchiveError::TooManyEntries.into());
            }
            if m.index != i {
                return Err(corrupt("members out of order"));
            }
            plan.names.push(name_hash(m));
            let rel = match safe_member_path(&m.name) {
                Ok(rel) => rel,
                Err(e) if !skip_unsafe => return Err(e.into()),
                Err(_) => {
                    plan.unsafe_names += 1;
                    progress(&Progress {
                        entries: (i + 1) as u64,
                        bytes: 0,
                        path: PathBuf::from(OsStr::from_bytes(&m.name[..m.name.len().min(256)])),
                        step: Step::Checking,
                    });
                    return Ok(Flow::Continue);
                }
            };
            if !rel.as_os_str().is_empty() {
                let map = if m.kind == EntryKind::Dir {
                    &mut plan.last_dir
                } else {
                    &mut plan.last
                };
                if map.insert(rel.clone(), i).is_none() {
                    charge(&rel)?;
                }
                for a in rel.ancestors().skip(1) {
                    if a.as_os_str().is_empty() || !plan.parents.insert(a.to_path_buf()) {
                        break;
                    }
                    charge(a)?;
                }
            }
            progress(&Progress {
                entries: (i + 1) as u64,
                bytes: 0,
                path: rel,
                step: Step::Checking,
            });
            Ok(Flow::Continue)
        })?;
        plan.branch = (picks.iter())
            .map(|p| p.member.as_os_str().is_empty() || plan.is_dir(&p.member))
            .collect();
        Ok(plan)
    }

    /// True if the archive has a directory at `p`.
    fn is_dir(&self, p: &Path) -> bool {
        self.last_dir.contains_key(p) || self.parents.contains(p)
    }

    /// Where member `m` at safe path `rel` goes, if anywhere.
    fn decide(&self, rel: &Path, m: &Member) -> Decision {
        if rel.as_os_str().is_empty() {
            return Decision::Pass;
        }
        // A directory: only its last directory member counts. Otherwise
        // the last member of the path; where a directory has the path, the
        // last other member is reported as left out.
        let last = if m.kind == EntryKind::Dir {
            self.last_dir.get(rel)
        } else {
            self.last.get(rel)
        };
        if last != Some(&m.index) {
            return Decision::Pass;
        }
        let dir = self.is_dir(rel);
        let target = (self.picks.iter().zip(&self.branch)).find_map(|(p, &branch)| {
            if rel == p.member {
                Some(p.target.clone())
            } else if branch {
                rel.strip_prefix(&p.member)
                    .ok()
                    .map(|below| p.target.join(below))
            } else {
                None
            }
        });
        match target {
            None => Decision::Pass,
            Some(t) if dir && m.kind != EntryKind::Dir => Decision::Shadowed(t),
            Some(t) => Decision::Take(t),
        }
    }
}

/// What the file system of `path` has left (statvfs); `None` if unknown.
pub fn space_at(path: &Path) -> Option<Space> {
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a live NUL-terminated string, `s` a local.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let frsize = s.f_frsize as u64;
    Some(Space {
        avail: (s.f_bavail as u64).saturating_mul(frsize),
        total: (s.f_blocks as u64).saturating_mul(frsize),
        block: frsize,
        files_avail: s.f_favail as u64,
        files_total: s.f_files as u64,
    })
}

/// `e` if it carries an [`ArchiveError`], else `fallback`.
fn keep_ours(e: io::Error, fallback: ArchiveError) -> io::Error {
    if ArchiveError::of(&e).is_some() {
        e
    } else {
        fallback.into()
    }
}

// -- creation ------------------------------------------------------------------

/// Creates a new archive `out` from `(source, name in the archive)` pairs.
/// Refuses to replace an existing `out` ([`ArchiveError::Exists`]).
pub fn create(
    format: Format,
    out: &Path,
    files: &[(PathBuf, PathBuf)],
    cancel: &dyn Cancel,
) -> io::Result<()> {
    create_with(
        format,
        out,
        files,
        &CreateOptions::default(),
        cancel,
        &mut |_| {},
    )
    .map(|_| ())
}

/// Creates an archive (see [`create`]): only regular files and
/// directories are stored (a directory pair stores the directory entry
/// only, not its contents); symlinks (never followed), special files,
/// duplicate in-archive names and names the format cannot hold are
/// skipped and reported. In-archive names must be relative without `..`.
/// Modification times are kept to the second, modes as permission bits.
/// The archive is written to a temporary file in `out`'s directory and
/// renamed to `out` at the end (without replacing an existing file unless
/// [`CreateOptions::overwrite`]); on error or cancel it is removed.
pub fn create_with(
    format: Format,
    out: &Path,
    files: &[(PathBuf, PathBuf)],
    opts: &CreateOptions,
    cancel: &dyn Cancel,
    progress: &mut dyn FnMut(&Progress),
) -> io::Result<CreateReport> {
    let be = backend(format)?;
    if !opts.overwrite && fs::symlink_metadata(out).is_ok() {
        return Err(ArchiveError::Exists(out.to_path_buf()).into());
    }
    // An existing archive (followed if a link): its identity, so no
    // source is the archive itself, and its mode, kept on replace.
    let existing = fs::metadata(out).ok();
    let mut report = CreateReport::default();
    let mut sources = Vec::new();
    let mut names = HashSet::new();
    for (src, name) in files {
        let name_bytes = match archive_name(name) {
            Ok(n) => n,
            Err(_) => {
                report.skipped.push((
                    src.clone(),
                    format!("name not storable: {}", name.display()),
                ));
                continue;
            }
        };
        if format == Format::SevenZ && std::str::from_utf8(&name_bytes).is_err() {
            report
                .skipped
                .push((src.clone(), "name is not UTF-8 (7z)".into()));
            continue;
        }
        let meta = match fs::symlink_metadata(src) {
            Ok(m) => m,
            Err(e) => return Err(io::Error::new(e.kind(), format!("{}: {e}", src.display()))),
        };
        let ft = meta.file_type();
        if existing
            .as_ref()
            .is_some_and(|o| o.dev() == meta.dev() && o.ino() == meta.ino())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("cannot pack {} into itself", src.display()),
            ));
        }
        if !(ft.is_file() || ft.is_dir()) {
            let why = if ft.is_symlink() {
                "symbolic link not stored"
            } else {
                "special file not stored"
            };
            report.skipped.push((src.clone(), why.into()));
            continue;
        }
        if !names.insert(name_bytes.clone()) {
            report
                .skipped
                .push((src.clone(), "duplicate name in the archive".into()));
            continue;
        }
        sources.push(Source {
            path: src.clone(),
            name: name_bytes,
            is_dir: ft.is_dir(),
            size: if ft.is_dir() { 0 } else { meta.len() },
            mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            mode: meta.mode() & 0o777,
            dev: meta.dev(),
            ino: meta.ino(),
        });
    }
    let (tmp, file) = safe::create_temp_beside(out)?;
    if let Some(o) = existing.as_ref().filter(|_| opts.overwrite) {
        // Replace keeps the archive's permission bits.
        if let Err(e) = file.set_permissions(fs::Permissions::from_mode(o.mode() & 0o777)) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    }
    let mut done = 0u64;
    let mut bytes = 0u64;
    let res = be.write(file, &sources, &mut |s| {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        done += 1;
        bytes = bytes.saturating_add(s.size);
        progress(&Progress {
            entries: done,
            bytes,
            path: s.path.clone(),
            step: Step::Stored,
        });
        open_source(s, cancel)
    });
    let res = res.and_then(|()| {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        if opts.overwrite {
            fs::rename(&tmp, out)
        } else {
            safe::rename_noreplace(&tmp, out).map_err(|e| {
                if e.kind() == io::ErrorKind::AlreadyExists {
                    ArchiveError::Exists(out.to_path_buf()).into()
                } else {
                    e
                }
            })
        }
    });
    match res {
        Ok(()) => {
            report.added = sources.into_iter().map(|s| s.path).collect();
            Ok(report)
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            if cancel.is_cancelled() {
                Err(keep_ours(e, ArchiveError::Cancelled))
            } else {
                Err(e)
            }
        }
    }
}

/// The in-archive name for `name`: relative, normal components only,
/// joined with `/`.
fn archive_name(name: &Path) -> Result<Vec<u8>, ArchiveError> {
    let raw = name.as_os_str().as_bytes();
    let rel = safe_member_path(raw)?;
    if rel.as_os_str().is_empty() {
        return Err(ArchiveError::UnsafePath(name.to_path_buf()));
    }
    let mut out = Vec::new();
    for c in rel.components() {
        if !out.is_empty() {
            out.push(b'/');
        }
        out.extend_from_slice(c.as_os_str().as_bytes());
    }
    Ok(out)
}

/// Opens a prepared source: no symlink is followed, special files are
/// never opened for reading (no blocking on a FIFO), and it must still be
/// the file that was checked. The reader honours `cancel` per read and
/// yields exactly the size recorded (a file that shrank is an error).
fn open_source<'a>(s: &Source, cancel: &'a dyn Cancel) -> io::Result<Box<dyn Read + 'a>> {
    if s.is_dir {
        return Ok(Box::new(io::empty()));
    }
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&s.path)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", s.path.display())))?;
    let m = f.metadata()?;
    if !m.is_file() || m.dev() != s.dev || m.ino() != s.ino {
        return Err(io::Error::other(format!(
            "{} changed while archiving",
            s.path.display()
        )));
    }
    Ok(Box::new(SourceReader {
        inner: f,
        left: s.size,
        cancel,
        path: s.path.clone(),
    }))
}

struct SourceReader<'a> {
    inner: File,
    left: u64,
    cancel: &'a dyn Cancel,
    path: PathBuf,
}

impl Read for SourceReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(cancelled());
        }
        if self.left == 0 {
            return Ok(0);
        }
        let want = buf
            .len()
            .min(CHUNK)
            .min(self.left.min(usize::MAX as u64) as usize);
        let n = loop {
            match self.inner.read(&mut buf[..want]) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                r => break r?,
            }
        };
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("{} shrank while archiving", self.path.display()),
            ));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// The source opener handed to [`ArchiveBackend::write`].
pub type SourceOpen<'a> = dyn FnMut(&Source) -> io::Result<Box<dyn Read + 'a>> + 'a;
