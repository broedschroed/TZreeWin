// SPDX-License-Identifier: GPL-3.0-or-later

//! The mount table of the system.

#[cfg(target_os = "linux")]
mod imp {
    use std::io;
    use std::path::Path;

    /// The text of the mount table of this process (`/proc/self/mountinfo`).
    pub fn read_mountinfo() -> io::Result<Vec<u8>> {
        std::fs::read("/proc/self/mountinfo")
    }

    /// The mount id the system never gives twice (`statx`, Linux 6.8 on) of
    /// the mount at `path`; never mounting anything on the way.
    pub fn unique_mount_id_of(path: &Path) -> Option<u64> {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: zeroed is a valid statx buffer.
        let mut buf: libc::statx = unsafe { std::mem::zeroed() };
        // SAFETY: a live string and buffer.
        let r = unsafe {
            libc::statx(
                libc::AT_FDCWD,
                c.as_ptr(),
                libc::AT_STATX_DONT_SYNC | libc::AT_NO_AUTOMOUNT | libc::AT_SYMLINK_NOFOLLOW,
                libc::STATX_MNT_ID_UNIQUE,
                &mut buf,
            )
        };
        (r == 0 && buf.stx_mask & libc::STATX_MNT_ID_UNIQUE != 0).then_some(buf.stx_mnt_id)
    }
}

#[cfg(target_os = "linux")]
pub use imp::*;
