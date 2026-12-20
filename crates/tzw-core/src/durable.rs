// SPDX-License-Identifier: GPL-3.0-or-later

//! Making a copy durable before its source is removed: Move by copy (to
//! another file system, or where renames and hard links are refused) and
//! the copy fallback of Rename.
//!
//! - Before the source goes, the copy is flushed: one `syncfs` per
//!   destination file system for a batch of files (`ops::run_with`), or
//!   per file `fsync` of the copy and of its directory where a batch does
//!   not fit (FUSE, or the same file system as the source).
//! - `syncfs` does not reach a FUSE daemon (ntfs-3g, sshfs, exfat-fuse):
//!   only `fsync` on the file is passed on. There a directory that refuses
//!   `fsync` is accepted; elsewhere the file system is synced instead.
//! - The source is removed only while it is still the file that was
//!   copied ([`Stamp`]). The same stamp, taken from the tree, tells whether
//!   a name still holds the file that was listed ([`Stamp::listed`]).
//! - A failed flush keeps the source. A copy that replaced nothing is
//!   removed again; one that replaced a file stays and is reported as
//!   possibly incomplete.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::time::SystemTime;

use crate::ops::OpEnv;
use crate::tree::FileEntry;

/// What a flush needs to know about a destination file system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FsInfo {
    /// Device number: one batch flush per device.
    pub dev: u64,
    /// A FUSE file system, which `syncfs` does not reach.
    pub fuse: bool,
}

/// `f_type` of FUSE file systems (`FUSE_SUPER_MAGIC`).
const FUSE_SUPER_MAGIC: i64 = 0x6573_5546;

/// Device and FUSE-ness of the file system of the open directory `dir`.
pub(crate) fn real_fs_info(dir: &File) -> io::Result<FsInfo> {
    let dev = dir.metadata()?.dev();
    // SAFETY: an all-zero statfs is a valid value of the plain C struct.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: the descriptor is open for the call, `st` is a local.
    if unsafe { libc::fstatfs(dir.as_raw_fd(), &mut st) } < 0 {
        return Err(io::Error::last_os_error());
    }
    #[allow(clippy::unnecessary_cast)] // f_type differs between targets.
    let fuse = st.f_type as i64 == FUSE_SUPER_MAGIC;
    Ok(FsInfo { dev, fuse })
}

/// `syncfs` on the file system of the open directory `dir`. It reports
/// write-back errors since `dir` was opened (Linux 5.8 and later).
pub(crate) fn real_syncfs(dir: &File) -> io::Result<()> {
    crate::dirops::sys::syncfs(dir.as_raw_fd())
}

/// `fsync` of a file or directory.
pub(crate) fn real_fsync(f: &File) -> io::Result<()> {
    f.sync_all()
}

/// Opens a directory for `fsync`/`syncfs`.
pub(crate) fn open_dir(dir: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(dir)
}

/// Device and inode number of a file.
pub(crate) type FileId = (u64, u64);

/// What a file was: when it was copied (device, inode, mode, size,
/// modification time and, for a file with one link, the status time, which
/// removing another hard link changes), or when it was listed (device,
/// inode, file type, size and modification time: the tree keeps no more,
/// and renaming a file or changing its permissions does not change what it
/// holds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    id: FileId,
    mode: u32,
    /// The bits of `mode` compared.
    mode_mask: u32,
    size: u64,
    mtime: SystemTime,
    ctime: Option<(i64, i64)>,
}

impl Stamp {
    /// The file as it is now (`m`), for a copy.
    pub(crate) fn of(m: &Metadata) -> Stamp {
        Stamp {
            id: (m.dev(), m.ino()),
            mode: m.mode(),
            mode_mask: u32::MAX,
            size: m.len(),
            mtime: m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            ctime: (m.nlink() == 1).then(|| (m.ctime(), m.ctime_nsec())),
        }
    }

    /// The file as the tree lists it.
    pub(crate) fn listed(e: &FileEntry) -> Stamp {
        Stamp {
            id: e.id,
            mode: e.mode,
            mode_mask: libc::S_IFMT,
            size: e.size,
            mtime: e.mtime,
            ctime: None,
        }
    }

