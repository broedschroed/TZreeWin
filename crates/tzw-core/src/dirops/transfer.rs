// SPDX-License-Identifier: GPL-3.0-or-later

//! Graft (move a branch) and Mirror (copy its logged part).
//!
//! Both walk the source by directory descriptors. A file is copied with the
//! file operations' [`copy_one`] (temporary file, then commit), addressed
//! through `/proc/self/fd/<descriptor>/<name>`, so that it lands in exactly
//! the directory opened, whatever happens to the paths.
//!
//! A graft across file systems deletes nothing before every entry was
//! copied, checked at the destination and flushed to disk, and then only
//! the entries it copied, each only if unchanged since. It never removes a
//! directory recursively.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::prune::{too_deep, MAX_DEPTH};
use super::sys::{self, Ident};
use super::{
    check_new_levels, open_dir, open_parent, protected, protected_ident, same, DirOp, Job,
};
use crate::ops::{copy_one, decide, Conflict, Decision, OpEnv};
use crate::tree::{DirId, Tree};

/// A source entry that was copied, as it was then.
struct Copied {
    name: OsString,
    st: libc::stat,
    /// Entries of a directory.
    children: Option<Vec<Copied>>,
}

struct Walk<'w, 'j, 'e> {
    job: &'w mut Job<'j, 'e>,
    /// Mirror lists the logged entries of the tree; a graft reads the disk.
    tree: Option<&'w Tree>,
    /// Mirror: what to do with existing files. `None` (graft): everything
    /// at the destination must be new, and no mount is entered.
    replace: Option<Conflict>,
    /// Entries of the source, which are never written to.
    source: HashSet<Ident>,
    /// Destination directories entered, which are never copied from.
    dest_dirs: HashSet<Ident>,
    /// Files this run wrote, which are not replaced again.
    written: HashSet<Ident>,
    /// Cleared by every entry that was not copied.
    complete: bool,
}

/// `name` in the open directory `dir`, as a path.
fn at(dir: &OwnedFd, name: &OsStr) -> PathBuf {
    let mut p = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    p.push(name);
    p
}

fn other(msg: &str) -> io::Error {
    io::Error::other(msg.to_owned())
}

