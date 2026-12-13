// SPDX-License-Identifier: GPL-3.0-or-later

//! The Browse Window (manual 1.9): the tree over the whole screen width in
//! inverted colors, with the input line below it.

use tzw_core::app::Browse;
use tzw_core::tree::DirId;

use super::dirwin::branch_prefix;
use super::Renderer;
use crate::grid::{display_name, keep_end, keep_start, str_width};

impl Renderer<'_> {
    pub(super) fn draw_browse(&mut self, b: &Browse) {
        self.title_line();
        let app = self.app;
        let tree = app.tree();
        let (cols, top, bottom) = (self.lay.cols, self.lay.top, self.lay.bottom);

        let path = super::shown_path(tree, &tree.path(b.dir));
        let w = cols - 2;
        self.g
            .put_str(1, 2, w, &keep_end(&path, w), self.pal.normal);

        // Inverted: the window in the bar's colors, the bar in the normal.
        let window = self.pal.highlight;
        let bar = self.pal.normal;
        let border = self.pal.border;
        self.g.put(2, 0, '┌', border);
        self.g.fill(2, 1, cols - 2, '─', border);
        self.g.put(2, cols - 1, '┐', border);
        self.g.put(2, 2, '┤', border);
        let used = self.g.put_str(2, 3, 8, "Browse", self.pal.title);
        self.g.put(2, 3 + used, '├', border);
        for r in top..bottom {
            self.g.put(r, 0, '│', border);
            self.g.fill(r, 1, cols - 2, ' ', window);
            self.g.put(r, cols - 1, '│', border);
        }
        self.g.put(bottom, 0, '└', border);
        self.g.fill(bottom, 1, cols - 2, '─', border);
        self.g.put(bottom, cols - 1, '┘', border);

        let rows = app.browse_rows();
        let h = bottom - top;
        let row = rows.iter().position(|&d| d == b.dir).unwrap_or(0);
        let mut scroll = b.scroll.min(rows.len().saturating_sub(h));
        if row < scroll {
            scroll = row;
        } else if row >= scroll + h {
            scroll = row + 1 - h;
        }
        for (i, &d) in rows.iter().enumerate().skip(scroll).take(h) {
            let r = top + i - scroll;
            let collapsed = app.browse_collapsed(d) && app.browse_last_child(d).is_some();
            if tree.is_door(d) {
                self.g.put(r, 1, super::dirwin::DOOR, window);
            } else if !tree.is_logged(d) || collapsed {
                self.g.put(r, 1, '+', window);
            }
            let prefix = branch_prefix(tree, d, |p: DirId| app.browse_last_child(p));
            let w = cols - 3;
            let used = self.g.put_str(r, 2, w, &prefix, window);
            let name = if tree.parent(d).is_none() {
                super::shown_path(tree, &tree.path(d))
            } else {
                display_name(tree.dir_name(d))
            };
            let name = keep_start(&name, w - used);
            let style = if d == b.dir { bar } else { window };
            self.g.put_str(r, 2 + used, w - used, &name, style);
        }

        let count = format!("{}/{}", row + 1, rows.len());
        let start = cols - 3 - str_width(&count);
        self.g.put(2, start, '┤', border);
        let used = self
            .g
            .put_str(2, start + 1, cols - start - 2, &count, self.pal.title);
        self.g.put(2, start + 1 + used, '├', border);
        if !app.browse_shows_hidden() {
            self.hidden_label();
        }
        self.browse_lines(&path);
    }

    /// The command's label with the highlighted directory, and the keys.
    fn browse_lines(&mut self, path: &str) {
        let (rows, cols) = (self.lay.rows, self.lay.cols);
        let label = self.app.input().map(|(l, _)| l).unwrap_or_default();
        let used = self
            .g
            .put_str(rows - 2, 0, cols / 2, &label, self.pal.title);
        let w = cols.saturating_sub(used + 1);
        // A message (logging, unreadable) takes the key line.
        self.g
            .put_str(rows - 2, used + 1, w, &keep_end(path, w), self.pal.normal);
        match self.app.message() {
            Some(m) => self.text(rows - 1, m),
            None => self.text(
                rows - 1,
                "Enter select  Esc back  F4 current  + expand  * all  - collapse  Bksp up  <> drive  L » drive",
            ),
        }
    }
}
