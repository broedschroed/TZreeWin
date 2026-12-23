// SPDX-License-Identifier: GPL-3.0-or-later

//! Directory descriptors and single names: the system calls of the
//! directory operations. Everything works on directory descriptors and
//! single names, so that no step follows a symbolic link, however the tree
//! is changed by others in the meantime.

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{CStr, CString, OsStr, OsString};
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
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
    /// For passing through only: needs no read permission.
    const LOCATE_FLAGS: libc::c_int = libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC;

    /// Opens a directory by path, following symbolic links: only for paths the
    /// user chose (the tree root, a destination).
    pub fn open_path(path: &Path) -> io::Result<OwnedFd> {
        open_flags(path, DIR_FLAGS)
    }

    /// [`open_path`] for a descriptor to look names up in, not to read.
    pub fn locate(path: &Path) -> io::Result<OwnedFd> {
        open_flags(path, LOCATE_FLAGS)
    }

    fn open_flags(path: &Path, flags: libc::c_int) -> io::Result<OwnedFd> {
        let c = cstr(path.as_os_str())?;
        // SAFETY: `c` is a live NUL-terminated string.
        cvt(unsafe { libc::open(c.as_ptr(), flags) }).map(owned)
    }

    /// A descriptor naming `name` in `dir` (or the path `name`) without opening
    /// it for reading or writing. A symbolic link is not followed: the
    /// descriptor names the link.
    pub fn open_entry(dir: Option<RawFd>, name: &OsStr) -> io::Result<OwnedFd> {
        let c = cstr(name)?;
        let flags = libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        // SAFETY: `c` is a live NUL-terminated string, `dir` is open.
        cvt(unsafe { libc::openat(dir.unwrap_or(libc::AT_FDCWD), c.as_ptr(), flags) }).map(owned)
    }

    /// Opens the directory `name` in `dir`. A symbolic link is never followed.
    pub fn open_child(dir: RawFd, name: &OsStr) -> io::Result<OwnedFd> {
        open_child_flags(dir, name, DIR_FLAGS)
    }

    /// [`open_child`] for a descriptor to look names up in, not to read.
    pub fn locate_child(dir: RawFd, name: &OsStr) -> io::Result<OwnedFd> {
        open_child_flags(dir, name, LOCATE_FLAGS)
    }

    fn open_child_flags(dir: RawFd, name: &OsStr, flags: libc::c_int) -> io::Result<OwnedFd> {
        let c = cstr(name)?;
        // SAFETY: `c` is a live NUL-terminated string, `dir` is open.
        cvt(unsafe { libc::openat(dir, c.as_ptr(), flags | libc::O_NOFOLLOW) })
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
        if !crate::noreplace::noreplace_unsupported(&e) {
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

    /// Like [`open_child`], but never into another mounted file system (also
    /// not a bind mount of the same one): that fails with `CrossesDevices`.
    /// A directory on another device (a btrfs subvolume) is not entered either.
    /// Kernels without `openat2` only compare the device numbers.
    pub fn open_child_same_mount(dir: RawFd, name: &OsStr) -> io::Result<OwnedFd> {
        open_child_same_device(dir, name, |fd| Ok(fstat(fd)?.st_dev))
    }

    /// [`open_child_same_mount`] with the device numbers as `device` reports
    /// them (a seam for tests).
    fn open_child_same_device(
        dir: RawFd,
        name: &OsStr,
        device: impl Fn(RawFd) -> io::Result<u64>,
    ) -> io::Result<OwnedFd> {
        let c = cstr(name)?;
        // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
        let mut how: libc::open_how = unsafe { std::mem::zeroed() };
        how.flags = (DIR_FLAGS | libc::O_NOFOLLOW) as u64;
        how.resolve = libc::RESOLVE_NO_XDEV | libc::RESOLVE_NO_SYMLINKS;
        // SAFETY: `c` is a live string, `how` a local of the size passed.
        let r = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                dir,
                c.as_ptr(),
                &how as *const libc::open_how,
                std::mem::size_of::<libc::open_how>(),
            )
        };
        let child = if r >= 0 {
            owned(r as libc::c_int)
        } else {
            let e = io::Error::last_os_error();
            match e.raw_os_error() {
                Some(libc::EXDEV) => return Err(mounted()),
                Some(libc::ELOOP | libc::ENOTDIR) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not a directory (symbolic links are not followed)",
                    ))
                }
                Some(libc::ENOSYS) => open_child(dir, name)?,
                _ => return Err(e),
            }
        };
        // A btrfs subvolume or snapshot is no mount, so openat2 enters it.
        if device(child.as_raw_fd())? != device(dir)? {
            return Err(mounted());
        }
        Ok(child)
    }

    fn mounted() -> io::Error {
        io::Error::new(
            io::ErrorKind::CrossesDevices,
            "another file system (a mount or subvolume) is here, left alone",
        )
    }

    /// The names in the directory `dir` (without `.` and `..`), sorted.
    pub fn list(dir: RawFd) -> io::Result<Vec<OsString>> {
        // A descriptor of its own: fdopendir takes it over and reads from the
        // start.
        let c = cstr(OsStr::new("."))?;
        // SAFETY: `c` is a live string, `dir` is open.
        let fd = owned(cvt(unsafe { libc::openat(dir, c.as_ptr(), DIR_FLAGS) })?);
        // SAFETY: `fd` is an open directory descriptor.
        let stream = unsafe { libc::fdopendir(fd.as_raw_fd()) };
        if stream.is_null() {
            return Err(io::Error::last_os_error());
        }
        // closedir closes it now.
        let _ = fd.into_raw_fd();
        let mut names = Vec::new();
        let result = loop {
            crate::errno::clear_errno();
            // SAFETY: `stream` is open until closedir below.
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                let e = io::Error::last_os_error();
                break match e.raw_os_error() {
                    Some(0) | None => Ok(()),
                    _ => Err(e),
                };
            }
            // SAFETY: d_name is NUL-terminated and valid until the next call.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if name != b"." && name != b".." {
                names.push(OsStr::from_bytes(name).to_owned());
            }
        };
        // SAFETY: `stream` is open and not used afterwards.
        unsafe { libc::closedir(stream) };
        names.sort();
        result.map(|()| names)
    }

    /// Gives the open directory the permissions and times of `st` (best
    /// effort: not every file system can store them).
    pub fn copy_attributes(fd: RawFd, st: &libc::stat) {
        let times = [
            libc::timespec {
                tv_sec: st.st_atime,
                tv_nsec: st.st_atime_nsec,
            },
            libc::timespec {
                tv_sec: st.st_mtime,
                tv_nsec: st.st_mtime_nsec,
            },
        ];
        // SAFETY: `fd` is open, `times` holds the two entries futimens reads.
        unsafe {
            libc::fchmod(fd, st.st_mode & 0o7777);
            libc::futimens(fd, times.as_ptr());
        }
    }

    pub fn is_dir(st: &libc::stat) -> bool {
        st.st_mode & libc::S_IFMT == libc::S_IFDIR
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// `/proc` is a mount of its own on every Linux system; nothing is
        /// changed here.
        #[test]
        fn a_mounted_file_system_is_not_entered() {
            let root = open_path(Path::new("/")).unwrap();
            let e = open_child_same_mount(root.as_raw_fd(), OsStr::new("proc")).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::CrossesDevices, "{e}");
        }

        /// A btrfs subvolume or snapshot is no mount, but has a device number
        /// of its own.
        #[test]
        fn another_device_is_not_entered_even_without_a_mount() {
            let t = tempfile::tempdir().unwrap();
            std::fs::create_dir(t.path().join("d")).unwrap();
            let root = open_path(t.path()).unwrap();
            let parent = root.as_raw_fd();
            let e = open_child_same_device(parent, OsStr::new("d"), |fd| {
                Ok(if fd == parent { 1 } else { 2 })
            })
            .unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::CrossesDevices, "{e}");
        }

        #[test]
        fn neither_a_symlink() {
            let t = tempfile::tempdir().unwrap();
            std::fs::create_dir(t.path().join("d")).unwrap();
            std::os::unix::fs::symlink("d", t.path().join("l")).unwrap();
            let root = open_path(t.path()).unwrap();
            assert!(open_child_same_mount(root.as_raw_fd(), OsStr::new("d")).is_ok());
            assert!(open_child_same_mount(root.as_raw_fd(), OsStr::new("l")).is_err());
            assert!(open_child(root.as_raw_fd(), OsStr::new("l")).is_err());
            assert_eq!(list(root.as_raw_fd()).unwrap(), ["d", "l"]);
        }
    }
}

#[cfg(target_os = "linux")]
pub use imp::*;
