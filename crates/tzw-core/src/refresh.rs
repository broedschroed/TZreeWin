// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading logged directories again (F3, Shift-F3), keeping the tags of the
//! files that are still there. Nothing on disk is changed, and no symbolic
//! link is followed below the root of the tree.

use std::io;

use crate::ops::{OpProgress, OpReport, Phase};
use crate::tree::{relog_keep_tags, CancelToken, DirId, Tree};

/// The branch a Directory Window refresh reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Branch {
    pub dir: DirId,
    /// Shift-F3: only the directory and its subdirectories.
    pub next_level_only: bool,
}

/// What to read again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefreshPlan {
    /// The logged part of this branch; new subdirectories appear unlogged,
    /// vanished ones leave the tree.
    pub branches: Vec<Branch>,
    /// One level of these (logged) directories: their files, and new and
    /// vanished subdirectories.
    pub levels: Vec<DirId>,
    /// Only the files of these (logged) directories; no subdirectory is
    /// added or removed.
    pub files: Vec<DirId>,
}

/// Runs the plan. `done` counts the directories read; what could not be
/// read is in `failed`. A cancelled run stops between two directories.
pub fn run(
    tree: &mut Tree,
    plan: &RefreshPlan,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    let mut run = Run {
        report: OpReport::default(),
        read: Vec::new(),
        errors: tree.errors().len(),
        cancel,
        progress,
    };
    for &b in &plan.branches {
        run.branch(tree, b);
    }
    for &d in &plan.levels {
        if cancel.is_cancelled() {
            break;
        }
        if tree.is_attached(d) && tree.is_logged(d) {
            run.level(tree, d);
        }
    }
    for &d in &plan.files {
        if cancel.is_cancelled() {
            break;
        }
        if tree.is_attached(d) && tree.is_logged(d) && !run.read.contains(&d) {
            tree.reread_files(d);
            run.done(tree, d);
        }
    }
    run.report
}

/// The result line.
pub(crate) fn summary(report: &OpReport, cancelled: bool) -> String {
    let mut s = if cancelled {
        "Refresh aborted".to_string()
    } else {
        "Refreshed".to_string()
    };
    if let Some((p, e)) = report.failed.first() {
        s.push_str(&format!(
            ", {} could not be read - {}: {e}",
            report.failed.len(),
            p.display()
        ));
    }
    s
}

struct Run<'a> {
    report: OpReport,
    read: Vec<DirId>,
    /// Entries of [`Tree::errors`] already looked at.
    errors: usize,
    cancel: &'a CancelToken,
    progress: &'a mut dyn FnMut(OpProgress),
}

impl Run<'_> {
    fn done(&mut self, tree: &Tree, d: DirId) {
        self.read.push(d);
        for (path, e) in &tree.errors()[self.errors..] {
            self.report
                .failed
                .push((path.clone(), io::Error::new(e.kind(), e.to_string())));
        }
        self.errors = tree.errors().len();
        self.report.done += 1;
        (self.progress)(OpProgress {
            done: self.report.done,
            total: 0,
            path: tree.path(d),
            phase: Phase::End { untag: false },
        });
    }

    /// Reads one level of `d`, once.
    fn level(&mut self, tree: &mut Tree, d: DirId) {
        if !self.read.contains(&d) && tree.is_real_dir(d) {
            relog_keep_tags(tree, d, false);
            self.done(tree, d);
        }
    }

    fn branch(&mut self, tree: &mut Tree, b: Branch) {
        let mut top = b.dir;
        while !tree.is_real_dir(top) {
            match tree.parent(top) {
                Some(p) => top = p,
                None => break,
            }
        }
        if top != b.dir {
            // The directory is gone: reading the nearest one still there
            // takes it out of the tree.
            relog_keep_tags(tree, top, false);
            self.done(tree, top);
            return;
        }
        let depth = if b.next_level_only { 1 } else { usize::MAX };
        let mut stack = vec![(b.dir, 0)];
        while let Some((d, level)) = stack.pop() {
            if self.cancel.is_cancelled() {
                return;
            }
            if tree.is_logged(d) {
                self.level(tree, d);
            }
            if level < depth {
                stack.extend(tree.children(d).iter().rev().map(|&c| (c, level + 1)));
            }
        }
    }
}
