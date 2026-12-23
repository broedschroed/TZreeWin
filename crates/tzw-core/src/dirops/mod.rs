// SPDX-License-Identifier: GPL-3.0-or-later

//! Directory operations (manual 2.2, 2.4, 3.2): make, rename, delete,
//! prune, graft and mirror.
//!
//! [`run`] changes the disk and then brings the affected part of the tree
//! in line with it, also after a failure. An operation names its directory
//! by [`DirId`], name and device/inode ([`DirOp`]) and does nothing if the
//! disk no longer has that directory there. Symbolic links are never
//! followed below the tree root.

mod prune;
pub(crate) use tzw_sys::fd as sys;
mod transfer;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

pub use sys::Ident;

/// True if `dest`, or as far as it exists, is the directory `dir` or lies
/// inside it (by device and inode).
pub fn is_inside(dir: &Path, dest: &Path) -> io::Result<bool> {
    let own = std::collections::HashSet::from([ident_at(dir)?]);
    transfer::lies_within(&own, dest)
}

use crate::ops::{Conflict, OpProgress, OpReport, Phase};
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
    /// Move it with everything in it into the directory `dest` (created if
    /// missing). `home` as for Prune.
    Graft {
        dest: PathBuf,
        home: Option<PathBuf>,
    },
    /// Copy what is logged below it into `dest` and the levels `below`.
    Mirror {
        dest: PathBuf,
        below: Vec<OsString>,
        replace: Conflict,
    },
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
    let m = fs::symlink_metadata(path).ok()?;
    protected_ident((m.dev(), m.ino()), home)
}

/// [`protected`] for a directory known by device and inode.
pub fn protected_ident(this: Ident, home: Option<&Path>) -> Option<&'static str> {
    let id = |m: io::Result<fs::Metadata>| m.ok().map(|m| (m.dev(), m.ino()));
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

/// Refuses a destination with `..` after a level that does not exist yet:
/// making the levels before it would leave stray directories elsewhere,
/// possibly inside the source.
pub fn check_new_levels(dest: &Path) -> io::Result<()> {
    let mut prefix = PathBuf::new();
    let mut missing = false;
    for c in dest.components() {
        if missing && c == Component::ParentDir {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the destination has .. after a directory that does not exist",
            ));
        }
        prefix.push(c);
        missing = missing || fs::metadata(&prefix).is_err();
    }
    Ok(())
}

/// True if `d` and every directory below it is logged, i.e. the tree shows
/// all of the branch.
pub fn branch_logged(tree: &Tree, d: DirId) -> bool {
    tree.is_logged(d) && tree.children(d).iter().all(|c| branch_logged(tree, *c))
}

/// Why `action` must not be done to directory `d` because of a mount
/// point, as the tree's mount list says (read it again first): a mount
/// point is never renamed, deleted, pruned, grafted or mirrored, and a
/// branch holding one is never renamed, pruned or grafted.
pub fn mount_refusal(tree: &Tree, d: DirId, action: &DirAction) -> Option<String> {
    let path = tree.path(d);
    // Not resolved on a network filesystem (see Tree::real_of).
    let real = tree.real_of(&path).unwrap_or(path);
    let mounts = tree.mounts();
    let (verb, whole_branch) = match action {
        DirAction::Make(_) => return None,
        DirAction::Rename(_) => ("renamed", true),
        DirAction::Delete => ("deleted", false),
        DirAction::Prune { .. } => ("pruned", true),
        DirAction::Graft { .. } => ("grafted", true),
        // A drive's top may be mirrored; what is mounted below it is
        // left out.
        DirAction::Mirror { .. } if tree.parent(d).is_none() => return None,
        DirAction::Mirror { .. } => ("mirrored", false),
    };
    if mounts.is_mount(&real) {
        return Some(format!("A mount point is never {verb}"));
    }
    if whole_branch {
        if let Some(m) = mounts.within(&real).into_iter().find(|m| *m != real) {
            return Some(format!(
                "Not {verb}: the branch holds the mount point {}",
                m.display()
            ));
        }
    }
    None
}

/// Test seams of [`run_with`].
#[derive(Default)]
pub struct DirEnv<'a> {
    /// Called with its path before a walk opens a subdirectory.
    pub before_enter: Option<&'a mut dyn FnMut(&Path)>,
    /// Makes a graft behave as if `dest` were on another file system.
    pub force_copy: bool,
    /// Called when a copying graft has copied all, before it checks.
    pub before_verify: Option<&'a mut dyn FnMut(&Path)>,
    /// Called before a copying graft deletes the source.
    pub before_delete: Option<&'a mut dyn FnMut(&Path)>,
}

