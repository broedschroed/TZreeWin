// SPDX-License-Identifier: GPL-3.0-or-later

//! Directory operations (manual 2.2, 2.4, 3.2): make, rename, delete and
//! prune.
//!
//! [`run`] changes the disk and then brings the affected part of the tree
//! in line with it, also after a failure. An operation names its directory
//! by [`DirId`], name and device/inode ([`DirOp`]) and does nothing if the
//! disk no longer has that directory there. Symbolic links are never
//! followed below the tree root.

mod prune;
mod sys;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub use sys::Ident;

use crate::ops::{OpProgress, OpReport};
use crate::tree::{log_dir, relog_keep_tags, CancelToken, DirId, LogOptions, Tree};

/// What to do with a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirAction {
    /// Create these levels below the directory.
    Make(Vec<OsString>),
    /// Give it this plain name, replacing nothing.
    Rename(OsString),
    /// Remove it if it is empty.
    Delete,
    /// Remove it with everything in it. `home` is the home directory,
    /// which (with its ancestors) is never removed.
    Prune { home: Option<PathBuf> },
}

/// An operation on one directory of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirOp {
    pub dir: DirId,
    /// Its name and identity when the user was asked.
    pub name: OsString,
    pub ident: Ident,
    pub action: DirAction,
}

/// Device and inode of the directory at `path`, not following a link there.
pub fn ident_at(path: &Path) -> io::Result<Ident> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() {
        return Err(io::Error::other("not a directory"));
    }
    Ok((m.dev(), m.ino()))
}

/// The levels named by the input of "Make directory": `/` and `\` both
/// separate. Absolute paths and `..` are refused (the message).
pub fn parse_new_dir(text: &str) -> Result<Vec<OsString>, &'static str> {
    if text.starts_with(['/', '\\']) {
        return Err("Absolute paths are not allowed");
    }
    let mut parts = Vec::new();
    for part in text.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return Err("\"..\" is not allowed"),
            "~" if parts.is_empty() => return Err("Absolute paths are not allowed"),
            p if p.contains('\0') => return Err("Invalid name"),
            p => parts.push(OsString::from(p)),
        }
    }
    if parts.is_empty() || text.trim().is_empty() {
        return Err("Empty name");
    }
    Ok(parts)
}

/// Checks the input of the directory rename: a plain name.
pub fn check_plain_name(text: &str) -> Result<(), &'static str> {
    match text {
        "" | "." | ".." => Err("Invalid name"),
        t if t.contains(['/', '\0']) => Err("Plain name only"),
        _ => Ok(()),
    }
}

/// True if the directory has no entry at all (read from the disk).
pub fn is_empty_on_disk(path: &Path) -> io::Result<bool> {
    Ok(fs::read_dir(path)?.next().is_none())
}

/// Why `path` must never be pruned or moved, if it is such a directory:
/// the root of the file system, or the home directory or one containing it
/// (compared by device and inode, so other spellings do not matter).
pub fn protected(path: &Path, home: Option<&Path>) -> Option<&'static str> {
    let id = |m: io::Result<fs::Metadata>| m.ok().map(|m| (m.dev(), m.ino()));
    let this = id(fs::symlink_metadata(path))?;
    if id(fs::metadata("/")) == Some(this) {
        return Some("the root of the file system");
    }
    let home = home.filter(|h| h.is_absolute())?;
    let real = fs::canonicalize(home).ok();
    let hit = [Some(home), real.as_deref()]
        .into_iter()
        .flatten()
        .flat_map(Path::ancestors)
        .any(|a| id(fs::metadata(a)) == Some(this) || id(fs::symlink_metadata(a)) == Some(this));
    hit.then_some("the home directory or a directory containing it")
}

/// True if `d` and every directory below it is logged, i.e. the tree shows
/// all of the branch.
pub fn branch_logged(tree: &Tree, d: DirId) -> bool {
    tree.is_logged(d) && tree.children(d).iter().all(|c| branch_logged(tree, *c))
}

/// Test seams of [`run_with`].
#[derive(Default)]
pub struct DirEnv<'a> {
    /// Called with its path before a walk opens a subdirectory.
    pub before_enter: Option<&'a mut dyn FnMut(&Path)>,
}

impl DirEnv<'_> {
    fn entering(&mut self, path: &Path) {
        if let Some(hook) = self.before_enter.as_mut() {
            hook(path);
        }
    }
}

/// Runs `op`. A request for a directory that changed does nothing and
/// reports it.
pub fn run(
    tree: &mut Tree,
    op: &DirOp,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    run_with(tree, op, cancel, progress, &mut DirEnv::default())
}

/// [`run`] with test seams.
pub fn run_with(
    tree: &mut Tree,
    op: &DirOp,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
    env: &mut DirEnv,
) -> OpReport {
    let mut report = OpReport::default();
    let d = op.dir;
    let valid = (d.0 as usize) < tree.dir_count()
        && tree.is_attached(d)
        && tree.dir_name(d) == op.name.as_os_str();
    if !valid {
        fail(&mut report, PathBuf::from(&op.name), changed());
        return report;
    }
    let path = tree.path(d);
    match &op.action {
        DirAction::Make(parts) => {
            match make(tree, op, parts) {
                Ok(()) => report.done = 1,
                Err(e) => fail(&mut report, join(&path, parts), e),
            }
            show_new(tree, d, parts);
        }
        DirAction::Rename(new) => match rename(tree, op, new) {
            Ok(()) => {
                tree.rename_dir(d, new.clone());
                report.done = 1;
            }
            Err(e) => {
                fail(&mut report, path, e);
                resync_around(tree, d);
            }
        },
        DirAction::Delete => {
            match delete(tree, op) {
                Ok(()) => report.done = 1,
                Err(e) => fail(&mut report, path, e),
            }
            resync_around(tree, d);
        }
        DirAction::Prune { home } => {
            let mut job = Job {
                report: &mut report,
                cancel,
                progress,
                env,
            };
            if let Err(e) = prune::prune(tree, op, home.as_deref(), &mut job) {
                fail(job.report, path, e);
            }
            if let Some(p) = tree.parent(d) {
                resync(tree, p);
            }
            resync_branch(tree, d);
        }
    }
    report
}

