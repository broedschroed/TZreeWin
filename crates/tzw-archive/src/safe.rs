// SPDX-License-Identifier: GPL-3.0-or-later

//! Everything that writes to the disk: the member name check, the
//! extraction sink (all directory traversal with `openat` and
//! `O_NOFOLLOW`, temporary files and no-replace renames) and the
//! temporary output file of an archive being created.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use std::collections::{HashMap, HashSet};

use crate::{
    cancelled, inode_limit, space_limit, ArchiveError, Cancel, Conflict, EntryKind, ExtractOptions,
    ExtractReport, Member, NoCancel, CHUNK, MAX_NAME_DEPTH, MAX_NAME_LEN,
};

/// Refuses ([`ArchiveError::UnsafePath`]) a name longer than
/// [`MAX_NAME_LEN`] bytes or with more than [`MAX_NAME_DEPTH`] components
/// (`/`-separated, empty and `.` parts not counted).
pub(crate) fn check_name_bounds(raw: &[u8]) -> Result<(), ArchiveError> {
    let too_deep = || {
        raw.split(|&b| b == b'/')
            .filter(|p| !p.is_empty() && *p != b".")
            .nth(MAX_NAME_DEPTH)
            .is_some()
    };
    if raw.len() > MAX_NAME_LEN || too_deep() {
        let shown = &raw[..raw.len().min(256)];
        let mut p = PathBuf::from(OsStr::from_bytes(shown));
        if shown.len() < raw.len() {
            p.as_mut_os_string().push("...");
        }
        return Err(ArchiveError::UnsafePath(p));
    }
    Ok(())
}

/// Checks a member name (raw bytes) and returns it as a relative path of
/// normal components. Refused ([`ArchiveError::UnsafePath`]): an empty
/// name, a NUL byte, a name over the bounds of [`check_name_bounds`], an
/// absolute path (`/x`, `\x`), a drive prefix (`C:` alone or followed
/// by `/` or `\`; `a:b.txt` is a plain name), and any `..` component, with both `/` and `\` read as
/// separators (so `a\..\..\x` is refused like `a/../../x`; a backslash in
/// an otherwise safe name stays part of the file name). `.` components
/// and repeated or trailing separators are dropped; a name of only those
/// (`./`) gives an empty path, meaning the destination itself.
pub fn safe_member_path(raw: &[u8]) -> Result<PathBuf, ArchiveError> {
    let bad = || ArchiveError::UnsafePath(PathBuf::from(OsStr::from_bytes(raw)));
    check_name_bounds(raw)?;
    if raw.is_empty() || raw.contains(&0) {
        return Err(bad());
    }
    if raw[0] == b'/' || raw[0] == b'\\' {
        return Err(bad());
    }
    if raw.len() >= 2
        && raw[0].is_ascii_alphabetic()
        && raw[1] == b':'
        && matches!(raw.get(2), None | Some(b'/') | Some(b'\\'))
    {
        return Err(bad());
    }
    // Any `..` between separators of either kind.
    if raw
        .split(|&b| b == b'/' || b == b'\\')
        .any(|part| part == b"..")
    {
        return Err(bad());
    }
    let mut out = PathBuf::new();
    for part in raw.split(|&b| b == b'/') {
        if part.is_empty() || part == b"." {
            continue;
        }
        out.push(OsStr::from_bytes(part));
    }
    // Belt and braces: the result must consist of normal components only.
    if !out.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(bad());
    }
    Ok(out)
}

pub(crate) use tzw_sys::at::rename_noreplace;
use tzw_sys::at::{
    cstr, cvt, is_dir, lstatat, mkdirat, mtime_of, openat_dir, renameat_noreplace,
    renameat_replace, set_times, unlinkat,
};
use tzw_sys::space::free_space;

/// True if `e` ends the whole extraction (cancel, budget exhausted)
/// rather than one member.
fn is_fatal(e: &io::Error) -> bool {
    matches!(
        ArchiveError::of(e),
        Some(ArchiveError::Cancelled | ArchiveError::NoSpace(_) | ArchiveError::TooLarge(_))
    )
}

