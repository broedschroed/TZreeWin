// SPDX-License-Identifier: GPL-3.0-or-later

//! The status of a file in types that do not depend on the operating system.
//!
//! `libc::stat` has other field types on other systems (`st_dev` is 32 bits on
//! macOS, `st_mode` 16 bits, `S_IFMT` too). Every caller outside this crate
//! works on [`Stat`]; only the `from_raw` conversion below knows the C struct.
//! Device and inode are converted with `as u64`, the cast the standard
//! library's `MetadataExt::dev()` and `ino()` use, so identities from both
//! sources can be compared.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Mask of the file type bits in a mode.
pub const S_IFMT: u32 = 0o170_000;
/// Mode bits of a socket.
pub const S_IFSOCK: u32 = 0o140_000;
/// Mode bits of a symbolic link.
pub const S_IFLNK: u32 = 0o120_000;
/// Mode bits of a regular file.
pub const S_IFREG: u32 = 0o100_000;
/// Mode bits of a block device.
pub const S_IFBLK: u32 = 0o060_000;
/// Mode bits of a directory.
pub const S_IFDIR: u32 = 0o040_000;
/// Mode bits of a character device.
pub const S_IFCHR: u32 = 0o020_000;
/// Mode bits of a FIFO.
pub const S_IFIFO: u32 = 0o010_000;

/// The status of a file (the fields TZreeWin uses).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    /// Device number (`st_dev as u64`).
    pub dev: u64,
    pub ino: u64,
    /// `st_mode` with the file type bits.
    pub mode: u32,
    pub nlink: u64,
    pub size: u64,
    pub uid: u32,
    pub gid: u32,
    /// Seconds and nanoseconds since the epoch (seconds may be negative).
    pub atime: (i64, i64),
    pub mtime: (i64, i64),
    pub ctime: (i64, i64),
}

impl Stat {
    /// Device and inode number.
    pub fn ident(&self) -> (u64, u64) {
        (self.dev, self.ino)
    }

    /// The file type bits of the mode (compare with the `S_IF…` constants).
    pub fn file_type(&self) -> u32 {
        self.mode & S_IFMT
    }

    /// The permission bits including setuid, setgid and sticky (`0o7777`).
    pub fn permissions(&self) -> u32 {
        self.mode & 0o7777
    }

    pub fn is_dir(&self) -> bool {
        self.file_type() == S_IFDIR
    }

    pub fn is_file(&self) -> bool {
        self.file_type() == S_IFREG
    }

    pub fn is_symlink(&self) -> bool {
        self.file_type() == S_IFLNK
    }

    /// The modification time; a time before the epoch is shown as far back as
    /// `SystemTime` reaches, and the epoch if that is not far enough.
    pub fn modified(&self) -> SystemTime {
        let (secs, nanos) = self.mtime;
        if secs >= 0 {
            UNIX_EPOCH + Duration::new(secs as u64, nanos as u32)
        } else {
            UNIX_EPOCH
                .checked_sub(Duration::from_secs(secs.unsigned_abs()))
                .unwrap_or(UNIX_EPOCH)
        }
    }

    /// The modification time exactly as the standard library's
    /// `Metadata::modified` gives it (before the epoch the nanoseconds count
    /// too), so that times from both sources compare equal.
    pub fn modified_exact(&self) -> SystemTime {
        exact_time(self.mtime)
    }

    /// The access time, like [`Stat::modified_exact`].
    pub fn accessed_exact(&self) -> SystemTime {
        exact_time(self.atime)
    }
}

/// `(seconds, nanoseconds)` since the epoch as a `SystemTime`, the way the
/// standard library builds it from a `stat` (the nanoseconds always count
/// forward); the epoch if `SystemTime` cannot hold it.
fn exact_time((secs, nanos): (i64, i64)) -> SystemTime {
    let nanos = Duration::from_nanos(nanos.clamp(0, 999_999_999) as u64);
    let whole = if secs >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_secs(secs as u64))
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs(secs.unsigned_abs()))
    };
    whole
        .and_then(|t| t.checked_add(nanos))
        .unwrap_or(UNIX_EPOCH)
}