    /// The file as it is now (`m`), compared like [`Stamp::listed`]:
    /// device, inode, file type, size and modification time (the viewer's
    /// "changed since it was read").
    pub(crate) fn content(m: &Metadata) -> Stamp {
        Stamp {
            mode_mask: libc::S_IFMT,
            ctime: None,
            ..Stamp::of(m)
        }
    }

    pub(crate) fn size(&self) -> u64 {
        self.size
    }

    /// True if `now` is still the file of the stamp.
    ///
    /// Modification times are compared at whole seconds when either side
    /// has none (GVfs reports whole seconds, a first stat may not). Another
    /// inode number on the same device counts as the same file only where
    /// `synthetic()` says the file system makes inode numbers up (vfat,
    /// exFAT, CIFS without server inodes, FUSE): there they change when the
    /// file drops out of the cache.
    pub(crate) fn holds(&self, now: &Metadata, synthetic: &dyn Fn() -> bool) -> bool {
        let n = Stamp::of(now);
        let same_id = self.id == n.id || (self.id.0 == n.id.0 && synthetic());
        same_id
            && self.size == n.size
            && same_time(self.mtime, n.mtime)
            && (self.mode ^ n.mode) & self.mode_mask == 0
            && self
                .ctime
                .is_none_or(|c| c == (now.ctime(), now.ctime_nsec()))
    }

    /// `Ok` if `now` is still the file the tree lists, else the error that
    /// says so (for a stamp of [`Stamp::listed`]).
    pub(crate) fn check_listed(
        &self,
        now: &Metadata,
        synthetic: &dyn Fn() -> bool,
    ) -> io::Result<()> {
        if self.holds(now, synthetic) {
            Ok(())
        } else {
            Err(changed_since_listed())
        }
    }
}

/// Seconds and nanoseconds of a time since the epoch (negative seconds
/// before it, nanoseconds always counting forward).
fn parts(t: SystemTime) -> (i64, u32) {
    match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            match d.subsec_nanos() {
                0 => (-(d.as_secs() as i64), 0),
                n => (-(d.as_secs() as i64) - 1, 1_000_000_000 - n),
            }
        }
    }
}

/// Equal times; at whole seconds when either has no nanoseconds.
fn same_time(a: SystemTime, b: SystemTime) -> bool {
    let (a, b) = (parts(a), parts(b));
    if a.1 == 0 || b.1 == 0 {
        a.0 == b.0
    } else {
        a == b
    }
}

/// `f_type` values of file systems whose inode numbers are made up and may
/// change while the file stays: vfat, exFAT, CIFS/SMB (without server
/// inode numbers), SMB2 and FUSE (without `use_ino`, as sshfs).
const SYNTHETIC_INODES: [i64; 6] = [
    0x4d44,      // MSDOS_SUPER_MAGIC
    0x2011_bab0, // EXFAT_SUPER_MAGIC
    0xff53_4d42, // CIFS_SUPER_MAGIC
    0xfe53_4d42, // SMB2_SUPER_MAGIC
    0x517b,      // SMB_SUPER_MAGIC
    FUSE_SUPER_MAGIC,
];

/// True if the file system of the directory `dir` has synthetic inode
/// numbers (see [`SYNTHETIC_INODES`]); false if that cannot be found out.
pub(crate) fn real_synthetic_inodes(dir: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    // SAFETY: an all-zero statfs is a valid value of the plain C struct.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a live NUL-terminated string, `st` a local.
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } < 0 {
        return false;
    }
    #[allow(clippy::unnecessary_cast)] // f_type differs between targets.
    let t = st.f_type as i64 & 0xffff_ffff;
    SYNTHETIC_INODES.contains(&t)
}

/// The reason a file is refused because it is not what the tree lists:
/// replaced, rewritten, or reached through a directory that is not the
/// listed one any more.
pub(crate) fn changed_since_listed() -> io::Error {
    io::Error::other(CHANGED_SINCE_LISTED)
}

/// The text of [`changed_since_listed`].
pub const CHANGED_SINCE_LISTED: &str =
    "changed since it was logged, left alone (F3 reads it again)";

/// A complete copy (see `ops::copy_one`).
pub(crate) struct Copy {
    /// The source as it was opened for copying.
    pub stamp: Stamp,
    /// The copy itself.
    pub id: FileId,
    /// The copy, still open (`None` for a symlink).
    pub file: Option<File>,
}

