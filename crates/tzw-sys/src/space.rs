// SPDX-License-Identifier: GPL-3.0-or-later

//! What a file system has left.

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

#[cfg(target_os = "linux")]
mod imp {
    use super::Space;
    use std::os::fd::RawFd;
    use std::path::Path;

    /// What the file system of `fd` has left (fstatvfs); `None` if unknown.
    pub fn free_space(fd: RawFd) -> Option<Space> {
        // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: `fd` is open for the call, `s` is a local.
        if unsafe { libc::fstatvfs(fd, &mut s) } != 0 {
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

    /// What the file system of `path` has left (statvfs); `None` if unknown.
    pub fn space_at(path: &Path) -> Option<Space> {
        use std::os::unix::ffi::OsStrExt;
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
}

#[cfg(target_os = "macos")]
mod imp {
    use super::Space;
    use std::os::fd::RawFd;
    use std::path::Path;

    // macOS statvfs has 32-bit block counts (unreliable on large volumes);
    // fstatfs/statfs have u64 f_bavail, f_blocks, f_files, f_ffree and u32 f_bsize.

    pub fn free_space(fd: RawFd) -> Option<Space> {
        // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
        let mut s: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: `fd` is open for the call, `s` is a local.
        if unsafe { libc::fstatfs(fd, &mut s) } != 0 {
            return None;
        }
        let bsize = s.f_bsize as u64;
        Some(Space {
            avail: s.f_bavail.saturating_mul(bsize),
            total: s.f_blocks.saturating_mul(bsize),
            block: bsize,
            files_avail: s.f_ffree,
            files_total: s.f_files,
        })
    }

    pub fn space_at(path: &Path) -> Option<Space> {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
        let mut s: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: `c` is a live NUL-terminated string, `s` a local.
        if unsafe { libc::statfs(c.as_ptr(), &mut s) } != 0 {
            return None;
        }
        let bsize = s.f_bsize as u64;
        Some(Space {
            avail: s.f_bavail.saturating_mul(bsize),
            total: s.f_blocks.saturating_mul(bsize),
            block: bsize,
            files_avail: s.f_ffree,
            files_total: s.f_files,
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use imp::*;