/// The same fields from the standard library's metadata (taken with `statx`
/// or `fstat` by it), with the casts of its `MetadataExt`.
#[cfg(unix)]
impl From<&std::fs::Metadata> for Stat {
    fn from(m: &std::fs::Metadata) -> Stat {
        use std::os::unix::fs::MetadataExt;
        Stat {
            dev: m.dev(),
            ino: m.ino(),
            mode: m.mode(),
            nlink: m.nlink(),
            size: m.size(),
            uid: m.uid(),
            gid: m.gid(),
            atime: (m.atime(), m.atime_nsec()),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Stat {
    /// Converts the C struct (the only place that knows its field types).
    /// On macOS `st_dev` is `i32`, `st_mode`/`st_nlink` are narrower; we
    /// cast them the same way `std::os::unix::fs::MetadataExt` does.
    #[allow(clippy::unnecessary_cast)]
    pub(crate) fn from_raw(st: &libc::stat) -> Stat {
        Stat {
            dev: st.st_dev as u64,
            ino: st.st_ino as u64,
            mode: st.st_mode as u32,
            nlink: st.st_nlink as u64,
            size: st.st_size as u64,
            uid: st.st_uid as u32,
            gid: st.st_gid as u32,
            atime: (st.st_atime as i64, st.st_atime_nsec as i64),
            mtime: (st.st_mtime as i64, st.st_mtime_nsec as i64),
            ctime: (st.st_ctime as i64, st.st_ctime_nsec as i64),
        }
    }

    /// The access and modification time as the two timespecs `futimens` takes.
    pub(crate) fn timespecs(&self) -> [libc::timespec; 2] {
        [
            libc::timespec {
                tv_sec: self.atime.0 as _,
                tv_nsec: self.atime.1 as _,
            },
            libc::timespec {
                tv_sec: self.mtime.0 as _,
                tv_nsec: self.mtime.1 as _,
            },
        ]
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    #![allow(clippy::unnecessary_cast)] // the casts matter on other targets

    use super::*;
    use std::os::unix::fs::MetadataExt;

    fn raw(mode: u32) -> libc::stat {
        // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        st.st_mode = mode as _;
        st
    }

    #[test]
    fn the_file_type_bits_give_the_predicates() {
        for (bits, dir, file, link) in [
            (S_IFDIR, true, false, false),
            (S_IFREG, false, true, false),
            (S_IFLNK, false, false, true),
            (S_IFIFO, false, false, false),
            (S_IFSOCK, false, false, false),
            (S_IFBLK, false, false, false),
            (S_IFCHR, false, false, false),
        ] {
            let s = Stat::from_raw(&raw(bits | 0o644));
            assert_eq!(s.file_type(), bits);
            assert_eq!((s.is_dir(), s.is_file(), s.is_symlink()), (dir, file, link));
        }
    }

    #[test]
    fn mode_bits_are_kept_and_the_permission_bits_split_off() {
        let s = Stat::from_raw(&raw(S_IFREG | 0o4755));
        assert_eq!(s.mode, S_IFREG | 0o4755);
        assert_eq!(s.permissions(), 0o4755);
        assert_eq!(s.file_type(), S_IFREG);
    }

    #[test]
    fn the_constants_are_those_of_libc() {
        assert_eq!(S_IFMT, libc::S_IFMT as u32);
        assert_eq!(S_IFSOCK, libc::S_IFSOCK as u32);
        assert_eq!(S_IFLNK, libc::S_IFLNK as u32);
        assert_eq!(S_IFREG, libc::S_IFREG as u32);
        assert_eq!(S_IFBLK, libc::S_IFBLK as u32);
        assert_eq!(S_IFDIR, libc::S_IFDIR as u32);
        assert_eq!(S_IFCHR, libc::S_IFCHR as u32);
        assert_eq!(S_IFIFO, libc::S_IFIFO as u32);
    }

    #[test]
    fn times_keep_seconds_and_nanoseconds() {
        let mut st = raw(S_IFREG);
        st.st_atime = 1_700_000_000;
        st.st_atime_nsec = 123_456_789;
        st.st_mtime = -5;
        st.st_mtime_nsec = 999_999_999;
        st.st_ctime = 7;
        st.st_ctime_nsec = 1;
        let s = Stat::from_raw(&st);
        assert_eq!(s.atime, (1_700_000_000, 123_456_789));
        assert_eq!(s.mtime, (-5, 999_999_999));
        assert_eq!(s.ctime, (7, 1));
        let [a, m] = s.timespecs();
        assert_eq!((a.tv_sec as i64, a.tv_nsec as i64), s.atime);
        assert_eq!((m.tv_sec as i64, m.tv_nsec as i64), s.mtime);
    }

    #[test]
    fn modified_counts_nanoseconds_and_handles_times_before_the_epoch() {
        let mut st = raw(S_IFREG);
        st.st_mtime = 10;
        st.st_mtime_nsec = 500;
        assert_eq!(
            Stat::from_raw(&st).modified(),
            UNIX_EPOCH + Duration::new(10, 500)
        );
        st.st_mtime = -10;
        assert_eq!(
            Stat::from_raw(&st).modified(),
            UNIX_EPOCH - Duration::from_secs(10)
        );
        st.st_mtime = i64::MIN;
        let _ = Stat::from_raw(&st).modified(); // no panic
    }

    #[test]
    fn exact_times_equal_those_of_the_standard_library() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("f");
        std::fs::write(&file, b"x").unwrap();
        let f = std::fs::File::options().write(true).open(&file).unwrap();
        for (secs, nanos) in [
            (1_000_000_000i64, 123_456_789u32),
            (0, 0),
            (-1, 500_000_000),
            (-620_423_695, 999_999_999),
        ] {
            let when = if secs >= 0 {
                UNIX_EPOCH + Duration::new(secs as u64, nanos)
            } else {
                UNIX_EPOCH - Duration::from_secs(secs.unsigned_abs()) + Duration::new(0, nanos)
            };
            f.set_times(
                std::fs::FileTimes::new()
                    .set_modified(when)
                    .set_accessed(when),
            )
            .unwrap();
            let meta = std::fs::symlink_metadata(&file).unwrap();
            let s = crate::fd::lstat_at(
                std::os::fd::AsRawFd::as_raw_fd(&crate::fd::locate(t.path()).unwrap()),
                std::ffi::OsStr::new("f"),
            )
            .unwrap()
            .unwrap();
            assert_eq!(
                s.modified_exact(),
                meta.modified().unwrap(),
                "{secs} {nanos}"
            );
            assert_eq!(
                s.accessed_exact(),
                meta.accessed().unwrap(),
                "{secs} {nanos}"
            );
            assert_eq!(s.modified_exact(), when);
            assert_eq!(Stat::from(&meta), s);
        }
        let mut st = raw(S_IFREG);
        st.st_mtime = i64::MIN;
        let _ = Stat::from_raw(&st).modified_exact(); // no panic
    }

    #[test]
    fn a_real_file_agrees_with_the_standard_library() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path();
        let file = dir.join("f");
        std::fs::write(&file, b"hello").unwrap();
        std::fs::hard_link(&file, dir.join("g")).unwrap();
        let meta = std::fs::metadata(&file).unwrap();
        let f = std::fs::File::open(&file).unwrap();
        let s = crate::fd::fstat(std::os::fd::AsRawFd::as_raw_fd(&f)).unwrap();
        assert_eq!(s.ident(), (meta.dev(), meta.ino()));
        assert_eq!(s.mode, meta.mode());
        assert_eq!(s.nlink, meta.nlink());
        assert_eq!(s.nlink, 2);
        assert_eq!(s.size, 5);
        assert_eq!((s.uid, s.gid), (meta.uid(), meta.gid()));
        assert_eq!(s.mtime, (meta.mtime(), meta.mtime_nsec()));
        assert_eq!(s.atime, (meta.atime(), meta.atime_nsec()));
        assert_eq!(s.ctime, (meta.ctime(), meta.ctime_nsec()));
        assert!(s.is_file() && !s.is_dir());
        let d = crate::fd::lstat_at(
            std::os::fd::AsRawFd::as_raw_fd(&f),
            std::ffi::OsStr::new("x"),
        );
        assert!(d.is_err()); // not a directory
    }
}
