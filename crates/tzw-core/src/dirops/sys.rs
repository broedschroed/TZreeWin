// SPDX-License-Identifier: GPL-3.0-or-later

//! The system calls of the directory operations. Everything works on
//! directory descriptors and single names, so that no step follows a
//! symbolic link, however the tree is changed by others in the meantime.

use std::ffi::{CString, OsStr};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Device and inode number.
pub type Ident = (u64, u64);

fn cstr(name: &OsStr) -> io::Result<CString> {
    CString::new(name.as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}

fn cvt(r: libc::c_int) -> io::Result<libc::c_int> {
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(r)
    }
}

fn owned(fd: libc::c_int) -> OwnedFd {
    // SAFETY: `fd` was just returned by a successful open call and nothing
    // else owns it.
    unsafe { OwnedFd::from_raw_fd(fd) }
}

const DIR_FLAGS: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;

/// Opens a directory by path, following symbolic links: only for paths the
/// user chose (the tree root, a destination).
pub fn open_path(path: &Path) -> io::Result<OwnedFd> {
    let c = cstr(path.as_os_str())?;
    // SAFETY: `c` is a live NUL-terminated string.
    cvt(unsafe { libc::open(c.as_ptr(), DIR_FLAGS) }).map(owned)
}

/// Opens the directory `name` in `dir`. A symbolic link is never followed.
pub fn open_child(dir: RawFd, name: &OsStr) -> io::Result<OwnedFd> {
    let c = cstr(name)?;
    // SAFETY: `c` is a live NUL-terminated string, `dir` is open.
    cvt(unsafe { libc::openat(dir, c.as_ptr(), DIR_FLAGS | libc::O_NOFOLLOW) })
        .map(owned)
        .map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP | libc::ENOTDIR) => io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a directory (symbolic links are not followed)",
            ),
            _ => e,
        })
}

/// The status of `name` in `dir` (of the link itself), `None` if there is
/// no such entry.
pub fn lstat_at(dir: RawFd, name: &OsStr) -> io::Result<Option<libc::stat>> {
    let c = cstr(name)?;
    // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a live string, `st` a local of the right type.
    match cvt(unsafe { libc::fstatat(dir, c.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) }) {
        Ok(_) => Ok(Some(st)),
        Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn fstat(fd: RawFd) -> io::Result<libc::stat> {
    // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `st` is a local of the right type.
    cvt(unsafe { libc::fstat(fd, &mut st) })?;
    Ok(st)
}

pub fn ident_of(st: &libc::stat) -> Ident {
    (st.st_dev, st.st_ino)
}

pub fn ident(fd: &OwnedFd) -> io::Result<Ident> {
    Ok(ident_of(&fstat(fd.as_raw_fd())?))
}

/// Creates the directory `name` in `dir`; `false` if something of that
/// name exists.
pub fn mkdir_at(dir: RawFd, name: &OsStr, mode: libc::mode_t) -> io::Result<bool> {
    let c = cstr(name)?;
    // SAFETY: `c` is a live NUL-terminated string, `dir` is open.
    match cvt(unsafe { libc::mkdirat(dir, c.as_ptr(), mode) }) {
        Ok(_) => Ok(true),
        Err(e) if e.raw_os_error() == Some(libc::EEXIST) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Removes the entry `name` of `dir`: `rmdir` (empty directories only) with
/// `is_dir`, else `unlink` (never a directory).
pub fn remove_at(dir: RawFd, name: &OsStr, is_dir: bool) -> io::Result<()> {
    let c = cstr(name)?;
    let flags = if is_dir { libc::AT_REMOVEDIR } else { 0 };
    // SAFETY: `c` is a live NUL-terminated string, `dir` is open.
    cvt(unsafe { libc::unlinkat(dir, c.as_ptr(), flags) }).map(|_| ())
}

/// Renames without replacing anything (`renameat2(RENAME_NOREPLACE)`).
///
/// Where the file system lacks the flag, the target is checked first. Only
/// for directories: renaming one can then replace nothing but an empty
/// directory that appeared in between (never a file).
pub fn rename_dir_noreplace(
    from: RawFd,
    from_name: &OsStr,
    to: RawFd,
    to_name: &OsStr,
) -> io::Result<()> {
    let f = cstr(from_name)?;
    let t = cstr(to_name)?;
    // SAFETY: both strings are live, both descriptors open.
    let r = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            from,
            f.as_ptr(),
            to,
            t.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if r == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    if !crate::fsutil::noreplace_unsupported(&e) {
        return Err(e);
    }
    if !lstat_at(from, from_name)?.is_some_and(|st| is_dir(&st)) {
        return Err(io::Error::other("not a directory"));
    }
    if lstat_at(to, to_name)?.is_some() {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    // SAFETY: both strings are live, both descriptors open.
    cvt(unsafe { libc::renameat(from, f.as_ptr(), to, t.as_ptr()) }).map(|_| ())
}

pub fn is_dir(st: &libc::stat) -> bool {
    st.st_mode & libc::S_IFMT == libc::S_IFDIR
}