impl Walk<'_, '_, '_> {
    fn fail(&mut self, path: PathBuf, e: io::Error) {
        self.complete = false;
        self.job.report.failed.push((path, e));
    }

    fn skip(&mut self, why: &str) {
        self.job.report.skipped += 1;
        self.job.report.note_skips([why]);
    }

    /// The names to copy from `dir` (`d` in the tree for a mirror), each
    /// with its tree id if it is a directory of the tree.
    fn entries(
        &mut self,
        dir: &OwnedFd,
        d: Option<DirId>,
    ) -> io::Result<Vec<(OsString, Option<DirId>)>> {
        let (Some(tree), Some(d)) = (self.tree, d) else {
            let names = sys::list(dir.as_raw_fd())?;
            return Ok(names.into_iter().map(|n| (n, None)).collect());
        };
        let mut out: Vec<_> = tree
            .files(d)
            .iter()
            .map(|f| (f.name.clone(), None))
            .collect();
        for &c in tree.children(d) {
            if tree.is_door(c) {
                self.skip("mount point (a drive of its own)");
            } else if tree.is_logged(c) {
                out.push((tree.dir_name(c).to_owned(), Some(c)));
            } else {
                self.skip("unlogged directory");
            }
        }
        Ok(out)
    }

    /// Copies the content of `src` (shown as `path`) into `dst`.
    fn content(
        &mut self,
        src: &OwnedFd,
        dst: &OwnedFd,
        path: &Path,
        d: Option<DirId>,
        depth: usize,
    ) -> Vec<Copied> {
        let mut done = Vec::new();
        if depth >= MAX_DEPTH {
            self.fail(path.to_path_buf(), too_deep());
            return done;
        }
        let entries = match self.entries(src, d) {
            Ok(e) => e,
            Err(e) => {
                self.fail(path.to_path_buf(), e);
                return done;
            }
        };
        for (name, child) in entries {
            if self.job.cancel.is_cancelled() {
                self.complete = false;
                break;
            }
            let shown = path.join(&name);
            let st = match sys::lstat_at(src.as_raw_fd(), &name) {
                Ok(Some(st)) => st,
                Ok(None) => {
                    self.fail(shown, io::Error::from(io::ErrorKind::NotFound));
                    continue;
                }
                Err(e) => {
                    self.fail(shown, e);
                    continue;
                }
            };
            // The tree says what a mirror expects there.
            let tree_differs = self.tree.is_some() && child.is_some() != sys::is_dir(&st);
            if tree_differs {
                self.fail(shown, other("changed since it was logged"));
                continue;
            }
            let res = if sys::is_dir(&st) {
                self.directory(src, dst, &name, &st, &shown, child, depth)
            } else {
                self.file(src, dst, &name, &st, &shown)
                    .map(|copied| copied.then_some(None))
            };
            match res {
                Ok(Some(children)) => done.push(Copied { name, st, children }),
                Ok(None) => {}
                // Cancelled inside a file; its partial copy is gone.
                Err(_) if self.job.cancel.is_cancelled() => {
                    self.complete = false;
                    break;
                }
                Err(e) => self.fail(shown, e),
            }
        }
        done
    }

    /// Copies one directory; `Ok(None)` if it was left out on purpose.
    #[allow(clippy::too_many_arguments)]
    fn directory(
        &mut self,
        src: &OwnedFd,
        dst: &OwnedFd,
        name: &OsStr,
        st: &libc::stat,
        path: &Path,
        d: Option<DirId>,
        depth: usize,
    ) -> io::Result<Option<Option<Vec<Copied>>>> {
        self.job.env.entering(path);
        let from = if self.replace.is_none() {
            sys::open_child_same_mount(src.as_raw_fd(), name)?
        } else {
            sys::open_child(src.as_raw_fd(), name)?
        };
        same(&from, sys::ident_of(st))?;
        if self.dest_dirs.contains(&sys::ident_of(st)) {
            return Err(other("the destination is inside the source"));
        }
        let made = sys::mkdir_at(dst.as_raw_fd(), name, 0o700)?;
        if !made && self.replace.is_none() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        let to = sys::open_child(dst.as_raw_fd(), name)?;
        let id = sys::ident(&to)?;
        if self.source.contains(&id) {
            self.skip("destination is part of the source");
            return Ok(None);
        }
        self.dest_dirs.insert(id);
        let children = self.content(&from, &to, path, d, depth + 1);
        // Only what was created here takes the source's attributes.
        if made {
            sys::copy_attributes(to.as_raw_fd(), st);
        }
        Ok(Some(Some(children)))
    }

    /// Copies one file or link; `Ok(false)` if it was left out on purpose.
    fn file(
        &mut self,
        src: &OwnedFd,
        dst: &OwnedFd,
        name: &OsStr,
        st: &libc::stat,
        path: &Path,
    ) -> io::Result<bool> {
        let from = at(src, name);
        let to = at(dst, name);
        let meta = fs::symlink_metadata(&from)?;
        if (meta.dev(), meta.ino()) != sys::ident_of(st) {
            return Err(other("changed while it was copied"));
        }
        let mut replace = false;
        if let Some(there) = sys::lstat_at(dst.as_raw_fd(), name)? {
            let Some(policy) = self.replace else {
                return Err(io::Error::from(io::ErrorKind::AlreadyExists));
            };
            let id = sys::ident_of(&there);
            // A link must not replace what it points to.
            let own_target = meta.file_type().is_symlink()
                && fs::metadata(&from).is_ok_and(|m| (m.dev(), m.ino()) == id);
            if id == sys::ident_of(st) || own_target {
                self.skip("same file");
                return Ok(false);
            }
            if self.source.contains(&id) {
                self.skip("destination is part of the source");
                return Ok(false);
            }
            if self.written.contains(&id) {
                return Err(other("two names of the source are one at the destination"));
            }
            match there.st_mode & libc::S_IFMT {
                libc::S_IFREG | libc::S_IFLNK => {}
                libc::S_IFDIR => return Err(other("the destination is a directory")),
                _ => return Err(other("the destination is a special file")),
            }
            // The times and sizes of a link say nothing about a file.
            let link = there.st_mode & libc::S_IFMT == libc::S_IFLNK;
            if meta.file_type().is_symlink() != link && policy != Conflict::Overwrite {
                return Err(other(if link {
                    "the destination is a link"
                } else {
                    "the destination is a file"
                }));
            }
            match decide(policy, &meta, &fs::symlink_metadata(&to)?) {
                Decision::Replace => replace = true,
                _ => {
                    self.skip("exists");
                    return Ok(false);
                }
            }
        }
        copy_one(
            &OpEnv::default(),
            &from,
            &meta,
            &to,
            replace,
            self.job.cancel,
        )?;
        // The graft flushes the whole destination with syncfs later.
        if let Some(st) = sys::lstat_at(dst.as_raw_fd(), name)? {
            self.written.insert(sys::ident_of(&st));
        }
        self.job.done(path.to_path_buf());
        Ok(true)
    }
}

