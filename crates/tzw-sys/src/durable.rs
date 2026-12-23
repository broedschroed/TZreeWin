// SPDX-License-Identifier: GPL-3.0-or-later

//! What the durability of a copy needs to know about a file system, and the
//! flush calls.

#[cfg(target_os = "linux")]
mod imp {
    use std::io;
    use std::os::fd::RawFd;
    use std::path::Path;

    /// `f_type` of FUSE file systems (`FUSE_SUPER_MAGIC`).
    const FUSE_SUPER_MAGIC: i64 = 0x6573_5546;

    /// True if the file system of the open descriptor `fd` is a FUSE file
    /// system, which `syncfs` does not reach.
    pub fn is_fuse(fd: RawFd) -> io::Result<bool> {
        // SAFETY: an all-zero statfs is a valid value of the plain C struct.
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: the descriptor is open for the call, `st` is a local.
        if unsafe { libc::fstatfs(fd, &mut st) } < 0 {
            return Err(io::Error::last_os_error());
        }
        #[allow(clippy::unnecessary_cast)] // f_type differs between targets.
        let fuse = st.f_type as i64 == FUSE_SUPER_MAGIC;
        Ok(fuse)
    }

    /// Writes the file system of `fd` to the disk (`syncfs`).
    pub fn syncfs(fd: RawFd) -> io::Result<()> {
        // SAFETY: `fd` is open.
        if unsafe { libc::syncfs(fd) } < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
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
    pub fn synthetic_inodes_at(dir: &Path) -> bool {
        let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()) else {
            return false;
        };
        // SAFETY: an all-zero statfs is a valid value of the plain C struct.
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: `c` is a live NUL-terminated string, `st` a local.
        if unsafe { libc::statfs(c.as_ptr(), &mut st) } < 0 {
            return false;
        }
        synthetic(&st)
    }

    /// [`synthetic_inodes_at`] for the open directory `fd` (`fstatfs`).
    pub fn synthetic_inodes_fd(fd: RawFd) -> bool {
        // SAFETY: an all-zero statfs is a valid value of the plain C struct.
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: the descriptor is open for the call, `st` is a local.
        if unsafe { libc::fstatfs(fd, &mut st) } < 0 {
            return false;
        }
        synthetic(&st)
    }

    fn synthetic(st: &libc::statfs) -> bool {
        #[allow(clippy::unnecessary_cast)] // f_type differs between targets.
        let t = st.f_type as i64 & 0xffff_ffff;
        SYNTHETIC_INODES.contains(&t)
    }

    /// Errors of `fsync` on a directory that mean "not supported here".
    pub fn dir_fsync_unsupported(e: &io::Error) -> bool {
        e.raw_os_error()
            .is_some_and(|n| n == libc::EINVAL || n == libc::EOPNOTSUPP || n == libc::ENOSYS)
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::io;
    use std::os::fd::RawFd;
    use std::path::Path;

    // File system type names whose mount points are FUSE (macFUSE / FUSE-T).
    const FUSE_TYPES: &[&str] = &["macfuse", "osxfuse"];

    // File system type names with synthetic (unstable) inode numbers.
    const SYNTHETIC_TYPES: &[&str] = &["msdos", "exfat", "smbfs", "webdav", "macfuse", "osxfuse"];

    fn fstypename(st: &libc::statfs) -> Option<&str> {
        let bytes: &[u8] = unsafe {
            std::slice::from_raw_parts(
                st.f_fstypename.as_ptr().cast(),
                st.f_fstypename.len(),
            )
        };
        let nul = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        std::str::from_utf8(&bytes[..nul]).ok()
    }

    pub fn is_fuse(fd: RawFd) -> io::Result<bool> {
        // SAFETY: an all-zero statfs is a valid value.
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: the descriptor is open, `st` is a local.
        if unsafe { libc::fstatfs(fd, &mut st) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(fstypename(&st).is_some_and(|t| FUSE_TYPES.contains(&t)))
    }

    /// Flushes the directory `fd` to the drive (Q4: F_FULLFSYNC per batch).
    pub fn syncfs(fd: RawFd) -> io::Result<()> {
        // SAFETY: `fd` is open.
        if unsafe { libc::fcntl(fd, libc::F_FULLFSYNC) } < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn synthetic_inodes_at(dir: &Path) -> bool {
        let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()) else {
            return false;
        };
        // SAFETY: an all-zero statfs is a valid value.
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: `c` is a live NUL-terminated string, `st` a local.
        if unsafe { libc::statfs(c.as_ptr(), &mut st) } < 0 {
            return false;
        }
        fstypename(&st).is_some_and(|t| SYNTHETIC_TYPES.contains(&t))
    }

    pub fn synthetic_inodes_fd(fd: RawFd) -> bool {
        // SAFETY: an all-zero statfs is a valid value.
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: the descriptor is open, `st` a local.
        if unsafe { libc::fstatfs(fd, &mut st) } < 0 {
            return false;
        }
        fstypename(&st).is_some_and(|t| SYNTHETIC_TYPES.contains(&t))
    }

    pub fn dir_fsync_unsupported(e: &io::Error) -> bool {
        e.raw_os_error().is_some_and(|n| {
            matches!(
                n,
                libc::EINVAL | libc::EOPNOTSUPP | libc::ENOSYS | libc::ENOTSUP
            )
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use imp::*;
