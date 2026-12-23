// SPDX-License-Identifier: GPL-3.0-or-later

//! Opening an existing file for writing in place (the hex editor, J6):
//! never created, never truncated, and only after the file the path names
//! now has passed the caller's proof, without opening any FIFO or device
//! on the way.

#[cfg(target_os = "linux")]
mod imp {
    use std::fs::{File, Metadata, OpenOptions};
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    /// Opens the existing file `path` (links followed) for writing.
    ///
    /// 1. The path is opened with `O_PATH`, which opens no object (no FIFO,
    ///    device or terminal sees an open), and `proof` checks the status of
    ///    that handle: from here on it is the file the caller means.
    /// 2. The write handle is opened through `/proc/self/fd/<O_PATH fd>`,
    ///    which reaches exactly that inode whatever the path names now.
    ///    Without `/proc` the path itself is opened; in the short window
    ///    between 1 and that open a swapped-in device or FIFO could then
    ///    see an open, though never a write (the caller checks the write
    ///    handle before writing).
    ///
    /// The write open has no `O_CREAT` and no `O_TRUNC`; `O_NONBLOCK` and
    /// `O_NOCTTY` keep a FIFO or terminal from blocking or becoming the
    /// controlling terminal. Where the path names nothing (any more), the
    /// error is `missing()`.
    pub fn open_existing_for_write(
        path: &Path,
        proof: &dyn Fn(&Metadata) -> io::Result<()>,
        missing: &dyn Fn() -> io::Error,
    ) -> io::Result<WriteHandle> {
        let gone = |e: io::Error| match e.kind() {
            io::ErrorKind::NotFound => missing(),
            _ => e,
        };
        let checked = open_path_only(path).map_err(gone)?;
        proof(&checked.metadata()?)?;
        let file = match open_for_writing(&fd_path(&checked)) {
            Ok(f) => f,
            Err(e)
                if e.kind() == io::ErrorKind::NotFound && !Path::new("/proc/self/fd").is_dir() =>
            {
                open_for_writing(path).map_err(gone)?
            }
            Err(e) => return Err(e),
        };
        Ok(WriteHandle { file, checked })
    }

    /// The write handle of [`open_existing_for_write`], with the handle the
    /// proof checked, which stays open until [`WriteHandle::into_file`]
    /// (the caller's own checks of the write handle come first).
    #[derive(Debug)]
    pub struct WriteHandle {
        file: File,
        checked: File,
    }

    impl WriteHandle {
        /// The file opened for writing.
        pub fn file(&self) -> &File {
            &self.file
        }

        /// The file opened for writing; the checked handle is closed.
        pub fn into_file(self) -> File {
            drop(self.checked);
            self.file
        }
    }

    /// Opens an existing file for writing: no `O_CREAT`, no `O_TRUNC`;
    /// `O_NONBLOCK` and `O_NOCTTY`.
    fn open_for_writing(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)
    }

    /// An `O_PATH` handle of `path` (links followed): it names the inode
    /// without opening the object.
    fn open_path_only(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH)
            .open(path)
    }

    /// `/proc/self/fd/<fd>` of an open handle.
    fn fd_path(f: &File) -> PathBuf {
        format!("/proc/self/fd/{}", f.as_raw_fd()).into()
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::fs::{File, Metadata, OpenOptions};
    use std::io;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::Path;

    /// Opens the existing file `path` for writing (macOS, no `O_PATH`).
    ///
    /// 1. `stat(path)` + `proof` checks the metadata before opening.
    /// 2. The write handle is opened with `O_NONBLOCK|O_NOCTTY` (a swapped-in
    ///    FIFO or device never sees a write; a device opened for a brief moment
    ///    is a macOS Limit, documented in the safety survey J6).
    /// 3. `fstat` on the write handle confirms the same inode and device.
    pub fn open_existing_for_write(
        path: &Path,
        proof: &dyn Fn(&Metadata) -> io::Result<()>,
        missing: &dyn Fn() -> io::Error,
    ) -> io::Result<WriteHandle> {
        let gone = |e: io::Error| match e.kind() {
            io::ErrorKind::NotFound => missing(),
            _ => e,
        };
        // Follow symlinks: proof compares against the target's inode (the
        // file that was opened for reading); symlink_metadata would return
        // the link's inode and cause a false "file changed" mismatch.
        let meta_before = std::fs::metadata(path).map_err(gone)?;
        proof(&meta_before)?;
        let file = open_for_writing(path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => missing(),
            _ => e,
        })?;
        // Confirm same inode / device after opening (identity check).
        let meta_after = file.metadata()?;
        {
            use std::os::unix::fs::MetadataExt;
            if meta_before.ino() != meta_after.ino() || meta_before.dev() != meta_after.dev() {
                return Err(io::Error::new(
                    io::ErrorKind::Other,
                    "file replaced between stat and open",
                ));
            }
        }
        Ok(WriteHandle { file })
    }

    #[derive(Debug)]
    pub struct WriteHandle {
        file: File,
    }

    impl WriteHandle {
        pub fn file(&self) -> &File {
            &self.file
        }

        pub fn into_file(self) -> File {
            self.file
        }
    }

    fn open_for_writing(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use imp::*;