/// Opens the regular file `name` in `dir` for reading (no link followed,
/// no blocking on special files).
fn openat_file(dir: RawFd, name: &OsStr) -> io::Result<File> {
    let c = cstr(name)?;
    // SAFETY: path arguments are live NUL-terminated CStrings, the
    // descriptors stay open for the call, out-pointers point to locals.
    let fd = cvt(unsafe {
        libc::openat(
            dir,
            c.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    })?;
    // SAFETY: `fd` was just returned by a successful open call and
    // nothing else owns it.
    let f = unsafe { File::from_raw_fd(fd) };
    if !f.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    Ok(f)
}

/// `name(n).ext` (the Rename Seq pattern of the file operations).
fn rename_seq(name: &OsStr, n: u32) -> OsString {
    let b = name.as_bytes();
    let split = match b.iter().rposition(|&c| c == b'.') {
        Some(i) if i > 0 => i,
        _ => b.len(),
    };
    let mut out = b[..split].to_vec();
    out.extend_from_slice(format!("({n})").as_bytes());
    out.extend_from_slice(&b[split..]);
    OsString::from_vec(out)
}

/// The extraction target: the destination directory and the report.
pub(crate) struct Sink {
    root: OwnedFd,
    conflict: Conflict,
    /// Most bytes to write in total.
    limit: u64,
    /// The limit comes from the free space (headroom kept): exceeding it
    /// is [`ArchiveError::NoSpace`], else [`ArchiveError::TooLarge`].
    space_limited: bool,
    /// Budget used so far: data bytes plus one block per created file or
    /// directory.
    used: u64,
    /// The block charged per created file or directory (0 without a
    /// free-space budget).
    block: u64,
    /// Files and directories that may still be created (inode budget).
    inodes_left: u64,
    pub(crate) report: ExtractReport,
    /// The first components already in `report.top_level`.
    tops: HashSet<PathBuf>,
    /// Regular file members written in this run: member path -> path as
    /// written (its target, after a Rename Seq), the sources of hard link
    /// copies.
    written: HashMap<PathBuf, PathBuf>,
    /// Directory members and their times, applied at the end (writing
    /// files into a directory changes its time).
    dir_times: Vec<(PathBuf, SystemTime)>,
}

impl Sink {
    pub(crate) fn open(dest: &Path, opts: &ExtractOptions) -> io::Result<Sink> {
        let c = cstr(dest.as_os_str())?;
        // The destination itself is the user's choice and may be a link.
        // SAFETY: path arguments are live NUL-terminated CStrings, the
        // descriptors stay open for the call, out-pointers point to locals.
        let fd = cvt(unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        })
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", dest.display())))?;
        // SAFETY: `fd` was just returned by a successful open call and
        // nothing else owns it.
        let root = unsafe { OwnedFd::from_raw_fd(fd) };
        let (limit, space) = match opts.max_bytes {
            Some(max) => (max, None),
            None => {
                let space = match opts.space_probe {
                    Some(probe) => probe(dest),
                    None => free_space(root.as_raw_fd()),
                };
                match space {
                    Some(sp) => (space_limit(sp.avail, sp.total), Some(sp)),
                    None => (u64::MAX, None),
                }
            }
        };
        // Per created file or directory: one block of the budget and one
        // inode (only when the budget comes from the file system).
        let block = space.map_or(0, |sp| sp.block);
        let inodes_left = space.map_or(u64::MAX, |sp| inode_limit(sp.files_avail, sp.files_total));
        let space_limited = space.is_some();
        Ok(Sink {
            root,
            conflict: opts.conflict,
            limit,
            space_limited,
            used: 0,
            block,
            inodes_left,
            report: ExtractReport::default(),
            tops: HashSet::new(),
            written: HashMap::new(),
            dir_times: Vec::new(),
        })
    }

    /// Opens (creating as needed) the directory `rel` below the root;
    /// `cancel` is checked at every level.
    fn dir_fd(&mut self, rel: &Path, create: bool, cancel: &dyn Cancel) -> io::Result<OwnedFd> {
        let mut cur = openat_dir(self.root.as_raw_fd(), OsStr::new("."))?;
        for c in rel.components() {
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            let Component::Normal(name) = c else {
                return Err(io::Error::from(io::ErrorKind::InvalidInput));
            };
            if create && lstatat(cur.as_raw_fd(), name)?.is_none() {
                self.charge_entry()?;
                mkdirat(cur.as_raw_fd(), name, 0o755)?;
            }
            cur = openat_dir(cur.as_raw_fd(), name)?;
        }
        Ok(cur)
    }

    /// Charges one created file or directory against the budgets: an
    /// inode and a block.
    fn charge_entry(&mut self) -> io::Result<()> {
        if self.inodes_left == 0 {
            return Err(ArchiveError::NoSpace(self.limit).into());
        }
        let used = self.used.saturating_add(self.block);
        if used > self.limit {
            return Err(self.over_limit());
        }
        self.inodes_left -= 1;
        self.used = used;
        Ok(())
    }

    fn over_limit(&self) -> io::Error {
        if self.space_limited {
            ArchiveError::NoSpace(self.limit).into()
        } else {
            ArchiveError::TooLarge(self.limit).into()
        }
    }

    fn note_top(&mut self, rel: &Path) {
        if let Some(Component::Normal(first)) = rel.components().next() {
            let p = PathBuf::from(first);
            if self.tops.insert(p.clone()) {
                self.report.top_level.push(p);
            }
        }
    }

    /// Reports a selected member at `rel` as not extracted.
    pub(crate) fn skip_member(&mut self, rel: &Path, why: &str) {
        self.skip(rel, why);
    }

    /// Handles one member (already name-checked): written at `rel` (its
    /// target below the destination); `key` is its member path. Per-member
    /// problems go to the report; `Err` ends the extraction (cancel, size
    /// cap, read errors of the archive).
    pub(crate) fn member(
        &mut self,
        rel: &Path,
        key: &Path,
        m: &Member,
        data: &mut dyn Read,
        cancel: &dyn Cancel,
    ) -> io::Result<()> {
        if m.encrypted {
            self.report
                .skipped
                .push((rel.to_path_buf(), "encrypted (not supported)".into()));
            return Ok(());
        }
        match m.kind {
            EntryKind::Dir => {
                match self.dir_fd(rel, true, cancel) {
                    Ok(_) => {
                        self.note_top(rel);
                        self.report.dirs.push(rel.to_path_buf());
                        if let Some(t) = m.mtime {
                            self.dir_times.push((rel.to_path_buf(), t));
                        }
                    }
                    Err(e) if is_fatal(&e) => return Err(e),
                    Err(e) => self.report.failed.push((rel.to_path_buf(), e)),
                }
                Ok(())
            }
            EntryKind::File => self.file(rel, key, m, data, cancel),
            EntryKind::Symlink => {
                self.skip(rel, "symbolic link not extracted");
                Ok(())
            }
            EntryKind::Hardlink => self.hard_link(rel, key, m, cancel),
            EntryKind::Other => {
                self.skip(rel, "special file not extracted");
                Ok(())
            }
        }
    }

    /// A hard link member becomes a regular copy of its target if that
    /// target was written as a regular file in this run (and its name is
    /// safe); anything else is skipped with the reason.
    fn hard_link(
        &mut self,
        rel: &Path,
        key: &Path,
        m: &Member,
        cancel: &dyn Cancel,
    ) -> io::Result<()> {
        let target = m.link.as_deref().map(safe_member_path);
        let target = match target {
            Some(Ok(t)) if !t.as_os_str().is_empty() => t,
            _ => {
                self.skip(rel, "hard link to an unsafe or missing name not extracted");
                return Ok(());
            }
        };
        let Some(written) = self.written.get(&target).cloned() else {
            self.skip(
                rel,
                "hard link to a member not extracted here not extracted",
            );
            return Ok(());
        };
        let (Some(parent), Some(name)) = (written.parent(), written.file_name()) else {
            return Ok(());
        };
        let src = match self
            .dir_fd(parent, false, cancel)
            .and_then(|d| openat_file(d.as_raw_fd(), name))
        {
            Ok(f) => f,
            Err(e) if is_fatal(&e) => return Err(e),
            Err(e) => {
                self.report.failed.push((rel.to_path_buf(), e));
                return Ok(());
            }
        };
        let size = match src.metadata() {
            Ok(m) => m.len(),
            Err(e) => {
                self.report.failed.push((rel.to_path_buf(), e));
                return Ok(());
            }
        };
        let copy = Member {
            kind: EntryKind::File,
            size,
            link: None,
            ..m.clone()
        };
        self.file(rel, key, &copy, &mut (&src).take(size), cancel)
    }

    fn skip(&mut self, rel: &Path, why: &str) {
        self.report.skipped.push((rel.to_path_buf(), why.into()));
    }

    fn file(
        &mut self,
        rel: &Path,
        key: &Path,
        m: &Member,
        data: &mut dyn Read,
        cancel: &dyn Cancel,
    ) -> io::Result<()> {
        let (Some(parent_rel), Some(name)) = (rel.parent(), rel.file_name()) else {
            return Ok(());
        };
        let parent = match self.dir_fd(parent_rel, true, cancel) {
            Ok(fd) => fd,
            Err(e) if is_fatal(&e) => return Err(e),
            Err(e) => {
                self.report.failed.push((rel.to_path_buf(), e));
                return Ok(());
            }
        };
        let pfd = parent.as_raw_fd();
        let existing = match lstatat(pfd, name) {
            Ok(s) => s,
            Err(e) => {
                self.report.failed.push((rel.to_path_buf(), e));
                return Ok(());
            }
        };
        // Decide before reading any data.
        let mut replace = false;
        if let Some(st) = existing.as_ref() {
            if is_dir(st) {
                self.report.failed.push((
                    rel.to_path_buf(),
                    io::Error::new(
                        io::ErrorKind::IsADirectory,
                        "a directory of that name exists",
                    ),
                ));
                return Ok(());
            }
            let older = m.mtime.is_some_and(|t| mtime_of(st) < t);
            let differs = st.st_size as u64 != m.size
                || m.mtime.is_some_and(|t| {
                    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).ok()
                        != Some(st.st_mtime as u64)
                });
            match self.conflict {
                Conflict::Ask => {
                    self.report.conflicts.push(rel.to_path_buf());
                    return Ok(());
                }
                Conflict::Skip => {
                    self.skip(rel, "exists");
                    return Ok(());
                }
                Conflict::Newer if !older => {
                    self.skip(rel, "exists (not older)");
                    return Ok(());
                }
                Conflict::Diff if !differs => {
                    self.skip(rel, "exists (same size and time)");
                    return Ok(());
                }
                Conflict::Overwrite | Conflict::Newer | Conflict::Diff => replace = true,
                Conflict::Rename => {}
            }
        }
        self.charge_entry()?;
        let (tmp, file) = match create_temp_at(pfd, m.mode.unwrap_or(0o644)) {
            Ok(t) => t,
            Err(e) => {
                self.report.failed.push((rel.to_path_buf(), e));
                return Ok(());
            }
        };
        if let Err(e) = self.fill(&file, data, cancel) {
            drop(file);
            unlinkat(pfd, &tmp);
            return Err(e);
        }
        if let Some(t) = m.mtime {
            set_times(file.as_raw_fd(), t);
        }
        drop(file);
        let placed = if replace {
            renameat_replace(pfd, &tmp, name).map(|()| name.to_owned())
        } else if existing.is_some() {
            // Conflict::Rename: the next free numbered name.
            let mut r = Err(io::Error::from(io::ErrorKind::AlreadyExists));
            for n in 2..100_000 {
                let cand = rename_seq(name, n);
                match renameat_noreplace(pfd, &tmp, &cand) {
                    Ok(()) => {
                        r = Ok(cand);
                        break;
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => {
                        r = Err(e);
                        break;
                    }
                }
            }
            r
        } else {
            renameat_noreplace(pfd, &tmp, name).map(|()| name.to_owned())
        };
        match placed {
            Ok(final_name) => {
                let p = parent_rel.join(final_name);
                self.note_top(&p);
                self.written.insert(key.to_path_buf(), p.clone());
                self.report.files.push(p);
            }
            Err(e) => {
                unlinkat(pfd, &tmp);
                if e.kind() == io::ErrorKind::AlreadyExists {
                    // Appeared meanwhile: never replaced.
                    self.report.conflicts.push(rel.to_path_buf());
                } else {
                    self.report.failed.push((rel.to_path_buf(), e));
                }
            }
        }
        Ok(())
    }

    fn fill(
        &mut self,
        mut file: &File,
        data: &mut dyn Read,
        cancel: &dyn Cancel,
    ) -> io::Result<()> {
        let mut buf = vec![0u8; CHUNK];
        loop {
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            let n = match data.read(&mut buf) {
                Ok(0) => return Ok(()),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            let used = self.used.saturating_add(n as u64);
            if used > self.limit {
                return Err(self.over_limit());
            }
            file.write_all(&buf[..n])?;
            self.used = used;
            self.report.bytes = self.report.bytes.saturating_add(n as u64);
        }
    }

    /// Applies the directory members' times (best effort).
    pub(crate) fn finish(&mut self) {
        for (rel, t) in std::mem::take(&mut self.dir_times).into_iter().rev() {
            if let Ok(fd) = self.dir_fd(&rel, false, &NoCancel) {
                set_times(fd.as_raw_fd(), t);
            }
        }
    }
}

/// A fresh temporary file in directory `dir` (mode `mode & 0o777`, umask
/// applies): `.tzw-<pid>-<n>.part`, created exclusively.
fn create_temp_at(dir: RawFd, mode: u32) -> io::Result<(OsString, File)> {
    let pid = std::process::id();
    for n in 0..10_000u32 {
        let name = OsString::from(format!(".tzw-{pid}-{n}.part"));
        let c = cstr(&name)?;
        // SAFETY: path arguments are live NUL-terminated CStrings, the
        // descriptors stay open for the call, out-pointers point to locals.
        let r = unsafe {
            libc::openat(
                dir,
                c.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                (mode & 0o777) as libc::c_uint,
            )
        };
        if r >= 0 {
            // SAFETY: `fd` was just returned by a successful open call and
            // nothing else owns it.
            return Ok((name, unsafe { File::from_raw_fd(r) }));
        }
        let e = io::Error::last_os_error();
        if e.raw_os_error() != Some(libc::EEXIST) {
            return Err(e);
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// A fresh temporary file next to `out` for a new archive.
pub(crate) fn create_temp_beside(out: &Path) -> io::Result<(PathBuf, File)> {
    let parent = match out.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let c = cstr(parent.as_os_str())?;
    // SAFETY: path arguments are live NUL-terminated CStrings, the
    // descriptors stay open for the call, out-pointers point to locals.
    let fd = cvt(unsafe {
        libc::open(
            c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    })?;
    // SAFETY: `fd` was just returned by a successful open call and
    // nothing else owns it.
    let dir = unsafe { OwnedFd::from_raw_fd(fd) };
    let (name, file) = create_temp_at(dir.as_raw_fd(), 0o666)?;
    Ok((parent.join(name), file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Top-level tracking is linear: 200k flat members stay fast
    /// (review I3).
    #[test]
    fn top_level_tracking_is_linear() {
        let tmp = tempfile::tempdir().unwrap();
        let mut sink = Sink::open(tmp.path(), &ExtractOptions::default()).unwrap();
        let start = std::time::Instant::now();
        for i in 0..200_000 {
            sink.note_top(Path::new(&format!("f{i}")));
            sink.note_top(Path::new(&format!("f{i}")));
        }
        assert_eq!(sink.report.top_level.len(), 200_000);
        let took = start.elapsed();
        assert!(took < Duration::from_secs(2), "took {took:?}");
    }

    #[test]
    fn rename_seq_pattern() {
        assert_eq!(rename_seq(OsStr::new("a.txt"), 2), OsStr::new("a(2).txt"));
        assert_eq!(rename_seq(OsStr::new(".rc"), 3), OsStr::new(".rc(3)"));
    }
}