/// True if `path`, or as far as it exists, is one of `dirs` or lies below
/// one: its nearest existing ancestor and the parents of that are compared
/// by device and inode, so links and other spellings do not matter.
pub(super) fn lies_within(dirs: &HashSet<Ident>, path: &Path) -> io::Result<bool> {
    let mut base = path;
    while !fs::metadata(base).is_ok_and(|m| m.is_dir()) {
        base = base
            .parent()
            .ok_or_else(|| other("the destination cannot be read"))?;
    }
    let mut fd = sys::locate(base)?;
    loop {
        let id = sys::ident(&fd)?;
        if dirs.contains(&id) {
            return Ok(true);
        }
        let up = sys::locate_child(fd.as_raw_fd(), OsStr::new(".."))?;
        if sys::ident(&up)? == id {
            return Ok(false);
        }
        fd = up;
    }
}

fn inside() -> io::Error {
    other("the destination is inside the source")
}

/// The identities of all directories of the branch on disk, as far as they
/// can be read.
fn scan(dir: &OwnedFd, depth: usize, out: &mut HashSet<Ident>) {
    if let Ok(id) = sys::ident(dir) {
        out.insert(id);
    }
    if depth >= MAX_DEPTH {
        return;
    }
    for name in sys::list(dir.as_raw_fd()).unwrap_or_default() {
        if let Ok(sub) = sys::open_child_same_mount(dir.as_raw_fd(), &name) {
            scan(&sub, depth + 1, out);
        }
    }
}

