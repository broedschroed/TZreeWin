// SPDX-License-Identifier: GPL-3.0-or-later

//! Reaching listed files without following a link that was not there when
//! they were listed.
//!
//! Copy, Move, Delete and Rename of files open the file's directory from
//! the top of its drive (whose own path is followed: the user chose it,
//! perhaps through a link) one name at a time, never following a symbolic
//! link ([`open_dir`]). A directory that was replaced by a link since the
//! listing is not entered; a mount point below the top is entered as
//! before. The commands then act on `/proc/self/fd/<n>/<name>`
//! ([`Anchor::join`]): every step from there on is the system call on the
//! opened directory (`unlinkat`, `renameat`, `fstatat` with the directory
//! descriptor), whatever happens to the directory's path meanwhile.
//!
//! Whether the name still holds the listed file is told by
//! [`crate::durable::Stamp::listed`].

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use crate::durable::changed_since_listed;
use crate::tree::{DirId, Tree};
use tzw_sys::{Dir, Loc};

/// An open directory ([`Dir`]); its entries are reached by descriptor and
/// name ([`Anchor::at`]).
#[derive(Debug)]
pub(crate) struct Anchor {
    dir: Dir,
    /// `/proc/self/fd/<n>`, for the callers not yet on [`Anchor::at`].
    path: PathBuf,
}

/// Where open descriptors are reached by path.
const FD_DIR: &str = "/proc/self/fd";

/// `Ok` if `fd_dir` (`/proc/self/fd`) is there; else an error that says
/// the files cannot be reached safely without it.
fn fd_dir_available(fd_dir: &Path) -> io::Result<()> {
    if fd_dir.is_dir() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{} is not available (/proc not mounted): files are only reached through it, left alone",
            fd_dir.display()
        )))
    }
}

impl Anchor {
    fn new(dir: Dir) -> io::Result<Anchor> {
        fd_dir_available(Path::new(FD_DIR))?;
        let path = Path::new(FD_DIR).join(dir.as_raw_fd().to_string());
        Ok(Anchor { dir, path })
    }

    /// The entry `name` of the directory.
    #[allow(dead_code)] // the file commands move to it step by step
    pub(crate) fn at<'a>(&'a self, name: &'a OsStr) -> Loc<'a> {
        self.dir.at(name)
    }

    /// The directory.
    #[allow(dead_code)] // the file commands move to it step by step
    pub(crate) fn dir(&self) -> &Dir {
        &self.dir
    }

    /// The directory itself.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The entry `name` of the directory (a link there is not followed by
    /// the calls that do not follow a last link anyway).
    pub(crate) fn join(&self, name: &OsStr) -> PathBuf {
        self.path.join(name)
    }

    /// Opens the directory `path` (following links: a path the user chose).
    pub(crate) fn open_path(path: &Path) -> io::Result<Anchor> {
        Anchor::new(Dir::locate_path(path)?)
    }

    /// Opens (with `create`: makes first) the subdirectory `name` without
    /// following a link. Some FUSE and network file systems refuse making
    /// a directory that exists with `EACCES` or `EPERM`: after any error of
    /// making it, an existing directory is still opened.
    pub(crate) fn child(&self, name: &OsStr, create: bool) -> io::Result<Anchor> {
        if create {
            if let Err(e) = self.dir.mkdir(name, 0o777) {
                return match self.dir.locate_child(name) {
                    Ok(child) => Anchor::new(child),
                    // Something that is no directory is there: say what.
                    Err(l) if e.kind() == io::ErrorKind::AlreadyExists => Err(l),
                    Err(_) => Err(e),
                };
            }
        }
        Anchor::new(self.dir.locate_child(name)?)
    }
}