/// Removes `src` only while it is still the file that was copied.
///
/// `synthetic` tells for the directory of `src` whether its inode numbers
/// are made up (see [`Stamp::holds`]).
pub(crate) fn remove_if_unchanged(
    src: &Path,
    stamp: &Stamp,
    synthetic: fn(&Path) -> bool,
) -> io::Result<()> {
    let now = fs::symlink_metadata(src)?;
    let dir = src.parent().unwrap_or(Path::new("."));
    if !stamp.holds(&now, &|| synthetic(dir)) {
        return Err(io::Error::other("source changed after it was copied; kept"));
    }
    fs::remove_file(src)
}

/// Removes `path` only while it is the file `id` (a copy, or a source
/// that has another name now).
pub(crate) fn remove_if_is(path: &Path, id: FileId) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if (m.dev(), m.ino()) != id {
        return Err(io::Error::other("replaced meanwhile, left alone"));
    }
    fs::remove_file(path)
}

/// Errors of `fsync` on a directory that mean "not supported here".
fn dir_fsync_unsupported(e: &io::Error) -> bool {
    e.raw_os_error()
        .is_some_and(|n| n == libc::EINVAL || n == libc::EOPNOTSUPP || n == libc::ENOSYS)
}

/// Flushes one copy: `fsync` of the copied file (none for a symlink),
/// then of its directory `dir`. A directory that refuses `fsync` is
/// accepted on FUSE (nothing more reaches the daemon); elsewhere the file
/// system is synced instead.
pub(crate) fn flush_one(
    env: &OpEnv,
    copy: Option<&File>,
    dir: &File,
    fuse: bool,
) -> io::Result<()> {
    if let Some(f) = copy {
        (env.fsync)(f)?;
    }
    match (env.fsync)(dir) {
        Err(e) if dir_fsync_unsupported(&e) => {
            if fuse {
                Ok(())
            } else {
                (env.syncfs)(dir)
            }
        }
        other => other,
    }
}

/// The error for a source kept because the flush of its copy at `path`
/// failed, after cleaning up: a copy that replaced nothing is removed
/// (while it is still the copy `id`). Returns the error and whether the
/// copy is still there.
pub(crate) fn unflushed(
    e: &io::Error,
    path: &Path,
    id: FileId,
    replace: bool,
) -> (io::Error, bool) {
    let removed = !replace && remove_if_is(path, id).is_ok();
    let what = if removed {
        "was removed"
    } else {
        "may be incomplete"
    };
    let msg = format!("source kept: the copy could not be written to the disk and {what} ({e})");
    (io::Error::new(e.kind(), msg), !removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(secs: u64, nanos: u32) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::new(secs, nanos)
    }

    fn set_mtime(p: &Path, t: SystemTime) {
        File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    #[test]
    fn whole_second_times_match_any_nanoseconds_of_that_second() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        fs::write(&a, "a").unwrap();
        set_mtime(&a, at(1_000_000_000, 123_456_789));
        let m = fs::symlink_metadata(&a).unwrap();
        let mut s = Stamp::of(&m);
        s.ctime = None;
        s.mtime = at(1_000_000_000, 0);
        assert!(s.holds(&m, &|| false));
        s.mtime = at(1_000_000_001, 0);
        assert!(!s.holds(&m, &|| false));
        // Both precise: the nanoseconds count.
        s.mtime = at(1_000_000_000, 123_456_788);
        assert!(!s.holds(&m, &|| false));
    }

    #[test]
    fn another_inode_counts_only_where_inodes_are_synthetic() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        fs::write(&a, "same").unwrap();
        set_mtime(&a, at(1_000_000_000, 0));
        let mut s = Stamp::of(&fs::symlink_metadata(&a).unwrap());
        s.ctime = None;
        // Another file of the same size and time (a new inode).
        let b = t.path().join("b");
        fs::write(&b, "SAME").unwrap();
        set_mtime(&b, at(1_000_000_000, 0));
        fs::rename(&b, &a).unwrap();
        let m = fs::symlink_metadata(&a).unwrap();
        assert!(!s.holds(&m, &|| false));
        assert!(s.holds(&m, &|| true));
        fs::write(&a, "longer").unwrap();
        set_mtime(&a, at(1_000_000_000, 0));
        let m = fs::symlink_metadata(&a).unwrap();
        assert!(!s.holds(&m, &|| true));
    }
}
