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
        let dirs = app.dir_rows();
        let h = self.lay.dir_h;
        let cur = app.cursor();
        let row = dirs.iter().position(|&d| d == cur.dir).unwrap_or(0);
        let scroll = self.scroll_for(dirs.len(), row, h);
        let active = matches!(app.window(), Window::Dir);

        for (i, &d) in dirs.iter().enumerate().skip(scroll).take(h) {
            let r = self.lay.top + i - scroll;
            // Column 1 is reserved for the logged-state symbol (1.1); v1
            // has no unlogged directories, so it stays blank.
            let x = 2;
            let w = self.lay.left_w - 1;
            let prefix = branch_prefix(tree, d);
            let used = self.g.put_str(r, x, w, &prefix, self.pal.directory);
            let name = if d == tree.root() {
                display_name(tree.path(d).as_os_str())
            } else {
                display_name(tree.dir_name(d))
            };
            let name = keep_start(&name, w - used);
            let style = if active && d == cur.dir {
                self.pal.highlight
            } else {
                self.normal()
            };
            self.g.put_str(r, x + used, w - used, &name, style);
        }

        let label = format!("{}/{}", row + 1, dirs.len());
        self.border_label(2, &label);
        self.left_separator(self.lay.sep);
        let spw = self.sort_label(false);
        self.border_label(self.lay.sep, &spw);
    }
}

/// Branch characters in front of a directory name: `│  ` or three spaces
/// per ancestor level below the root, then `├──` or `└──` (last child).
fn branch_prefix(tree: &Tree, d: DirId) -> String {
    let mut chain = Vec::new();
    let mut cur = d;
    while let Some(p) = tree.parent(cur) {
        chain.push((cur, p));
        cur = p;
    }
    let is_last = |(c, p): (DirId, DirId)| tree.children(p).last() == Some(&c);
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