impl DirEnv<'_> {
    fn entering(&mut self, path: &Path) {
        if let Some(hook) = self.before_enter.as_mut() {
            hook(path);
        }
    }

    fn verifying(&mut self, path: &Path) {
        if let Some(hook) = self.before_verify.as_mut() {
            hook(path);
        }
    }

    fn deleting(&mut self, path: &Path) {
        if let Some(hook) = self.before_delete.as_mut() {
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
    // Mounts may have come or gone since the question: what lies under a
    // changed one may be another filesystem now.
    let d = op.dir;
    let mut paths: Vec<PathBuf> = Vec::new();
    if (d.0 as usize) < tree.dir_count() {
        paths.push(tree.path(d));
    }
    if let DirAction::Graft { dest, .. } | DirAction::Mirror { dest, .. } = &op.action {
        paths.push(dest.clone());
    }
    if let Some(why) = tree.reload_mounts_for(&paths) {
        fail(&mut report, PathBuf::from(&op.name), io::Error::other(why));
        return report;
    }
    let valid = (d.0 as usize) < tree.dir_count()
        && tree.is_attached(d)
        && tree.dir_name(d) == op.name.as_os_str();
    if !valid {
        fail(&mut report, PathBuf::from(&op.name), changed());
        return report;
    }
    let path = tree.path(d);
    if let Some(why) = mount_refusal(tree, d, &op.action) {
        fail(&mut report, path, io::Error::other(why));
        return report;
    }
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
        DirAction::Graft { dest, home } => {
            let mut job = Job {
                report: &mut report,
                cancel,
                progress,
                env,
            };
            let mut dest = dest.clone();
            let moved = transfer::graft(tree, op, &mut dest, home.as_deref(), &mut job);
            let moved = moved.unwrap_or_else(|e| {
                fail(job.report, path, e);
                false
            });
            if moved {
                move_branch(tree, d, &dest);
            } else {
                resync_around(tree, d);
                resync_branch(tree, d);
                resync_path(tree, &dest.join(&op.name));
            }
        }
        DirAction::Mirror {
            dest,
            below,
            replace,
        } => {
            let mut job = Job {
                report: &mut report,
                cancel,
                progress,
                env,
            };
            if let Err(e) = transfer::mirror(tree, op, dest, below, *replace, &mut job) {
                fail(job.report, path, e);
            }
            resync_path(tree, &join(dest, below));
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
            phase: Phase::End { untag: false },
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
    // Search permission is enough to pass through.
    let mut fd = sys::locate(&tree.path(cur))?;
    for name in names.iter().rev() {
        fd = sys::locate_child(fd.as_raw_fd(), name)?;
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

/// The tree directory at `path` (which exists), logging the levels on the
/// way, so that all of it is shown; `None` if it is not below the root.
fn show_dir(tree: &mut Tree, path: &Path) -> Option<DirId> {
    let real = fs::canonicalize(path).ok()?;
    let (mut d, rel) = tree.drive_for(&real)?;
    for part in rel.iter() {
        expand(tree, d);
        if child(tree, d, part).is_none() {
            resync(tree, d);
        }
        d = child(tree, d, part)?;
    }
    expand(tree, d);
    tree.is_logged(d).then_some(d)
}

/// After a graft: the branch of `d` is now in the directory `dest`.
fn move_branch(tree: &mut Tree, d: DirId, dest: &Path) {
    let old = tree.parent(d);
    // Taken out first: reading the parent again would forget the branch.
    tree.unlink_dir(d);
    match show_dir(tree, dest) {
        Some(p) => {
            tree.adopt_dir(d, p);
            resync(tree, p);
            resync_branch(tree, d);
        }
        None => tree.drop_dir(d),
    }
    if let Some(p) = old {
        resync(tree, p);
    }
}

/// Reads again what the tree shows of `path` after it was written to: its
/// branch if it is in the tree, else the nearest directory above it that
/// is.
fn resync_path(tree: &mut Tree, path: &Path) {
    let mut base = path;
    let real = loop {
        match (fs::canonicalize(base), base.parent()) {
            (Ok(real), _) => break real,
            (Err(_), Some(up)) => base = up,
            (Err(_), None) => return,
        }
    };
    let Some((mut d, rel)) = tree.drive_for(&real) else {
        // Written around drives: all of them may have changed.
        if base == path {
            for t in tree.drives().to_vec() {
                let around = fs::canonicalize(tree.path(t)).is_ok_and(|r| r.starts_with(&real));
                if around {
                    resync_branch(tree, t);
                }
            }
        }
        return;
    };
    let mut all = base == path;
    for part in rel.iter() {
        match child(tree, d, part) {
            Some(c) => d = c,
            None => {
                all = false;
                break;
            }
        }
    }
    if all {
        resync_branch(tree, d);
    } else {
        resync(tree, d);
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

/// Makes the levels `parts` below `d` visible, each logged completely and
/// none of them, nor `d`, collapsed.
fn show_new(tree: &mut Tree, mut d: DirId, parts: &[OsString]) {
    expand(tree, d);
    tree.set_collapsed(d, false);
    for name in parts {
        if child(tree, d, name).is_none() {
            resync(tree, d);
        }
        let Some(c) = child(tree, d, name) else {
            return;
        };
        // What the tree may still know of an earlier one is out of date.
        resync(tree, c);
        expand(tree, c);
        tree.set_collapsed(c, false);
        d = c;
    }
}