/// Moves the branch into the directory `dest`, which is replaced by its
/// canonical path (it may be written with `..` through the branch itself).
/// `Ok(true)` if the branch is now there and gone from where it was.
pub(super) fn graft(
    tree: &Tree,
    op: &DirOp,
    dest: &mut PathBuf,
    home: Option<&Path>,
    job: &mut Job,
) -> io::Result<bool> {
    let path = tree.path(op.dir);
    if let Some(why) = protected(&path, home).or_else(|| protected_ident(op.ident, home)) {
        return Err(io::Error::other(format!("{why} is never moved")));
    }
    let parent = open_parent(tree, op)?;
    let src = sys::open_child_same_mount(parent.as_raw_fd(), &op.name)?;
    same(&src, op.ident)?;
    let own = HashSet::from([op.ident]);
    if lies_within(&own, dest)? {
        return Err(inside());
    }
    check_new_levels(dest)?;
    fs::create_dir_all(&dest)?;
    *dest = fs::canonicalize(&dest)?;
    let dest = dest.as_path();
    let to = sys::open_path(dest)?;
    if lies_within(&own, dest)? {
        return Err(inside());
    }
    if sys::ident(&to)? == sys::ident(&parent)? {
        return Err(other("the branch is already there"));
    }
    if sys::lstat_at(to.as_raw_fd(), &op.name)?.is_some() {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    let renamed = if job.env.force_copy {
        Err(io::Error::from_raw_os_error(libc::EXDEV))
    } else {
        sys::rename_dir_noreplace(parent.as_raw_fd(), &op.name, to.as_raw_fd(), &op.name)
    };
    match renamed {
        Ok(()) => {
            job.done(path);
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            copy_and_delete(&parent, &src, &to, dest, &path, op, job)
        }
        Err(e) => Err(e),
    }
}

/// The graft to another file system.
fn copy_and_delete(
    parent: &OwnedFd,
    src: &OwnedFd,
    to: &OwnedFd,
    dest: &Path,
    path: &Path,
    op: &DirOp,
    job: &mut Job,
) -> io::Result<bool> {
    let name = op.name.as_os_str();
    let mut source = HashSet::new();
    scan(src, 0, &mut source);
    // Also through a bind mount of a directory of the branch.
    if lies_within(&source, dest)? {
        return Err(inside());
    }
    let st = sys::fstat(src.as_raw_fd())?;
    if !sys::mkdir_at(to.as_raw_fd(), name, 0o700)? {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    let target = sys::open_child(to.as_raw_fd(), name)?;
    let mut walk = Walk {
        dest_dirs: HashSet::from([sys::ident(&target)?]),
        job,
        tree: None,
        replace: None,
        source,
        written: HashSet::new(),
        complete: true,
    };
    let copied = walk.content(src, &target, path, None, 0);
    sys::copy_attributes(target.as_raw_fd(), &st);
    let mut complete = walk.complete && !job.cancel.is_cancelled();
    if complete {
        job.env.verifying(path);
        let checked =
            verify(&target, &copied, 0).and_then(|()| tzw_sys::durable::syncfs(target.as_raw_fd()));
        if let Err(e) = checked {
            job.report.failed.push((dest.join(name), e));
            complete = false;
        }
    }
    if !complete {
        // The first message is the one shown.
        job.report.done = 0;
        job.report.failed.insert(
            0,
            (
                dest.join(name),
                other("source NOT deleted: the copy is incomplete and was left there"),
            ),
        );
        return Ok(false);
    }
    job.env.deleting(path);
    let failed = job.report.failed.len();
    remove_copied(src, &copied, path, job);
    if !job.cancel.is_cancelled() {
        match sys::remove_at(parent.as_raw_fd(), name, true) {
            Ok(()) => return Ok(true),
            // Explained by what was kept inside.
            Err(_) if job.report.failed.len() > failed => {}
            Err(e) => job.report.failed.push((path.to_path_buf(), e)),
        }
    }
    // The first message is the one shown.
    job.report.failed.insert(
        0,
        (
            path.to_path_buf(),
            other("all was copied, but parts of the source were kept"),
        ),
    );
    Ok(false)
}

/// Every copied entry exists at the destination with its type and size.
fn verify(dst: &OwnedFd, copied: &[Copied], depth: usize) -> io::Result<()> {
    for c in copied {
        let there = sys::lstat_at(dst.as_raw_fd(), &c.name)?;
        let ok = there.is_some_and(|t| {
            t.st_mode & libc::S_IFMT == c.st.st_mode & libc::S_IFMT
                && (c.children.is_some() || t.st_size == c.st.st_size)
        });
        if !ok {
            return Err(io::Error::other(format!(
                "the copy of {} does not match",
                c.name.to_string_lossy()
            )));
        }
        if let Some(children) = &c.children {
            if depth >= MAX_DEPTH {
                return Err(too_deep());
            }
            let sub = sys::open_child(dst.as_raw_fd(), &c.name)?;
            verify(&sub, children, depth + 1)?;
        }
    }
    Ok(())
}

fn unchanged(now: &libc::stat, then: &libc::stat) -> bool {
    sys::ident_of(now) == sys::ident_of(then)
        && now.st_mode == then.st_mode
        && now.st_size == then.st_size
        && (now.st_mtime, now.st_mtime_nsec) == (then.st_mtime, then.st_mtime_nsec)
        // Removing one hard link changes the others' status time.
        && (then.st_nlink > 1
            || (now.st_ctime, now.st_ctime_nsec) == (then.st_ctime, then.st_ctime_nsec))
}

/// Removes from `dir` exactly the entries in `copied`, each only while it
/// is as it was copied.
fn remove_copied(dir: &OwnedFd, copied: &[Copied], path: &Path, job: &mut Job) {
    let fd = dir.as_raw_fd();
    for c in copied {
        if job.cancel.is_cancelled() {
            return;
        }
        let shown = path.join(&c.name);
        let failed = job.report.failed.len();
        let res = match &c.children {
            Some(children) => sys::open_child_same_mount(fd, &c.name).and_then(|sub| {
                same(&sub, sys::ident_of(&c.st))?;
                remove_copied(&sub, children, &shown, job);
                if job.cancel.is_cancelled() {
                    return Ok(());
                }
                match sys::remove_at(fd, &c.name, true) {
                    // Explained by what was kept inside.
                    Err(_) if job.report.failed.len() > failed => Ok(()),
                    other => other,
                }
            }),
            None => match sys::lstat_at(fd, &c.name) {
                Ok(Some(now)) if unchanged(&now, &c.st) => sys::remove_at(fd, &c.name, false),
                Ok(Some(_)) => Err(other("changed since it was copied, kept")),
                Ok(None) => Ok(()),
                Err(e) => Err(e),
            },
        };
        if let Err(e) = res {
            job.report.failed.push((shown, e));
        }
    }
}

/// Copies the logged content of the directory into `dest` and the levels
/// `below` it (created as needed; links are followed in `dest` only).
pub(super) fn mirror(
    tree: &Tree,
    op: &DirOp,
    dest: &Path,
    below: &[OsString],
    replace: Conflict,
    job: &mut Job,
) -> io::Result<()> {
    let path = tree.path(op.dir);
    let src = open_dir(tree, op.dir)?;
    same(&src, op.ident)?;
    if !tree.is_logged(op.dir) {
        return Err(other("the directory is not logged"));
    }
    let mut dirs = HashSet::new();
    let mut source = HashSet::new();
    let mut stack = vec![op.dir];
    while let Some(d) = stack.pop() {
        let p = tree.path(d);
        if let Ok(m) = fs::symlink_metadata(&p) {
            dirs.insert((m.dev(), m.ino()));
        }
        for f in tree.files(d) {
            if let Ok(m) = fs::symlink_metadata(p.join(&f.name)) {
                source.insert((m.dev(), m.ino()));
            }
        }
        stack.extend(tree.children(d).iter().filter(|c| tree.is_logged(**c)));
    }
    let mut target = dest.to_path_buf();
    target.extend(below);
    // Nothing may be created inside the source, not even a directory.
    if lies_within(&dirs, &target)? {
        return Err(inside());
    }
    check_new_levels(dest)?;
    let made_dest = fs::metadata(dest).is_err();
    fs::create_dir_all(dest)?;
    let mut to = sys::open_path(dest)?;
    let mut made = made_dest;
    for name in below {
        made = sys::mkdir_at(to.as_raw_fd(), name, 0o777)?;
        to = sys::open_child(to.as_raw_fd(), name)?;
        if dirs.contains(&sys::ident(&to)?) {
            return Err(inside());
        }
    }
    let st = sys::fstat(src.as_raw_fd())?;
    source.extend(&dirs);
    let mut walk = Walk {
        dest_dirs: HashSet::from([sys::ident(&to)?]),
        job,
        tree: Some(tree),
        replace: Some(replace),
        source,
        written: HashSet::new(),
        complete: true,
    };
    walk.content(&src, &to, &path, Some(op.dir), 0);
    if made {
        sys::copy_attributes(to.as_raw_fd(), &st);
    }
    Ok(())
}
