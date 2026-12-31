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

#[cfg(target_os = "macos")]
mod imp {
    use std::io;
    use std::path::Path;

    /// The mount table via `getfsstat`, formatted as mountinfo-compatible
    /// lines so `mounts::parse_mountinfo_ids` can parse it unchanged.
    ///
    /// Each line: `<index> 0 <fsid0>:<fsid1> / <mountpoint> rw - <fstype> <device> rw`
    /// Identity: `"<index> <fsid0>:<fsid1> / <fstype>"` (index changes on remount).
    pub fn read_mountinfo() -> io::Result<Vec<u8>> {
        // SAFETY: null buffer is valid; returns the count.
        let n = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        let n = n as usize;
        if n == 0 {
            return Ok(Vec::new());
        }
        let mut buf: Vec<libc::statfs> = Vec::with_capacity(n);
        let size = (n * std::mem::size_of::<libc::statfs>()) as libc::c_int;
        // SAFETY: buf has capacity n, size matches; getfsstat fills at most n entries.
        let got = unsafe { libc::getfsstat(buf.as_mut_ptr(), size, libc::MNT_NOWAIT) };
        if got < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: getfsstat wrote `got` entries.
        unsafe { buf.set_len(got as usize) };

        let mut out = Vec::new();
        for (i, st) in buf.iter().enumerate() {
            let mp = c_chars_to_bytes(&st.f_mntonname);
            let dev = c_chars_to_bytes(&st.f_mntfromname);
            let fst = c_chars_to_bytes(&st.f_fstypename);
            // Use flags (read-only bit) + mntfromname + fstypename as identity:
            // differs when another volume is mounted at the same path.
            let rdonly = if st.f_flags & (libc::MNT_RDONLY as u32) != 0 {
                "ro"
            } else {
                "rw"
            };
            // Encode spaces as \040 so the mountinfo parser can split on spaces.
            let mp_e = escape_040(mp);
            let dev_e = escape_040(dev);
            let fst_e = escape_040(fst);
            let line = format!(
                "{} 0 {}_{} / {} rw - {} {} {}\n",
                i + 1,
                dev_e,
                fst_e,
                mp_e,
                fst_e,
                dev_e,
                rdonly,
            );
            out.extend_from_slice(line.as_bytes());
        }
        Ok(out)
    }

    fn escape_040(s: &[u8]) -> String {
        String::from_utf8_lossy(s).replace(' ', "\\040")
    }

    fn c_chars_to_bytes(s: &[libc::c_char]) -> &[u8] {
        let bytes: &[u8] = unsafe { std::slice::from_raw_parts(s.as_ptr().cast(), s.len()) };
        let nul = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        &bytes[..nul]
    }

    /// macOS has no `statx` and no never-reused mount id; always returns `None`.
    pub fn unique_mount_id_of(_path: &Path) -> Option<u64> {
        None
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use imp::*;
