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
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};

use crate::dirops::sys;
use crate::durable::changed_since_listed;
use crate::tree::{DirId, Tree};

/// An open directory, reached by its path through `/proc/self/fd`.
#[derive(Debug)]
pub(crate) struct Anchor {
    fd: OwnedFd,
    path: PathBuf,
}

impl Anchor {
    fn new(fd: OwnedFd) -> Anchor {
        let path = PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()));
        Anchor { fd, path }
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
        sys::locate(path).map(Anchor::new)
    }

    /// Opens (with `create`: makes first) the subdirectory `name` without
    /// following a link.
    pub(crate) fn child(&self, name: &OsStr, create: bool) -> io::Result<Anchor> {
        let fd = self.fd.as_raw_fd();
        if create {
            sys::mkdir_at(fd, name, 0o777)?;
        }
        sys::locate_child(fd, name).map(Anchor::new)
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
