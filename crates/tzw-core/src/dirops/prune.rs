// SPDX-License-Identifier: GPL-3.0-or-later

//! Prune: removes a directory with everything in it, descriptor by
//! descriptor, never following a link and never entering another mounted
//! file system.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;

use super::{open_parent, protected, protected_ident, sys, DirOp, Job};
use crate::tree::Tree;

/// Deepest nesting a walk follows (one descriptor and stack frame a level).
pub(super) const MAX_DEPTH: usize = 256;

pub(super) fn too_deep() -> io::Error {
    io::Error::other("nested too deeply, left alone")
}

pub(super) fn prune(tree: &Tree, op: &DirOp, home: Option<&Path>, job: &mut Job) -> io::Result<()> {
    let path = tree.path(op.dir);
    if let Some(why) = protected(&path, home).or_else(|| protected_ident(op.ident, home)) {
        return Err(io::Error::other(format!("{why} is never pruned")));
    }
    let parent = open_parent(tree, op)?;
    let dir = sys::open_child_same_mount(parent.as_raw_fd(), &op.name)?;
    super::same(&dir, op.ident)?;
    let failed = job.report.failed.len();
    empty(&dir, &path, 0, job)?;
    if job.cancel.is_cancelled() {
        return Ok(());
    }
    match sys::remove_at(parent.as_raw_fd(), &op.name, true) {
        Ok(()) => job.done(path),
        // Already explained by what could not be removed inside.
        Err(_) if job.report.failed.len() > failed => {}
        Err(e) => return Err(e),
    }
    Ok(())
}

/// Removes the content of the open directory `dir`. Errors of single
/// entries go to the report; `Err` if the directory cannot be read.
fn empty(dir: &OwnedFd, path: &Path, depth: usize, job: &mut Job) -> io::Result<()> {
    if depth >= MAX_DEPTH {
        return Err(too_deep());
    }
    let fd = dir.as_raw_fd();
    for name in sys::list(fd)? {
        if job.cancel.is_cancelled() {
            break;
        }
        let child = path.join(&name);
        let res = match sys::lstat_at(fd, &name) {
            Ok(None) => continue,
            Ok(Some(st)) if sys::is_dir(&st) => {
                job.env.entering(&child);
                let failed = job.report.failed.len();
                let res = sys::open_child_same_mount(fd, &name).and_then(|sub| {
                    // Only the directory that was just looked at.
                    super::same(&sub, sys::ident_of(&st))?;
                    empty(&sub, &child, depth + 1, job)
                });
                match res {
                    Ok(()) if job.cancel.is_cancelled() => break,
                    Ok(()) => match sys::remove_at(fd, &name, true) {
                        Err(_) if job.report.failed.len() > failed => continue,
                        other => other,
                    },
                    Err(e) => Err(e),
                }
            }
            // A link is removed as a link.
            Ok(Some(_)) => sys::remove_at(fd, &name, false),
            Err(e) => Err(e),
        };
        match res {
            Ok(()) => job.done(child),
            Err(e) => job.report.failed.push((child, e)),
        }
    }
    Ok(())
}
