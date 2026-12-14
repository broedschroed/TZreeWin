// SPDX-License-Identifier: GPL-3.0-or-later

//! Directory window (manual 1.1): the tree with `├ └ │ ─` branch
//! characters and the highlighted current directory.

use tzw_core::keys::Window;
use tzw_core::tree::{DirId, Tree};

use super::Renderer;
use crate::grid::{display_name, keep_start};

impl Renderer<'_> {
    pub(super) fn dir_window(&mut self) {
        let app = self.app;
        let tree = app.tree();
        let h = self.lay.dir_h;
        let cur = self.pane.dir;
        // The drive this side shows.
        let top = if (cur.0 as usize) < tree.dir_count() {
            tree.top_of(cur)
        } else {
            tree.root()
        };
        // Two walks over the directories in display order, without building
        // the whole row list: position and count, then the visible slice.
        let (mut row, mut len) = (0, 0);
        walk_dirs(tree, top, |i, d| {
            if d == cur {
                row = i;
            }
            len += 1;
            true
        });
        let scroll = self.scroll_for(len, row, h);
        let mut dirs = Vec::with_capacity(h);
        walk_dirs(tree, top, |i, d| {
            if i >= scroll {
                dirs.push(d);
            }
            i + 1 < scroll + h
        });
        let active = self.active && matches!(self.pane.window, Window::Dir);
        let x0 = self.lay.x0;

        for (i, &d) in dirs.iter().enumerate() {
            let r = self.lay.top + i;
            let x = x0 + 2;
            // Column 1 holds the logged-state symbol (1.1); a mount point
            // is a door to a drive of its own.
            let collapsed = tree.is_collapsed(d) && tree.visible_children(d).next().is_some();
            let mark = if tree.is_door(d) {
                Some(DOOR)
            } else if collapsed {
                Some(if tree.is_logged(d) { '·' } else { ':' })
            } else {
                (!tree.is_logged(d)).then_some('+')
            };
            if let Some(mark) = mark {
                self.g.put(r, x0 + 1, mark, self.pal.directory);
            }
            let w = self.lay.left_w - 1;
            let prefix = branch_prefix(tree, d, |p| tree.shown_children(p).next_back());
            let used = self.g.put_str(r, x, w, &prefix, self.pal.directory);
            let name = if tree.parent(d).is_none() {
                super::shown_path(tree, &tree.path(d))
            } else {
                display_name(tree.dir_name(d))
            };
            let name = keep_start(&name, w - used);
            let style = if active && d == cur {
                self.pal.highlight
            } else {
                self.pal.list
            };
            self.g.put_str(r, x + used, w - used, &name, style);
            if !self.active && d == cur {
                // Inactive side of a split: pointer in the log column (1.8).
                self.g.put(r, x0 + 1, '►', self.pal.highlight);
            }
        }

        let label = format!("{}/{}", row + 1, len);
        self.border_label(2, &label);
        self.left_separator(self.lay.sep);
        let spw = self.sort_label(false);
        self.border_label(self.lay.sep, &spw);
    }
}

/// The mark of a mount point in the logged-state column.
pub(super) const DOOR: char = '»';

/// Calls `f(row, dir)` for the directories in display order (depth first,
/// children in tree order, nothing below a collapsed one, as
/// [`tzw_core::app::App::dir_rows`]) until `f`
/// returns false.
fn walk_dirs(tree: &Tree, top: DirId, mut f: impl FnMut(usize, DirId) -> bool) {
    let mut stack = vec![top];
    let mut i = 0;
    while let Some(d) = stack.pop() {
        if !f(i, d) {
            return;
        }
        i += 1;
        stack.extend(tree.shown_children(d).rev());
    }
}

/// Branch characters in front of a directory name: `│  ` or three spaces
/// per ancestor level below the root, then `├──` or `└──` (last child, as
/// `last_child` of its parent says).
pub(super) fn branch_prefix(
    tree: &Tree,
    d: DirId,
    last_child: impl Fn(DirId) -> Option<DirId>,
) -> String {
    let mut chain = Vec::new();
    let mut cur = d;
    while let Some(p) = tree.parent(cur) {
        chain.push((cur, p));
        cur = p;
    }
    let is_last = |(c, p): (DirId, DirId)| last_child(p) == Some(c);
    let mut out = String::new();
    for (i, &link) in chain.iter().enumerate().rev() {
        out.push_str(match (i == 0, is_last(link)) {
            (false, false) => "│  ",
            (false, true) => "   ",
            (true, false) => "├──",
            (true, true) => "└──",
        });
    }
    out
}