/// What the walks of a running operation share.
struct Job<'a, 'e> {
    report: &'a mut OpReport,
    cancel: &'a CancelToken,
    progress: &'a mut dyn FnMut(OpProgress),
    env: &'a mut DirEnv<'e>,
}

impl Job<'_, '_> {
    /// Counts one handled entry.
    fn done(&mut self, path: PathBuf) {
        self.report.done += 1;
        (self.progress)(OpProgress {
            done: self.report.done,
            total: 0,
            path,
        });
    }
}

fn fail(report: &mut OpReport, path: PathBuf, e: io::Error) {
    report.failed.push((path, e));
}

fn changed() -> io::Error {
    io::Error::other("the directory has changed, nothing done")
}

fn join(base: &Path, parts: &[OsString]) -> PathBuf {
    let mut p = base.to_path_buf();
    p.extend(parts);
    p
}

/// Opens directory `d` of the tree: the root path as the user gave it, then
/// level by level without following links.
fn open_dir(tree: &Tree, d: DirId) -> io::Result<OwnedFd> {
    let mut names = Vec::new();
    let mut cur = d;
    while let Some(p) = tree.parent(cur) {
        names.push(tree.dir_name(cur));
        cur = p;
    }
    let mut fd = sys::open_path(&tree.path(cur))?;
    for name in names.iter().rev() {
        fd = sys::open_child(fd.as_raw_fd(), name)?;
    }
    Ok(fd)
}

/// Fails unless `fd` is the directory the operation was asked for.
fn same(fd: &OwnedFd, expected: Ident) -> io::Result<()> {
    if sys::ident(fd)? == expected {
        Ok(())
    } else {
        Err(changed())
    }
}

/// The parent of `d` opened, after checking that `d`'s name in it is still
/// the expected directory. The root has no parent here.
fn open_parent(tree: &Tree, op: &DirOp) -> io::Result<OwnedFd> {
    let Some(parent) = tree.parent(op.dir) else {
        return Err(io::Error::other("this is the root of the tree"));
    };
    let fd = open_dir(tree, parent)?;
    match sys::lstat_at(fd.as_raw_fd(), &op.name)? {
        Some(st) if sys::is_dir(&st) && sys::ident_of(&st) == op.ident => Ok(fd),
        _ => Err(changed()),
    }
}

fn make(tree: &Tree, op: &DirOp, parts: &[OsString]) -> io::Result<()> {
    let mut fd = open_dir(tree, op.dir)?;
    same(&fd, op.ident)?;
    for (i, name) in parts.iter().enumerate() {
        let made = sys::mkdir_at(fd.as_raw_fd(), name, 0o777)?;
        if !made && i + 1 == parts.len() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        fd = sys::open_child(fd.as_raw_fd(), name)?;
    }
    Ok(())
}

fn rename(tree: &Tree, op: &DirOp, new: &OsStr) -> io::Result<()> {
    check_plain_name(&new.to_string_lossy()).map_err(io::Error::other)?;
    let parent = open_parent(tree, op)?;
    let fd = parent.as_raw_fd();
    sys::rename_dir_noreplace(fd, &op.name, fd, new)
}

fn delete(tree: &Tree, op: &DirOp) -> io::Result<()> {
    let parent = open_parent(tree, op)?;
    sys::remove_at(parent.as_raw_fd(), &op.name, true).map_err(|e| {
        if e.raw_os_error() == Some(libc::ENOTEMPTY) {
            io::Error::other("not empty (Alt-P prunes it)")
        } else {
            e
        }
    })
}

// --- Tree updates ------------------------------------------------------------

/// Reads one logged directory again, keeping tags. Unlogged ones stay so.
fn resync(tree: &mut Tree, d: DirId) {
    if tree.is_attached(d) && tree.is_logged(d) {
        relog_keep_tags(tree, d, false);
    }
}

/// [`resync`] of `d` and its parent.
fn resync_around(tree: &mut Tree, d: DirId) {
    if let Some(p) = tree.parent(d) {
        resync(tree, p);
    }
    resync(tree, d);
}

/// [`resync`] of every logged directory of the branch of `d`.
fn resync_branch(tree: &mut Tree, d: DirId) {
    if tree.is_attached(d) && tree.is_logged(d) {
        resync(tree, d);
        for c in tree.children(d).to_vec() {
            resync_branch(tree, c);
        }
    }
}

/// Logs one level of an unlogged directory.
fn expand(tree: &mut Tree, d: DirId) {
    if !tree.is_logged(d) {
        let _ = log_dir(
            tree,
            d,
            false,
            &LogOptions::default(),
            &CancelToken::default(),
            &mut |_| {},
        );
    }
}

fn child(tree: &Tree, d: DirId, name: &OsStr) -> Option<DirId> {
    tree.children(d)
        .iter()
        .copied()
        .find(|c| tree.dir_name(*c) == name)
}

/// Makes the levels `parts` below `d` visible, each logged completely.
fn show_new(tree: &mut Tree, mut d: DirId, parts: &[OsString]) {
    expand(tree, d);
    for name in parts {
        if child(tree, d, name).is_none() {
            resync(tree, d);
        }
        let Some(c) = child(tree, d, name) else {
            return;
        };
        expand(tree, c);
        d = c;
    }
}
