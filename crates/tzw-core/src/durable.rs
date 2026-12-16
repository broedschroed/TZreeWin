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
//!   copied ([`Stamp`]).
//! - A failed flush keeps the source. A copy that replaced nothing is
//!   removed again; one that replaced a file stays and is reported as
//!   possibly incomplete.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use crate::ops::OpEnv;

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

/// What the source was when it was copied: device, inode, mode, size,
/// modification time and, for a file with one link, the status time
/// (removing another hard link changes it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    id: FileId,
    mode: u32,
    size: u64,
    mtime: (i64, i64),
    ctime: Option<(i64, i64)>,
}

impl Stamp {
    pub(crate) fn of(m: &Metadata) -> Stamp {
        Stamp {
            id: (m.dev(), m.ino()),
            mode: m.mode(),
            size: m.len(),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.nlink() == 1).then(|| (m.ctime(), m.ctime_nsec())),
        }
    }

    pub(crate) fn size(&self) -> u64 {
        self.size
    }

    fn holds(&self, now: &Metadata) -> bool {
        let n = Stamp::of(now);
        (self.id, self.mode, self.size, self.mtime) == (n.id, n.mode, n.size, n.mtime)
            && self
                .ctime
                .is_none_or(|c| c == (now.ctime(), now.ctime_nsec()))
    }
}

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
pub(crate) fn remove_if_unchanged(src: &Path, stamp: &Stamp) -> io::Result<()> {
    let now = fs::symlink_metadata(src)?;
    if !stamp.holds(&now) {
        return Err(io::Error::other("source changed after it was copied; kept"));
    }
    fs::remove_file(src)
}

/// Removes the copy at `path` only while it is the file `id`.
pub(crate) fn remove_copy(path: &Path, id: FileId) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if (m.dev(), m.ino()) != id {
        return Err(io::Error::other("the copy was replaced"));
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
    let removed = !replace && remove_copy(path, id).is_ok();
    let what = if removed {
        "was removed"
    } else {
        "may be incomplete"
    };
    let msg = format!("source kept: the copy could not be written to the disk and {what} ({e})");
    (io::Error::new(e.kind(), msg), !removed)
}