/// Opens the tree directory `d` from the top of its drive without following
/// a link below the top. A directory on the way that is no directory any
/// more (a link now) gives [`changed_since_listed`].
pub(crate) fn open_dir(tree: &Tree, d: DirId) -> io::Result<Anchor> {
    let mut chain = Vec::new();
    let mut top = d;
    while let Some(p) = tree.parent(top) {
        chain.push(top);
        top = p;
    }
    let mut dir = Anchor::open_path(&tree.path(top))?;
    for &c in chain.iter().rev() {
        dir = dir.child(tree.dir_name(c), false).map_err(|e| {
            if e.kind() == io::ErrorKind::InvalidInput {
                changed_since_listed()
            } else {
                e
            }
        })?;
    }
    Ok(dir)
}

/// At most this many directories stay open in a [`Dirs`].
const OPEN_DIRS: usize = 64;

/// The open directories of one run, by tree directory (a few at a time).
#[derive(Debug, Default)]
pub(crate) struct Dirs {
    open: HashMap<DirId, Anchor>,
}

impl Dirs {
    /// The tree directory `d`, opened by [`open_dir`] the first time.
    pub(crate) fn get(&mut self, tree: &Tree, d: DirId) -> io::Result<&Anchor> {
        if !self.open.contains_key(&d) {
            if self.open.len() >= OPEN_DIRS {
                self.open.clear();
            }
            self.open.insert(d, open_dir(tree, d)?);
        }
        Ok(&self.open[&d])
    }
}

/// Destination directories of one run: `root` (a path the user chose,
/// made if missing, links followed) and below it directories by name
/// (made if missing, links never followed).
#[derive(Debug, Default)]
pub(crate) struct DestDirs {
    root: Option<Anchor>,
    open: HashMap<Vec<OsString>, Anchor>,
}

impl DestDirs {
    /// The directory `rel` below `root`.
    pub(crate) fn get(&mut self, root: &Path, rel: &[OsString]) -> io::Result<&Anchor> {
        let base = match &mut self.root {
            Some(base) => base,
            slot @ None => {
                std::fs::create_dir_all(root)?;
                slot.insert(Anchor::open_path(root)?)
            }
        };
        if rel.is_empty() {
            return Ok(base);
        }
        if !self.open.contains_key(rel) {
            if self.open.len() >= OPEN_DIRS {
                self.open.clear();
            }
            let mut dir = base.child(&rel[0], true)?;
            for name in &rel[1..] {
                dir = dir.child(name, true)?;
            }
            self.open.insert(rel.to_vec(), dir);
        }
        Ok(&self.open[rel])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_existing_link_or_file_is_not_made_a_directory() {
        let t = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(t.path(), t.path().join("l")).unwrap();
        std::fs::write(t.path().join("f"), "f").unwrap();
        let a = Anchor::open_path(t.path()).unwrap();
        for name in ["l", "f"] {
            let e = a.child(OsStr::new(name), true).unwrap_err();
            assert!(
                e.to_string().contains("symbolic links are not followed"),
                "{name}: {e}"
            );
        }
        std::fs::create_dir(t.path().join("d")).unwrap();
        assert!(a.child(OsStr::new("d"), true).is_ok());
    }

    #[test]
    fn a_refused_mkdir_opens_an_existing_directory_or_says_why() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: no arguments, no memory.
        if unsafe { libc::geteuid() } == 0 {
            return; // root may write anywhere
        }
        let t = tempfile::tempdir().unwrap();
        let ro = t.path().join("ro");
        std::fs::create_dir_all(ro.join("d")).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
        let a = Anchor::open_path(&ro).unwrap();
        assert!(a.child(OsStr::new("d"), true).is_ok());
        let e = a.child(OsStr::new("new"), true).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{e}");
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn without_proc_the_message_says_so() {
        let e = fd_dir_available(Path::new("/no/such/proc/self/fd")).unwrap_err();
        assert!(e.to_string().contains("/proc"), "{e}");
        assert!(fd_dir_available(Path::new("/proc/self/fd")).is_ok());
    }
}
