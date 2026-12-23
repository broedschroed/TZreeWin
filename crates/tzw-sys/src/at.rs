// SPDX-License-Identifier: GPL-3.0-or-later

//! The system calls of the archive extraction (`tzw-archive`): directories
//! opened with `O_NOFOLLOW`, single names, no-replace renames, times.

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{CString, OsStr};
    use std::fs::File;
    use std::io;
    use std::os::fd::{FromRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::stat::Stat;

    pub fn cstr(name: &OsStr) -> io::Result<CString> {
        CString::new(name.as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    }

    pub fn cvt(r: libc::c_int) -> io::Result<libc::c_int> {
        if r < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(r)
        }
    }

    pub fn openat_dir(dir: RawFd, name: &OsStr) -> io::Result<OwnedFd> {
        let c = cstr(name)?;
        // SAFETY: path arguments are live NUL-terminated CStrings, the
        // descriptors stay open for the call, out-pointers point to locals.
        let fd = cvt(unsafe {
            libc::openat(
                dir,
                c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        })
        .map_err(|e| {
            if e.raw_os_error() == Some(libc::ELOOP) || e.raw_os_error() == Some(libc::ENOTDIR) {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "{} is not a directory (symbolic links are not followed)",
                        name.to_string_lossy()
                    ),
                )
            } else {
                e
            }
        })?;
        // SAFETY: `fd` was just returned by a successful open call and
        // nothing else owns it.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// Opens the directory `path` for reading, following links (only for
    /// a path the user chose: the destination of an extraction, the
    /// directory of a new archive). A NUL byte in `path` is `InvalidInput`;
    /// the error of the open itself goes through `on_error`.
    pub fn open_dir_path(
        path: &Path,
        on_error: impl FnOnce(io::Error) -> io::Error,
    ) -> io::Result<OwnedFd> {
        let c = cstr(path.as_os_str())?;
        // SAFETY: path arguments are live NUL-terminated CStrings, the
        // descriptors stay open for the call, out-pointers point to locals.
        let fd = cvt(unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        })
        .map_err(on_error)?;
        // SAFETY: `fd` was just returned by a successful open call and
        // nothing else owns it.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// Opens `name` in `dir` for reading: a link is not followed, a FIFO
    /// does not block. The caller checks the type.
    pub fn open_file_at(dir: RawFd, name: &OsStr) -> io::Result<File> {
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
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    /// Creates `name` in `dir` as a new file for writing with the
    /// permissions `mode & 0o777` (less the umask): never follows a link,
    /// `AlreadyExists` if anything of that name is there.
    pub fn create_excl_at(dir: RawFd, name: &OsStr, mode: u32) -> io::Result<File> {
        let c = cstr(name)?;
        // SAFETY: path arguments are live NUL-terminated CStrings, the
        // descriptors stay open for the call, out-pointers point to locals.
        let fd = cvt(unsafe {
            libc::openat(
                dir,
                c.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                (mode & 0o777) as libc::c_uint,
            )
        })?;
        // SAFETY: `fd` was just returned by a successful open call and
        // nothing else owns it.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    /// Opens the file `path` for reading: a link (as the last component)
    /// is not followed, a FIFO does not block.
    pub fn open_path_nofollow_nonblock(path: &Path) -> io::Result<File> {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
    }

    pub fn mkdirat(dir: RawFd, name: &OsStr, mode: libc::mode_t) -> io::Result<bool> {
        let c = cstr(name)?;
        // SAFETY: path arguments are live NUL-terminated CStrings, the
        // descriptors stay open for the call, out-pointers point to locals.
        match cvt(unsafe { libc::mkdirat(dir, c.as_ptr(), mode) }) {
            Ok(_) => Ok(true),
            Err(e) if e.raw_os_error() == Some(libc::EEXIST) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn lstatat(dir: RawFd, name: &OsStr) -> io::Result<Option<Stat>> {
        let c = cstr(name)?;
        // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: path arguments are live NUL-terminated CStrings, the
        // descriptors stay open for the call, out-pointers point to locals.
        match cvt(unsafe { libc::fstatat(dir, c.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) }) {
            Ok(_) => Ok(Some(Stat::from_raw(&st))),
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn unlinkat(dir: RawFd, name: &OsStr) {
        if let Ok(c) = cstr(name) {
            // SAFETY: path arguments are live NUL-terminated CStrings, the
            // descriptors stay open for the call, out-pointers point to locals.
            unsafe {
                libc::unlinkat(dir, c.as_ptr(), 0);
            }
        }
    }

    /// Renames `from` to `to` in `dir`, never replacing an existing `to`:
    /// `renameat2(RENAME_NOREPLACE)`, or `linkat` + `unlinkat` where the file
    /// system lacks it. `AlreadyExists` if `to` exists.
    pub fn renameat_noreplace(dir: RawFd, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let f = cstr(from)?;
        let t = cstr(to)?;
        // SAFETY: path arguments are live NUL-terminated CStrings, the
        // descriptors stay open for the call, out-pointers point to locals.
        let r = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                dir,
                f.as_ptr(),
                dir,
                t.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if r == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EINVAL) | Some(libc::ENOSYS) | Some(libc::EOPNOTSUPP) => {
                // SAFETY: path arguments are live NUL-terminated CStrings, the
                // descriptors stay open for the call, out-pointers point to locals.
                cvt(unsafe { libc::linkat(dir, f.as_ptr(), dir, t.as_ptr(), 0) })?;
                // SAFETY: path arguments are live NUL-terminated CStrings, the
                // descriptors stay open for the call, out-pointers point to locals.
                unsafe {
                    libc::unlinkat(dir, f.as_ptr(), 0);
                }
                Ok(())
            }
            _ => Err(e),
        }
    }

    pub fn renameat_replace(dir: RawFd, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let f = cstr(from)?;
        let t = cstr(to)?;
        // SAFETY: path arguments are live NUL-terminated CStrings, the
        // descriptors stay open for the call, out-pointers point to locals.
        cvt(unsafe { libc::renameat(dir, f.as_ptr(), dir, t.as_ptr()) }).map(|_| ())
    }

    /// No-replace rename of whole paths (same directory not required).
    pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
        let f = cstr(from.as_os_str())?;
        let t = cstr(to.as_os_str())?;
        // SAFETY: path arguments are live NUL-terminated CStrings, the
        // descriptors stay open for the call, out-pointers point to locals.
        let r = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                f.as_ptr(),
                libc::AT_FDCWD,
                t.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if r == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EINVAL) | Some(libc::ENOSYS) | Some(libc::EOPNOTSUPP) => {
                std::fs::hard_link(from, to)?;
                let _ = std::fs::remove_file(from);
                Ok(())
            }
            _ => Err(e),
        }
    }

    pub fn timespec(t: SystemTime) -> libc::timespec {
        let (sec, nsec) = match t.duration_since(UNIX_EPOCH) {
            Ok(d) => (d.as_secs().min(i64::MAX as u64) as i64, d.subsec_nanos()),
            Err(e) => {
                let d = e.duration();
                // Before 1970: whole seconds towards the past.
                let s = i64::try_from(d.as_secs())
                    .unwrap_or(i64::MAX)
                    .saturating_add(i64::from(d.subsec_nanos() > 0));
                let n = if d.subsec_nanos() > 0 {
                    1_000_000_000 - d.subsec_nanos()
                } else {
                    0
                };
                (-s, n)
            }
        };
        libc::timespec {
            tv_sec: sec as libc::time_t,
            tv_nsec: nsec as _,
        }
    }

    pub fn set_times(fd: RawFd, mtime: SystemTime) {
        let ts = [timespec(mtime), timespec(mtime)];
        // SAFETY: path arguments are live NUL-terminated CStrings, the
        // descriptors stay open for the call, out-pointers point to locals.
        unsafe {
            libc::futimens(fd, ts.as_ptr());
        }
    }

    pub fn mtime_of(st: &Stat) -> SystemTime {
        st.modified()
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::time::Duration;

        #[test]
        fn timespec_extremes_saturate() {
            let min = UNIX_EPOCH.checked_sub(Duration::from_secs(i64::MAX as u64));
            if let Some(t) = min {
                assert_eq!(timespec(t).tv_sec, -i64::MAX);
            }
            let max = UNIX_EPOCH.checked_add(Duration::from_secs(u64::MAX / 2));
            if let Some(t) = max {
                assert_eq!(timespec(t).tv_sec, i64::MAX);
            }
        }

        #[test]
        fn timespec_before_epoch() {
            let t = UNIX_EPOCH - Duration::from_millis(1500);
            let ts = timespec(t);
            assert_eq!(ts.tv_sec, -2);
            assert_eq!(ts.tv_nsec, 500_000_000);
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CString, OsStr};
    use std::fs::File;
    use std::io;
    use std::os::fd::{FromRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::stat::Stat;

    pub fn cstr(name: &OsStr) -> io::Result<CString> {
        CString::new(name.as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    }

    pub fn cvt(r: libc::c_int) -> io::Result<libc::c_int> {
        if r < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(r)
        }
    }

    pub fn openat_dir(dir: RawFd, name: &OsStr) -> io::Result<OwnedFd> {
        let c = cstr(name)?;
        // SAFETY: path arguments are live NUL-terminated CStrings, the
        // descriptors stay open for the call, out-pointers point to locals.
        let fd = cvt(unsafe {
            libc::openat(
                dir,
                c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        })
        .map_err(|e| {
            if e.raw_os_error() == Some(libc::ELOOP) || e.raw_os_error() == Some(libc::ENOTDIR) {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "{} is not a directory (symbolic links are not followed)",
                        name.to_string_lossy()
                    ),
                )
            } else {
                e
            }
        })?;
        // SAFETY: `fd` was just returned by a successful open call.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    pub fn open_dir_path(
        path: &Path,
        on_error: impl FnOnce(io::Error) -> io::Error,
    ) -> io::Result<OwnedFd> {
        let c = cstr(path.as_os_str())?;
        // SAFETY: path arguments are live NUL-terminated CStrings.
        let fd = cvt(unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        })
        .map_err(on_error)?;
        // SAFETY: `fd` was just returned by a successful open call.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    pub fn open_file_at(dir: RawFd, name: &OsStr) -> io::Result<File> {
        let c = cstr(name)?;
        // SAFETY: path arguments are live NUL-terminated CStrings.
        let fd = cvt(unsafe {
            libc::openat(
                dir,
                c.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        })?;
        // SAFETY: `fd` was just returned by a successful open call.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    pub fn create_excl_at(dir: RawFd, name: &OsStr, mode: u32) -> io::Result<File> {
        let c = cstr(name)?;
        // SAFETY: path arguments are live NUL-terminated CStrings.
        let fd = cvt(unsafe {
            libc::openat(
                dir,
                c.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                (mode & 0o777) as libc::c_uint,
            )
        })?;
        // SAFETY: `fd` was just returned by a successful open call.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    pub fn open_path_nofollow_nonblock(path: &Path) -> io::Result<File> {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
    }

    pub fn mkdirat(dir: RawFd, name: &OsStr, mode: libc::mode_t) -> io::Result<bool> {
        let c = cstr(name)?;
        // SAFETY: path arguments are live NUL-terminated CStrings.
        match cvt(unsafe { libc::mkdirat(dir, c.as_ptr(), mode) }) {
            Ok(_) => Ok(true),
            Err(e) if e.raw_os_error() == Some(libc::EEXIST) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn lstatat(dir: RawFd, name: &OsStr) -> io::Result<Option<Stat>> {
        let c = cstr(name)?;
        // SAFETY: a plain C struct; all-zero bytes are valid.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: path arguments are live NUL-terminated CStrings.
        match cvt(unsafe { libc::fstatat(dir, c.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) }) {
            Ok(_) => Ok(Some(Stat::from_raw(&st))),
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn unlinkat(dir: RawFd, name: &OsStr) {
        if let Ok(c) = cstr(name) {
            // SAFETY: path arguments are live NUL-terminated CStrings.
            unsafe {
                libc::unlinkat(dir, c.as_ptr(), 0);
            }
        }
    }

    /// No-replace rename in `dir`: `renameatx_np(RENAME_EXCL)`, or
    /// `linkat` + `unlinkat` where the file system lacks it. `AlreadyExists`
    /// if `to` exists.
    pub fn renameat_noreplace(dir: RawFd, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let f = cstr(from)?;
        let t = cstr(to)?;
        // SAFETY: path arguments are live NUL-terminated CStrings.
        let r = unsafe { libc::renameatx_np(dir, f.as_ptr(), dir, t.as_ptr(), libc::RENAME_EXCL) };
        if r == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EINVAL)
            | Some(libc::ENOSYS)
            | Some(libc::ENOTSUP)
            | Some(libc::EOPNOTSUPP) => {
                // SAFETY: path arguments are live NUL-terminated CStrings.
                cvt(unsafe { libc::linkat(dir, f.as_ptr(), dir, t.as_ptr(), 0) })?;
                // SAFETY: path arguments are live NUL-terminated CStrings.
                unsafe {
                    libc::unlinkat(dir, f.as_ptr(), 0);
                }
                Ok(())
            }
            _ => Err(e),
        }
    }

    pub fn renameat_replace(dir: RawFd, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let f = cstr(from)?;
        let t = cstr(to)?;
        // SAFETY: path arguments are live NUL-terminated CStrings.
        cvt(unsafe { libc::renameat(dir, f.as_ptr(), dir, t.as_ptr()) }).map(|_| ())
    }

    pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
        let f = cstr(from.as_os_str())?;
        let t = cstr(to.as_os_str())?;
        // SAFETY: path arguments are live NUL-terminated CStrings.
        let r = unsafe {
            libc::renameatx_np(
                libc::AT_FDCWD,
                f.as_ptr(),
                libc::AT_FDCWD,
                t.as_ptr(),
                libc::RENAME_EXCL,
            )
        };
        if r == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EINVAL)
            | Some(libc::ENOSYS)
            | Some(libc::ENOTSUP)
            | Some(libc::EOPNOTSUPP) => {
                std::fs::hard_link(from, to)?;
                let _ = std::fs::remove_file(from);
                Ok(())
            }
            _ => Err(e),
        }
    }

    pub fn timespec(t: SystemTime) -> libc::timespec {
        let (sec, nsec) = match t.duration_since(UNIX_EPOCH) {
            Ok(d) => (d.as_secs().min(i64::MAX as u64) as i64, d.subsec_nanos()),
            Err(e) => {
                let d = e.duration();
                let s = i64::try_from(d.as_secs())
                    .unwrap_or(i64::MAX)
                    .saturating_add(i64::from(d.subsec_nanos() > 0));
                let n = if d.subsec_nanos() > 0 {
                    1_000_000_000 - d.subsec_nanos()
                } else {
                    0
                };
                (-s, n)
            }
        };
        libc::timespec {
            tv_sec: sec as libc::time_t,
            tv_nsec: nsec as _,
        }
    }

    pub fn set_times(fd: RawFd, mtime: SystemTime) {
        let ts = [timespec(mtime), timespec(mtime)];
        // SAFETY: `fd` is open, `ts` holds two timespecs.
        unsafe {
            libc::futimens(fd, ts.as_ptr());
        }
    }

    pub fn mtime_of(st: &Stat) -> SystemTime {
        st.modified()
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use imp::*;
