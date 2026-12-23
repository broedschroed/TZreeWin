// SPDX-License-Identifier: GPL-3.0-or-later

//! Renames that never replace the target.

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::CString;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    /// Renames `from` to `to` atomically and never replaces `to`
    /// (`renameat2` with `RENAME_NOREPLACE`). The inode, owner and extended
    /// attributes stay as they are.
    ///
    /// Errors: `AlreadyExists` if `to` exists, `CrossesDevices` for another
    /// filesystem, `InvalidInput` for a path with a NUL byte. `EINVAL` or
    /// `ENOSYS` (see [`noreplace_unsupported`]) mean the filesystem or kernel
    /// cannot do it.
    pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
        let cstr = |p: &Path| {
            CString::new(p.as_os_str().as_bytes()).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte")
            })
        };
        let (from, to) = (cstr(from)?, cstr(to)?);
        // SAFETY: both pointers come from live CStrings that outlive the call.
        let r = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if r == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// True if `rename_noreplace` failed because the filesystem or the kernel
    /// does not support `RENAME_NOREPLACE`.
    pub fn noreplace_unsupported(e: &io::Error) -> bool {
        matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::fs;

        #[test]
        fn noreplace_refuses_an_existing_target() {
            let t = tempfile::tempdir().unwrap();
            fs::write(t.path().join("a"), "A").unwrap();
            fs::write(t.path().join("b"), "B").unwrap();
            let e = rename_noreplace(&t.path().join("a"), &t.path().join("b")).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
            assert_eq!(fs::read_to_string(t.path().join("a")).unwrap(), "A");
            assert_eq!(fs::read_to_string(t.path().join("b")).unwrap(), "B");
        }

        #[test]
        fn noreplace_renames_to_a_free_name_and_keeps_the_inode() {
            use std::os::unix::fs::MetadataExt;
            let t = tempfile::tempdir().unwrap();
            fs::write(t.path().join("a"), "A").unwrap();
            let ino = fs::metadata(t.path().join("a")).unwrap().ino();
            rename_noreplace(&t.path().join("a"), &t.path().join("c")).unwrap();
            assert!(!t.path().join("a").exists());
            assert_eq!(fs::metadata(t.path().join("c")).unwrap().ino(), ino);
        }

        #[test]
        fn noreplace_reports_missing_source_and_nul() {
            let t = tempfile::tempdir().unwrap();
            let e = rename_noreplace(&t.path().join("x"), &t.path().join("y")).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::NotFound);
            let e = rename_noreplace(Path::new("a\0b"), &t.path().join("y")).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::CString;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
        let cstr = |p: &Path| {
            CString::new(p.as_os_str().as_bytes()).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte")
            })
        };
        let (from, to) = (cstr(from)?, cstr(to)?);
        // SAFETY: both pointers come from live CStrings that outlive the call.
        let r = unsafe {
            libc::renameatx_np(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_EXCL,
            )
        };
        if r == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub fn noreplace_unsupported(e: &io::Error) -> bool {
        matches!(
            e.raw_os_error(),
            Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP | libc::EOPNOTSUPP)
        )
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use imp::*;
