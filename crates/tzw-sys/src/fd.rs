// SPDX-License-Identifier: GPL-3.0-or-later

//! Directory descriptors and single names: the system calls of the
//! directory operations. Everything works on directory descriptors and
//! single names, so that no step follows a symbolic link, however the tree
//! is changed by others in the meantime.

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{CStr, CString, OsStr, OsString};
    use std::fs::File;
    use std::io;
    use std::marker::PhantomData;
    use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};

    use crate::stat::Stat;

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
    pub fn lstat_at(dir: RawFd, name: &OsStr) -> io::Result<Option<Stat>> {
        let c = cstr(name)?;
        // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `c` is a live string, `st` a local of the right type.
        match cvt(unsafe { libc::fstatat(dir, c.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) }) {
            Ok(_) => Ok(Some(Stat::from_raw(&st))),
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn fstat(fd: RawFd) -> io::Result<Stat> {
        // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `st` is a local of the right type.
        cvt(unsafe { libc::fstat(fd, &mut st) })?;
        Ok(Stat::from_raw(&st))
    }

    pub fn ident(fd: &OwnedFd) -> io::Result<Ident> {
        Ok(fstat(fd.as_raw_fd())?.ident())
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
        if !lstat_at(from, from_name)?.is_some_and(|st| st.is_dir()) {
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
        open_child_same_device(dir, name, |fd| Ok(fstat(fd)?.dev))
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
    pub fn copy_attributes(fd: RawFd, st: &Stat) {
        let times = st.timespecs();
        // SAFETY: `fd` is open, `times` holds the two entries futimens reads.
        unsafe {
            libc::fchmod(fd, st.permissions() as libc::mode_t);
            libc::futimens(fd, times.as_ptr());
        }
    }

    /// An opened directory. The file commands act on its entries by
    /// descriptor and name ([`Loc`]), never by a path through it.
    #[derive(Debug)]
    pub struct Dir(OwnedFd);

    impl Dir {
        /// Takes over an open directory descriptor.
        pub fn from_fd(fd: OwnedFd) -> Dir {
            Dir(fd)
        }

        /// Opens the directory `path` for reading (see [`open_path`]: links
        /// are followed, only for paths the user chose).
        pub fn open_path(path: &Path) -> io::Result<Dir> {
            open_path(path).map(Dir)
        }

        /// Opens the directory `path` to look names up in (see [`locate`]).
        pub fn locate_path(path: &Path) -> io::Result<Dir> {
            locate(path).map(Dir)
        }

        /// The subdirectory `name`, opened for reading; a link is never
        /// followed (see [`open_child`]).
        pub fn open_child(&self, name: &OsStr) -> io::Result<Dir> {
            open_child(self.0.as_raw_fd(), name).map(Dir)
        }

        /// The subdirectory `name` to look names up in (see
        /// [`locate_child`]).
        pub fn locate_child(&self, name: &OsStr) -> io::Result<Dir> {
            locate_child(self.0.as_raw_fd(), name).map(Dir)
        }

        /// Creates the directory `name`; `false` if something of that name
        /// exists (see [`mkdir_at`]).
        pub fn mkdir(&self, name: &OsStr, mode: u32) -> io::Result<bool> {
            mkdir_at(self.0.as_raw_fd(), name, mode as libc::mode_t)
        }

        /// The status of the directory itself.
        pub fn stat(&self) -> io::Result<Stat> {
            fstat(self.0.as_raw_fd())
        }

        /// The names in the directory (see [`list`]).
        pub fn list(&self) -> io::Result<Vec<OsString>> {
            list(self.0.as_raw_fd())
        }

        /// The directory opened once more for reading, as a `File` that can
        /// be flushed (`fsync`, `syncfs`): `openat(dir, ".")`.
        pub fn open_for_sync(&self) -> io::Result<File> {
            let c = cstr(OsStr::new("."))?;
            let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
            // SAFETY: `c` is a live NUL-terminated string, the descriptor is open.
            cvt(unsafe { libc::openat(self.0.as_raw_fd(), c.as_ptr(), flags) })
                .map(|fd| File::from(owned(fd)))
        }

        /// The entry `name` of the directory.
        pub fn at<'a>(&'a self, name: &'a OsStr) -> Loc<'a> {
            Loc::new(self.0.as_fd(), name)
        }
    }

    impl AsFd for Dir {
        fn as_fd(&self) -> BorrowedFd<'_> {
            self.0.as_fd()
        }
    }

    impl AsRawFd for Dir {
        fn as_raw_fd(&self) -> RawFd {
            self.0.as_raw_fd()
        }
    }

    /// One entry of an open directory: the directory's descriptor and a
    /// single name. Every call is the `*at` system call on that descriptor,
    /// so it reaches exactly the entry of the opened directory, whatever
    /// happens to the directory's path meanwhile. A [`Loc::path`] is a path
    /// relative to the working directory instead (`AT_FDCWD`).
    ///
    /// Errors are those the system reports (errno), as the standard
    /// library's path functions give them.
    #[derive(Debug, Clone, Copy)]
    pub struct Loc<'a> {
        dir: RawFd,
        name: &'a OsStr,
        _dir: PhantomData<BorrowedFd<'a>>,
    }

    /// The error of a name with a NUL byte, as the standard library gives it.
    fn nul_error() -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "file name contained an unexpected NUL byte",
        )
    }

    impl<'a> Loc<'a> {
        /// The entry `name` of the open directory `dir`. `name` is one
        /// name, without `/` (the callers take names from the directory or
        /// check typed ones).
        pub fn new(dir: BorrowedFd<'a>, name: &'a OsStr) -> Loc<'a> {
            debug_assert!(!name.as_bytes().contains(&b'/'), "a path, not a name");
            Loc {
                dir: dir.as_raw_fd(),
                name,
                _dir: PhantomData,
            }
        }

        /// The path `path`, relative to the working directory if not
        /// absolute (where no directory is open).
        pub fn path(path: &'a Path) -> Loc<'a> {
            Loc {
                dir: libc::AT_FDCWD,
                name: path.as_os_str(),
                _dir: PhantomData,
            }
        }

        /// The name (for a [`Loc::path`]: the path).
        pub fn name(&self) -> &'a OsStr {
            self.name
        }

        /// The directory's descriptor (`AT_FDCWD` for a [`Loc::path`]), for
        /// a system call of one's own with [`Loc::name`].
        pub fn dir_fd(&self) -> RawFd {
            self.dir
        }

        /// The entry `name` of the same directory. Only for entries of an
        /// open directory: next to a [`Loc::path`] it would be a name in the
        /// working directory, so that is refused (`InvalidInput`).
        pub fn sibling<'b>(&self, name: &'b OsStr) -> io::Result<Loc<'b>>
        where
            'a: 'b,
        {
            if self.dir == libc::AT_FDCWD {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "no directory is open beside a path",
                ));
            }
            Ok(Loc {
                dir: self.dir,
                name,
                _dir: PhantomData,
            })
        }

        fn c(&self) -> io::Result<CString> {
            CString::new(self.name.as_bytes()).map_err(|_| nul_error())
        }

        fn stat_flags(&self, flags: libc::c_int) -> io::Result<Stat> {
            let c = self.c()?;
            // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            // SAFETY: `c` is a live string, `st` a local of the right type, the
            // directory is open (or `AT_FDCWD`).
            cvt(unsafe { libc::fstatat(self.dir, c.as_ptr(), &mut st, flags) })?;
            Ok(Stat::from_raw(&st))
        }

        /// The status of the entry itself (a link is not followed); a
        /// missing entry is the system's `ENOENT` error (`NotFound`).
        pub fn symlink_metadata(&self) -> io::Result<Stat> {
            self.stat_flags(libc::AT_SYMLINK_NOFOLLOW)
        }

        /// [`Loc::symlink_metadata`], `None` if there is no such entry.
        pub fn lstat(&self) -> io::Result<Option<Stat>> {
            match self.symlink_metadata() {
                Ok(st) => Ok(Some(st)),
                Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(None),
                Err(e) => Err(e),
            }
        }

        /// The status of what the entry leads to (a link is followed).
        pub fn stat_follow(&self) -> io::Result<Stat> {
            self.stat_flags(0)
        }

        fn open(&self, flags: libc::c_int, mode: libc::c_uint) -> io::Result<File> {
            let c = self.c()?;
            // SAFETY: `c` is a live string, the directory is open (or `AT_FDCWD`).
            cvt(unsafe { libc::openat(self.dir, c.as_ptr(), flags, mode) })
                .map(|fd| File::from(owned(fd)))
        }

        /// Opens the entry for reading without following a link, without
        /// blocking on a FIFO and without becoming its controlling terminal.
        pub fn open_read_nofollow_nonblock(&self) -> io::Result<File> {
            let flags = libc::O_RDONLY
                | libc::O_NOFOLLOW
                | libc::O_NONBLOCK
                | libc::O_NOCTTY
                | libc::O_CLOEXEC;
            self.open(flags, 0o666)
        }

        /// Creates the entry as a new, empty file for writing with the
        /// permissions `mode` (less the umask); `AlreadyExists` if anything
        /// of that name is there (a link too, which is never followed).
        pub fn create_new(&self, mode: u32) -> io::Result<File> {
            let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
            self.open(flags, mode as libc::c_uint)
        }

        /// Writes `data` as the whole content of the entry, creating it if
        /// needed (as `std::fs::write`; a link is followed).
        pub fn write_file(&self, data: &[u8]) -> io::Result<()> {
            use std::io::Write;
            let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC;
            self.open(flags, 0o666)?.write_all(data)
        }

        fn unlink_flags(&self, flags: libc::c_int) -> io::Result<()> {
            let c = self.c()?;
            // SAFETY: `c` is a live string, the directory is open (or `AT_FDCWD`).
            cvt(unsafe { libc::unlinkat(self.dir, c.as_ptr(), flags) }).map(|_| ())
        }

        /// Removes the entry; never a directory.
        pub fn unlink(&self) -> io::Result<()> {
            self.unlink_flags(0)
        }

        /// Removes the entry if it is an empty directory.
        pub fn rmdir(&self) -> io::Result<()> {
            self.unlink_flags(libc::AT_REMOVEDIR)
        }

        /// Renames the entry to `to`, replacing what is there (`renameat`).
        pub fn rename_to(&self, to: &Loc) -> io::Result<()> {
            let (f, t) = (self.c()?, to.c()?);
            // SAFETY: both strings are live, both directories open (or `AT_FDCWD`).
            cvt(unsafe { libc::renameat(self.dir, f.as_ptr(), to.dir, t.as_ptr()) }).map(|_| ())
        }

        /// Renames the entry to `to` atomically and never replaces `to`
        /// (`renameat2` with `RENAME_NOREPLACE`): `AlreadyExists` if it is
        /// there. `EINVAL` or `ENOSYS` mean the file system or kernel cannot
        /// do it (see [`crate::noreplace::noreplace_unsupported`]).
        /// A name with a NUL byte gives the text of the path function
        /// [`crate::noreplace::rename_noreplace`] ("path contains a NUL byte").
        pub fn rename_noreplace_to(&self, to: &Loc) -> io::Result<()> {
            let nul = |_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte");
            let (f, t) = (self.c().map_err(nul)?, to.c().map_err(nul)?);
            // SAFETY: both strings are live, both directories open (or `AT_FDCWD`).
            cvt(unsafe {
                libc::renameat2(
                    self.dir,
                    f.as_ptr(),
                    to.dir,
                    t.as_ptr(),
                    libc::RENAME_NOREPLACE,
                )
            })
            .map(|_| ())
        }

        /// Makes `to` another name of the entry (`linkat` without following
        /// a link); never replaces `to`.
        pub fn hard_link_to(&self, to: &Loc) -> io::Result<()> {
            let (f, t) = (self.c()?, to.c()?);
            // SAFETY: both strings are live, both directories open (or `AT_FDCWD`).
            cvt(unsafe { libc::linkat(self.dir, f.as_ptr(), to.dir, t.as_ptr(), 0) }).map(|_| ())
        }

        /// Creates the entry as a symbolic link to `target`.
        pub fn symlink(&self, target: &Path) -> io::Result<()> {
            let t = CString::new(target.as_os_str().as_bytes()).map_err(|_| nul_error())?;
            let c = self.c()?;
            // SAFETY: both strings are live, the directory is open (or `AT_FDCWD`).
            cvt(unsafe { libc::symlinkat(t.as_ptr(), self.dir, c.as_ptr()) }).map(|_| ())
        }

        /// The target of the link the entry is (the buffer grows as in
        /// `std::fs::read_link`).
        pub fn read_link(&self) -> io::Result<PathBuf> {
            let c = self.c()?;
            let mut buf: Vec<u8> = Vec::with_capacity(256);
            loop {
                // SAFETY: `c` is a live string, `buf` has room for `capacity`
                // bytes, the directory is open (or `AT_FDCWD`).
                let n = unsafe {
                    libc::readlinkat(
                        self.dir,
                        c.as_ptr(),
                        buf.as_mut_ptr().cast(),
                        buf.capacity(),
                    )
                };
                if n < 0 {
                    return Err(io::Error::last_os_error());
                }
                let n = n as usize;
                // SAFETY: the kernel wrote `n <= capacity` bytes.
                unsafe { buf.set_len(n) };
                if n != buf.capacity() {
                    buf.shrink_to_fit();
                    return Ok(PathBuf::from(OsString::from_vec(buf)));
                }
                buf.reserve(1);
            }
        }

        /// True if the file system holding the entry makes inode numbers up
        /// (see [`crate::durable::synthetic_inodes_at`]); false if that
        /// cannot be found out.
        pub fn synthetic_inodes(&self) -> bool {
            if self.dir == libc::AT_FDCWD {
                let p = Path::new(self.name);
                crate::durable::synthetic_inodes_at(p.parent().unwrap_or(Path::new(".")))
            } else {
                crate::durable::synthetic_inodes_fd(self.dir)
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// `/proc` is a mount of its own on every Linux system.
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

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CStr, CString, OsStr, OsString};
    use std::fs::File;
    use std::io;
    use std::marker::PhantomData;
    use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};

    use crate::stat::Stat;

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
        // SAFETY: `fd` was just returned by a successful open call.
        unsafe { OwnedFd::from_raw_fd(fd) }
    }

    // macOS has no O_PATH; O_RDONLY|O_DIRECTORY needs read permission on the
    // directory (a directory with --x only is refused — safe direction).
    const DIR_FLAGS: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;

    pub fn open_path(path: &Path) -> io::Result<OwnedFd> {
        open_flags(path, DIR_FLAGS)
    }

    pub fn locate(path: &Path) -> io::Result<OwnedFd> {
        // No O_PATH: use the same flags as open_path.
        open_flags(path, DIR_FLAGS)
    }

    fn open_flags(path: &Path, flags: libc::c_int) -> io::Result<OwnedFd> {
        let c = cstr(path.as_os_str())?;
        // SAFETY: `c` is a live NUL-terminated string.
        cvt(unsafe { libc::open(c.as_ptr(), flags) }).map(owned)
    }

    /// Opens `name` in `dir` without following a link (for entries, not
    /// directories). Used by `open_entry` compatibility callers.
    pub fn open_entry(dir: Option<RawFd>, name: &OsStr) -> io::Result<OwnedFd> {
        // macOS has no O_PATH; open O_RDONLY|O_NOFOLLOW instead.  For a
        // regular file this works; for a directory the caller (target.rs) uses
        // the macOS imp which never calls open_entry.
        let c = cstr(name)?;
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        // SAFETY: `c` is a live NUL-terminated string, `dir` is open.
        cvt(unsafe { libc::openat(dir.unwrap_or(libc::AT_FDCWD), c.as_ptr(), flags) }).map(owned)
    }

    pub fn open_child(dir: RawFd, name: &OsStr) -> io::Result<OwnedFd> {
        open_child_flags(dir, name, DIR_FLAGS)
    }

    pub fn locate_child(dir: RawFd, name: &OsStr) -> io::Result<OwnedFd> {
        // No O_PATH: same as open_child.
        open_child_flags(dir, name, DIR_FLAGS)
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

    pub fn lstat_at(dir: RawFd, name: &OsStr) -> io::Result<Option<Stat>> {
        let c = cstr(name)?;
        // SAFETY: a plain C struct; all-zero bytes are a valid value.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `c` is a live string, `st` a local.
        match cvt(unsafe { libc::fstatat(dir, c.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) }) {
            Ok(_) => Ok(Some(Stat::from_raw(&st))),
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn fstat(fd: RawFd) -> io::Result<Stat> {
        // SAFETY: a plain C struct; all-zero bytes are a valid value.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `st` is a local.
        cvt(unsafe { libc::fstat(fd, &mut st) })?;
        Ok(Stat::from_raw(&st))
    }

    pub fn ident(fd: &OwnedFd) -> io::Result<Ident> {
        Ok(fstat(fd.as_raw_fd())?.ident())
    }

    pub fn mkdir_at(dir: RawFd, name: &OsStr, mode: libc::mode_t) -> io::Result<bool> {
        let c = cstr(name)?;
        // SAFETY: `c` is a live NUL-terminated string, `dir` is open.
        match cvt(unsafe { libc::mkdirat(dir, c.as_ptr(), mode) }) {
            Ok(_) => Ok(true),
            Err(e) if e.raw_os_error() == Some(libc::EEXIST) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn remove_at(dir: RawFd, name: &OsStr, is_dir: bool) -> io::Result<()> {
        let c = cstr(name)?;
        let flags = if is_dir { libc::AT_REMOVEDIR } else { 0 };
        // SAFETY: `c` is a live NUL-terminated string, `dir` is open.
        cvt(unsafe { libc::unlinkat(dir, c.as_ptr(), flags) }).map(|_| ())
    }

    /// Directory rename without replacing: `renameatx_np(RENAME_EXCL)` on
    /// APFS/HFS+; check-then-rename fallback for other file systems.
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
            libc::renameatx_np(from, f.as_ptr(), to, t.as_ptr(), libc::RENAME_EXCL)
        };
        if r == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if !crate::noreplace::noreplace_unsupported(&e) {
            return Err(e);
        }
        if !lstat_at(from, from_name)?.is_some_and(|st| st.is_dir()) {
            return Err(io::Error::other("not a directory"));
        }
        if lstat_at(to, to_name)?.is_some() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        // SAFETY: both strings are live, both descriptors open.
        cvt(unsafe { libc::renameat(from, f.as_ptr(), to, t.as_ptr()) }).map(|_| ())
    }

    /// Like `open_child`, but never into another mounted file system.
    /// macOS has no `openat2`; compares `st_dev` of child and parent.
    pub fn open_child_same_mount(dir: RawFd, name: &OsStr) -> io::Result<OwnedFd> {
        open_child_same_device(dir, name, |fd| Ok(fstat(fd)?.dev))
    }

    fn open_child_same_device(
        dir: RawFd,
        name: &OsStr,
        device: impl Fn(RawFd) -> io::Result<u64>,
    ) -> io::Result<OwnedFd> {
        let child = open_child(dir, name)?;
        if device(child.as_raw_fd())? != device(dir)? {
            return Err(mounted());
        }
        Ok(child)
    }

    fn mounted() -> io::Error {
        io::Error::new(
            io::ErrorKind::CrossesDevices,
            "another file system (a mount) is here, left alone",
        )
    }

    pub fn list(dir: RawFd) -> io::Result<Vec<OsString>> {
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

    pub fn copy_attributes(fd: RawFd, st: &Stat) {
        let times = st.timespecs();
        // SAFETY: `fd` is open, `times` holds the two entries futimens reads.
        unsafe {
            libc::fchmod(fd, st.permissions() as libc::mode_t);
            libc::futimens(fd, times.as_ptr());
        }
    }

    #[derive(Debug)]
    pub struct Dir(OwnedFd);

    impl Dir {
        pub fn from_fd(fd: OwnedFd) -> Dir {
            Dir(fd)
        }

        pub fn open_path(path: &Path) -> io::Result<Dir> {
            open_path(path).map(Dir)
        }

        pub fn locate_path(path: &Path) -> io::Result<Dir> {
            locate(path).map(Dir)
        }

        pub fn open_child(&self, name: &OsStr) -> io::Result<Dir> {
            open_child(self.0.as_raw_fd(), name).map(Dir)
        }

        pub fn locate_child(&self, name: &OsStr) -> io::Result<Dir> {
            locate_child(self.0.as_raw_fd(), name).map(Dir)
        }

        pub fn mkdir(&self, name: &OsStr, mode: u32) -> io::Result<bool> {
            mkdir_at(self.0.as_raw_fd(), name, mode as libc::mode_t)
        }

        pub fn stat(&self) -> io::Result<Stat> {
            fstat(self.0.as_raw_fd())
        }

        pub fn list(&self) -> io::Result<Vec<OsString>> {
            list(self.0.as_raw_fd())
        }

        pub fn open_for_sync(&self) -> io::Result<File> {
            let c = cstr(OsStr::new("."))?;
            let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
            // SAFETY: `c` is a live NUL-terminated string, the descriptor is open.
            cvt(unsafe { libc::openat(self.0.as_raw_fd(), c.as_ptr(), flags) })
                .map(|fd| File::from(owned(fd)))
        }

        pub fn at<'a>(&'a self, name: &'a OsStr) -> Loc<'a> {
            Loc::new(self.0.as_fd(), name)
        }
    }

    impl AsFd for Dir {
        fn as_fd(&self) -> BorrowedFd<'_> {
            self.0.as_fd()
        }
    }

    impl AsRawFd for Dir {
        fn as_raw_fd(&self) -> RawFd {
            self.0.as_raw_fd()
        }
    }

    #[derive(Debug, Clone, Copy)]
    pub struct Loc<'a> {
        dir: RawFd,
        name: &'a OsStr,
        _dir: PhantomData<BorrowedFd<'a>>,
    }

    fn nul_error() -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "file name contained an unexpected NUL byte",
        )
    }

    impl<'a> Loc<'a> {
        pub fn new(dir: BorrowedFd<'a>, name: &'a OsStr) -> Loc<'a> {
            debug_assert!(!name.as_bytes().contains(&b'/'), "a path, not a name");
            Loc {
                dir: dir.as_raw_fd(),
                name,
                _dir: PhantomData,
            }
        }

        pub fn path(path: &'a Path) -> Loc<'a> {
            Loc {
                dir: libc::AT_FDCWD,
                name: path.as_os_str(),
                _dir: PhantomData,
            }
        }

        pub fn name(&self) -> &'a OsStr {
            self.name
        }

        pub fn dir_fd(&self) -> RawFd {
            self.dir
        }

        pub fn sibling<'b>(&self, name: &'b OsStr) -> io::Result<Loc<'b>>
        where
            'a: 'b,
        {
            if self.dir == libc::AT_FDCWD {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "no directory is open beside a path",
                ));
            }
            Ok(Loc {
                dir: self.dir,
                name,
                _dir: PhantomData,
            })
        }

        fn c(&self) -> io::Result<CString> {
            CString::new(self.name.as_bytes()).map_err(|_| nul_error())
        }

        fn stat_flags(&self, flags: libc::c_int) -> io::Result<Stat> {
            let c = self.c()?;
            // SAFETY: a plain C struct; all-zero bytes are a valid value.
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            // SAFETY: `c` is a live string, `st` a local, the directory is open.
            cvt(unsafe { libc::fstatat(self.dir, c.as_ptr(), &mut st, flags) })?;
            Ok(Stat::from_raw(&st))
        }

        pub fn symlink_metadata(&self) -> io::Result<Stat> {
            self.stat_flags(libc::AT_SYMLINK_NOFOLLOW)
        }

        pub fn lstat(&self) -> io::Result<Option<Stat>> {
            match self.symlink_metadata() {
                Ok(st) => Ok(Some(st)),
                Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(None),
                Err(e) => Err(e),
            }
        }

        pub fn stat_follow(&self) -> io::Result<Stat> {
            self.stat_flags(0)
        }

        fn open(&self, flags: libc::c_int, mode: libc::c_uint) -> io::Result<File> {
            let c = self.c()?;
            // SAFETY: `c` is a live string, the directory is open.
            cvt(unsafe { libc::openat(self.dir, c.as_ptr(), flags, mode) })
                .map(|fd| File::from(owned(fd)))
        }

        pub fn open_read_nofollow_nonblock(&self) -> io::Result<File> {
            let flags = libc::O_RDONLY
                | libc::O_NOFOLLOW
                | libc::O_NONBLOCK
                | libc::O_NOCTTY
                | libc::O_CLOEXEC;
            self.open(flags, 0o666)
        }

        pub fn create_new(&self, mode: u32) -> io::Result<File> {
            let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
            self.open(flags, mode as libc::c_uint)
        }

        pub fn write_file(&self, data: &[u8]) -> io::Result<()> {
            use std::io::Write;
            let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC;
            self.open(flags, 0o666)?.write_all(data)
        }

        fn unlink_flags(&self, flags: libc::c_int) -> io::Result<()> {
            let c = self.c()?;
            // SAFETY: `c` is a live string, the directory is open.
            cvt(unsafe { libc::unlinkat(self.dir, c.as_ptr(), flags) }).map(|_| ())
        }

        pub fn unlink(&self) -> io::Result<()> {
            self.unlink_flags(0)
        }

        pub fn rmdir(&self) -> io::Result<()> {
            self.unlink_flags(libc::AT_REMOVEDIR)
        }

        pub fn rename_to(&self, to: &Loc) -> io::Result<()> {
            let (f, t) = (self.c()?, to.c()?);
            // SAFETY: both strings are live, both directories open.
            cvt(unsafe { libc::renameat(self.dir, f.as_ptr(), to.dir, t.as_ptr()) }).map(|_| ())
        }

        /// No-replace rename: `renameatx_np(RENAME_EXCL)`.
        pub fn rename_noreplace_to(&self, to: &Loc) -> io::Result<()> {
            let nul = |_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte");
            let (f, t) = (self.c().map_err(nul)?, to.c().map_err(nul)?);
            // SAFETY: both strings are live, both directories open.
            let r = unsafe {
                libc::renameatx_np(self.dir, f.as_ptr(), to.dir, t.as_ptr(), libc::RENAME_EXCL)
            };
            if r == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        }

        pub fn hard_link_to(&self, to: &Loc) -> io::Result<()> {
            let (f, t) = (self.c()?, to.c()?);
            // SAFETY: both strings are live, both directories open.
            cvt(unsafe { libc::linkat(self.dir, f.as_ptr(), to.dir, t.as_ptr(), 0) }).map(|_| ())
        }

        pub fn symlink(&self, target: &Path) -> io::Result<()> {
            let t = CString::new(target.as_os_str().as_bytes()).map_err(|_| nul_error())?;
            let c = self.c()?;
            // SAFETY: both strings are live, the directory is open.
            cvt(unsafe { libc::symlinkat(t.as_ptr(), self.dir, c.as_ptr()) }).map(|_| ())
        }

        pub fn read_link(&self) -> io::Result<PathBuf> {
            let c = self.c()?;
            let mut buf: Vec<u8> = Vec::with_capacity(256);
            loop {
                // SAFETY: `c` is a live string, `buf` has room for `capacity` bytes.
                let n = unsafe {
                    libc::readlinkat(
                        self.dir,
                        c.as_ptr(),
                        buf.as_mut_ptr().cast(),
                        buf.capacity(),
                    )
                };
                if n < 0 {
                    return Err(io::Error::last_os_error());
                }
                let n = n as usize;
                // SAFETY: the kernel wrote `n <= capacity` bytes.
                unsafe { buf.set_len(n) };
                if n != buf.capacity() {
                    buf.shrink_to_fit();
                    return Ok(PathBuf::from(OsString::from_vec(buf)));
                }
                buf.reserve(1);
            }
        }

        pub fn synthetic_inodes(&self) -> bool {
            if self.dir == libc::AT_FDCWD {
                let p = Path::new(self.name);
                crate::durable::synthetic_inodes_at(p.parent().unwrap_or(Path::new(".")))
            } else {
                crate::durable::synthetic_inodes_fd(self.dir)
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// `/dev` is a devfs mount on every macOS system.
        #[test]
        fn a_mounted_file_system_is_not_entered() {
            let root = open_path(Path::new("/")).unwrap();
            let e = open_child_same_mount(root.as_raw_fd(), OsStr::new("dev")).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::CrossesDevices, "{e}");
        }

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

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use imp::*;
