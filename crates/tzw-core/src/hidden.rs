// SPDX-License-Identifier: GPL-3.0-or-later

//! Hidden files and directories: names that start with `.`. Not showing them
//! is a property of the view: the tree always holds everything that was
//! logged, so switching reads nothing and keeps every tag. Lists, counts,
//! tag commands and the commands working on listed files use the `shows_*` /
//! `visible_*` functions here; directory operations (prune, graft, mirror,
//! rename) work on all of it.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use crate::tree::{DirId, FileEntry, Tree};

/// True for the name of a hidden file or directory.
pub fn is_hidden_name(name: &OsStr) -> bool {
    name.as_bytes().first() == Some(&b'.')
}

impl Tree {
    /// True if `e` is listed. (Files of a directory that is itself not
    /// shown are not listed either, see [`Tree::visible_children`].)
    pub fn shows_file(&self, e: &FileEntry) -> bool {
        self.show_hidden() || !is_hidden_name(&e.name)
    }

    /// The child directories shown, sorted by name.
    pub fn visible_children(&self, d: DirId) -> impl DoubleEndedIterator<Item = DirId> + '_ {
        let all = self.show_hidden();
        self.children(d)
            .iter()
            .copied()
            .filter(move |&c| all || !is_hidden_name(self.dir_name(c)))
    }

    /// The shown directories in display order ([`Tree::attached_dirs`]
    /// without hidden branches).
    pub fn visible_dirs(&self) -> Vec<DirId> {
        let mut out = Vec::with_capacity(self.dir_count());
        let mut stack = vec![self.root()];
        while let Some(d) = stack.pop() {
            out.push(d);
            stack.extend(self.visible_children(d).rev());
        }
        out
    }

    /// True if `d` or a directory between it and the root has a hidden
    /// name, whatever the setting. The root itself does not count: it is
    /// where the tree starts.
    pub fn in_hidden_branch(&self, d: DirId) -> bool {
        let mut cur = d;
        while let Some(p) = self.parent(cur) {
            if is_hidden_name(self.dir_name(cur)) {
                return true;
            }
            cur = p;
        }
        false
    }

    /// The nearest directory at or above `d` that is in the tree and shown.
    pub fn nearest_visible(&self, d: DirId) -> DirId {
        let mut d = self.nearest_attached(d);
        if !self.show_hidden() {
            while self.in_hidden_branch(d) {
                d = self.parent(d).unwrap_or_else(|| self.root());
            }
        }
        d
    }
}
