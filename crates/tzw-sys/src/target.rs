// SPDX-License-Identifier: GPL-3.0-or-later

//! The target of a permission or date change (G1, G2): a file, link or
//! directory reached level by level from a root without following any link
//! below it, and changed through the handle that was checked, so that
//! renaming or replacing a name in between cannot redirect the change.

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{CString, OsStr};
    use std::io;
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use crate::fd;
    use crate::stat::Stat;

    /// A handle naming the target without opening it for reading or writing
    /// (Linux: an `O_PATH | O_NOFOLLOW` descriptor). A symbolic link is not
    /// followed: the handle names the link itself.
    ///
    /// Linux reaches the file of such a descriptor for `chmod`, `utimensat`,
    /// `stat` and `statfs` through its magic link `/proc/self/fd/<n>`
    /// (`fchmod` and `futimens` refuse an `O_PATH` descriptor, and opening
    /// for reading would fail for a file without read permission). That
    /// link leads to the file the descriptor was opened on, whatever
    /// happened to its name since.
    #[derive(Debug)]
    pub struct Target(OwnedFd);

    /// Opens the target: `root` is followed (the user chose it); then each
    /// of `dirs` is looked up in the one before without following a link,
    /// and the last step names `name` in the last directory, or, without a
    /// `name`, the last of `dirs` itself (the root itself if `dirs` is
    /// empty) without following it.
    pub fn open_target(root: &Path, dirs: &[&OsStr], name: Option<&OsStr>) -> io::Result<Target> {
        let (walk, last) = match (name, dirs.split_last()) {
            (Some(n), _) => (dirs, n),
            (None, Some((d, rest))) => (rest, *d),
            (None, None) => return fd::open_entry(None, root.as_os_str()).map(Target),
        };
        let mut dir = fd::locate(root)?;
        for d in walk {
            dir = fd::locate_child(dir.as_raw_fd(), d)?;
        }
        fd::open_entry(Some(dir.as_raw_fd()), last).map(Target)
    }

    impl Target {
        /// The magic link of the handle.
        fn proc_path(&self) -> PathBuf {
            PathBuf::from(format!("/proc/self/fd/{}", self.0.as_raw_fd()))
        }

        /// The status of the target itself (of a link, the link).
        pub fn stat(&self) -> io::Result<Stat> {
            fd::fstat(self.0.as_raw_fd())
        }

        /// Device and inode of the target.
        pub fn ident(&self) -> io::Result<fd::Ident> {
            fd::ident(&self.0)
        }

        /// The status of the file the handle names, read through the handle
        /// (not through any name).
        pub fn stat_through(&self) -> io::Result<Stat> {
            std::fs::metadata(self.proc_path()).map(|m| Stat::from(&m))
        }

        /// True if the file system of the target makes inode numbers up (see
        /// [`crate::durable::synthetic_inodes_at`]); false if that cannot be
        /// found out.
        pub fn synthetic_inodes(&self) -> bool {
            crate::durable::synthetic_inodes_at(&self.proc_path())
        }

        /// Gives the target the permission bits `mode` (never a link: the
        /// caller checks the type first).
        pub fn set_mode(&self, mode: u32) -> io::Result<()> {
            std::fs::set_permissions(self.proc_path(), std::fs::Permissions::from_mode(mode))
        }

        /// Sets the last access and last write time, each as seconds and
        /// nanoseconds since the epoch; `None` leaves that time as it is.
        /// A time the system cannot hold is the error "date out of range".
        pub fn set_times(
            &self,
            accessed: Option<(i64, u32)>,
            written: Option<(i64, u32)>,
        ) -> io::Result<()> {
            let times = [timespec(accessed)?, timespec(written)?];
            let proc = CString::new(self.proc_path().into_os_string().into_encoded_bytes())
                .expect("no NUL in a number");
            // SAFETY: `proc` is a live NUL-terminated string, `times` two timespecs.
            if unsafe { libc::utimensat(libc::AT_FDCWD, proc.as_ptr(), times.as_ptr(), 0) } < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    fn timespec(t: Option<(i64, u32)>) -> io::Result<libc::timespec> {
        // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
        let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
        match t {
            None => ts.tv_nsec = libc::UTIME_OMIT,
            Some((secs, nanos)) => {
                ts.tv_sec = libc::time_t::try_from(secs)
                    .map_err(|_| io::Error::other("date out of range"))?;
                ts.tv_nsec = nanos as _;
            }
        }
        Ok(ts)
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CString, OsStr};
    use std::io;
    use std::os::fd::AsRawFd;
    use std::path::Path;

    use crate::fd;
    use crate::stat::Stat;

    /// A handle naming the target on macOS: the opened parent directory
    /// (`Dir`), the entry name, and the status at open time (for identity
    /// checks). No `O_PATH` on macOS: `fchmodat`/`utimensat` on the parent
    /// fd + name are used instead, leaving a short race on the final name
    /// (macOS Limit, documented in the safety survey).
    #[derive(Debug)]
    pub struct Target {
        parent: fd::Dir,
        name: std::ffi::OsString,
        stat_at_open: Stat,
    }

    pub fn open_target(root: &Path, dirs: &[&OsStr], name: Option<&OsStr>) -> io::Result<Target> {
        let (walk, entry_name): (&[&OsStr], &OsStr) = match (name, dirs.split_last()) {
            (Some(n), _) => (dirs, n),
            (None, Some((d, rest))) => (rest, *d),
            (None, None) => {
                // The root itself is the target: open its parent.
                let parent_path = root.parent().unwrap_or(Path::new("."));
                let entry = root
                    .file_name()
                    .unwrap_or_else(|| OsStr::new("."));
                let parent = fd::Dir::open_path(parent_path)?;
                let st = parent.at(entry).symlink_metadata()?;
                return Ok(Target {
                    name: entry.to_owned(),
                    stat_at_open: st,
                    parent,
                });
            }
        };
        let mut dir = fd::Dir::locate_path(root)?;
        for d in walk {
            dir = dir.locate_child(d)?;
        }
        let st = dir.at(entry_name).symlink_metadata()?;
        Ok(Target {
            name: entry_name.to_owned(),
            stat_at_open: st,
            parent: dir,
        })
    }

    impl Target {
        pub fn stat(&self) -> io::Result<Stat> {
            self.parent.at(self.name.as_os_str()).symlink_metadata()
        }

        pub fn ident(&self) -> io::Result<fd::Ident> {
            Ok(self.stat_at_open.ident())
        }

        pub fn stat_through(&self) -> io::Result<Stat> {
            self.stat()
        }

        pub fn synthetic_inodes(&self) -> bool {
            crate::durable::synthetic_inodes_fd(self.parent.as_raw_fd())
        }

        pub fn set_mode(&self, mode: u32) -> io::Result<()> {
            let c = cstr(&self.name)?;
            // SAFETY: `c` is a live NUL-terminated string, the parent is open.
            if unsafe {
                libc::fchmodat(
                    self.parent.as_raw_fd(),
                    c.as_ptr(),
                    mode as libc::mode_t,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } < 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        pub fn set_times(
            &self,
            accessed: Option<(i64, u32)>,
            written: Option<(i64, u32)>,
        ) -> io::Result<()> {
            let times = [timespec(accessed)?, timespec(written)?];
            let c = cstr(&self.name)?;
            // SAFETY: `c` is a live NUL-terminated string, the parent is open,
            // `times` holds two timespecs.
            if unsafe {
                libc::utimensat(
                    self.parent.as_raw_fd(),
                    c.as_ptr(),
                    times.as_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } < 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    fn cstr(name: &OsStr) -> io::Result<CString> {
        use std::os::unix::ffi::OsStrExt;
        CString::new(name.as_bytes())
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    }

    fn timespec(t: Option<(i64, u32)>) -> io::Result<libc::timespec> {
        // SAFETY: a plain C struct; all-zero bytes are a valid value.
        let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
        match t {
            None => ts.tv_nsec = libc::UTIME_OMIT,
            Some((secs, nanos)) => {
                ts.tv_sec = libc::time_t::try_from(secs)
                    .map_err(|_| io::Error::other("date out of range"))?;
                ts.tv_nsec = nanos as _;
            }
        }
        Ok(ts)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use imp::*;
