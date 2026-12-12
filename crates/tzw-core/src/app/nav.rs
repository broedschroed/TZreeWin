// SPDX-License-Identifier: GPL-3.0-or-later

//! Highlight movement in the directory and file windows (manual 1.3.2) and
//! the spell search jumps (1.3.4, Active mode disabled).

use super::{beep, redraw, App, Effect};
use crate::keys::Window;
use crate::tree::DirId;
use crate::view::WindowKind;

impl App {
    /// Row of the current directory in [`App::dir_rows`].
    pub(super) fn dir_row(&self) -> usize {
        self.dir_rows()
            .iter()
            .position(|d| *d == self.pane.dir)
            .unwrap_or(0)
    }

    fn in_files(&self) -> bool {
        matches!(self.pane.window, Window::File(_))
    }

    /// Length of and position in the active list.
    pub(super) fn active(&self) -> (usize, usize) {
        if self.in_files() {
            (self.pane.files.len(), self.pane.file_row)
        } else {
            (self.tree.dir_count(), self.dir_row())
        }
    }

    /// Highlights row `row` (clamped) of the active list.
    pub(super) fn set_row(&mut self, row: usize) {
        if self.in_files() {
            self.pane.file_row = row.min(self.pane.files.len().saturating_sub(1));
            self.ensure_visible();
        } else {
            let rows = self.dir_rows();
            let d = rows[row.min(rows.len() - 1)];
            self.set_dir(d);
        }
    }

    /// Makes `d` the current directory and recomputes the file list.
    pub(super) fn set_dir(&mut self, d: DirId) {
        if self.pane.dir != d {
            self.pane.dir = d;
            self.pane.file_row = 0;
            self.pane.files.clear();
        }
        self.refresh();
    }

    /// Adjusts the scroll offset so the highlight is visible.
    pub(super) fn ensure_visible(&mut self) {
        let (len, row) = self.active();
        let page = self.page_rows;
        let max_scroll = len.saturating_sub(page);
        let mut s = self.pane.scroll.min(max_scroll);
        if row < s {
            s = row;
        } else if row >= s + page {
            s = row + 1 - page;
        }
        self.pane.scroll = s;
    }

    pub(super) fn move_by(&mut self, delta: isize) -> Vec<Effect> {
        let (len, row) = self.active();
        if len == 0 {
            return Vec::new();
        }
        let target = row.saturating_add_signed(delta).min(len - 1);
        if target == row {
            return Vec::new();
        }
        self.set_row(target);
        redraw()
    }

    pub(super) fn move_to(&mut self, row: usize) -> Vec<Effect> {
        let (len, cur) = self.active();
        if len == 0 {
            return Vec::new();
        }
        let target = row.min(len - 1);
        if target == cur {
            return Vec::new();
        }
        self.set_row(target);
        redraw()
    }

    /// PgDn: highlight to the bottom of the window, or one page further if
    /// it is already there.
    pub(super) fn page_down(&mut self) -> Vec<Effect> {
        let (len, row) = self.active();
        if len == 0 {
            return Vec::new();
        }
        let bottom = (self.pane.scroll + self.page_rows - 1).min(len - 1);
        let target = if row < bottom {
            bottom
        } else {
            row + self.page_rows
        };
        self.move_to(target)
    }

    /// PgUp: highlight to the top of the window, or one page further up.
    pub(super) fn page_up(&mut self) -> Vec<Effect> {
        let (len, row) = self.active();
        if len == 0 {
            return Vec::new();
        }
        let top = self.pane.scroll;
        let target = if row > top {
            top
        } else {
            row.saturating_sub(self.page_rows)
        };
        self.move_to(target)
    }

    /// File window Left/Right: scroll a page, keeping the highlight on the
    /// same screen row where possible.
    pub(super) fn scroll_page(&mut self, down: bool) -> Vec<Effect> {
        let (len, row) = self.active();
        if len == 0 {
            return Vec::new();
        }
        let page = self.page_rows;
        let max_scroll = len.saturating_sub(page);
        let (target, scroll) = if down {
            (
                (row + page).min(len - 1),
                (self.pane.scroll + page).min(max_scroll),
            )
        } else {
            (
                row.saturating_sub(page),
                self.pane.scroll.saturating_sub(page),
            )
        };
        if target == row {
            return Vec::new();
        }
        self.pane.scroll = scroll;
        self.set_row(target);
        redraw()
    }

    /// Directory window Left: parent directory.
    pub(super) fn dir_parent(&mut self) -> Vec<Effect> {
        match self.tree.parent(self.pane.dir) {
            Some(p) => {
                self.set_dir(p);
                redraw()
            }
            None => Vec::new(),
        }
    }

    /// The first-level directory containing `d` (the root for the root).
    fn first_level(&self, mut d: DirId) -> DirId {
        while let Some(p) = self.tree.parent(d) {
            if p == self.tree.root() {
                return d;
            }
            d = p;
        }
        d
    }

    /// Directory window Right: next directory down within the current
    /// first-level branch (from the root: its first child).
    pub(super) fn dir_down(&mut self) -> Vec<Effect> {
        let rows = self.dir_rows();
        let row = self.dir_row();
        let Some(&next) = rows.get(row + 1) else {
            return Vec::new();
        };
        let cur = self.pane.dir;
        if cur == self.tree.root() || self.first_level(next) == self.first_level(cur) {
            self.set_dir(next);
            redraw()
        } else {
            Vec::new()
        }
    }

    fn siblings(&self, d: DirId) -> Option<(&[DirId], usize)> {
        let p = self.tree.parent(d)?;
        let sibs = self.tree.children(p);
        let i = sibs.iter().position(|c| *c == d)?;
        Some((sibs, i))
    }

    /// Next / previous sibling of `d`, if any.
    pub(super) fn sibling_of(&self, d: DirId, next: bool) -> Option<DirId> {
        let (sibs, i) = self.siblings(d)?;
        if next {
            sibs.get(i + 1).copied()
        } else {
            i.checked_sub(1).map(|j| sibs[j])
        }
    }

    /// Tab / Shift-Tab in the directory window.
    pub(super) fn sibling(&mut self, next: bool) -> Vec<Effect> {
        match self.sibling_of(self.pane.dir, next) {
            Some(s) => {
                self.set_dir(s);
                redraw()
            }
            None => Vec::new(),
        }
    }

    /// Ctrl-Home / Ctrl-End in the directory window.
    pub(super) fn sibling_edge(&mut self, first: bool) -> Vec<Effect> {
        let Some((sibs, _)) = self.siblings(self.pane.dir) else {
            return Vec::new();
        };
        let target = if first { sibs[0] } else { sibs[sibs.len() - 1] };
        if target == self.pane.dir {
            return Vec::new();
        }
        self.set_dir(target);
        redraw()
    }

    /// Backspace: parent directory; in a file window only from the Normal
    /// File Window, which then shows the parent's files.
    pub(super) fn backspace(&mut self) -> Vec<Effect> {
        match self.pane.window {
            Window::Dir | Window::File(WindowKind::Normal) => self.dir_parent(),
            _ => Vec::new(),
        }
    }

    /// Names of the active list's entries (lossy UTF-8).
    pub(super) fn active_names(&self) -> Vec<String> {
        if self.in_files() {
            self.pane
                .files
                .iter()
                .map(|r| {
                    self.tree
                        .files(r.dir)
                        .get(r.idx)
                        .map(|e| e.name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                })
                .collect()
        } else {
            self.dir_rows()
                .into_iter()
                .map(|d| self.tree.dir_name(d).to_string_lossy().into_owned())
                .collect()
        }
    }

    /// Shift-letter / digit: next entry (wrapping) whose name starts with
    /// `c`, compared case-insensitively.
    pub(super) fn spell_jump(&mut self, c: char) -> Vec<Effect> {
        let names = self.active_names();
        let (len, row) = self.active();
        let want: String = c.to_lowercase().collect();
        let hit = (1..=len)
            .map(|off| (row + off) % len)
            .find(|&i| names[i].to_lowercase().starts_with(&want));
        match hit {
            Some(i) if i == row => Vec::new(),
            Some(i) => {
                self.set_row(i);
                redraw()
            }
            None => beep(),
        }
    }
}
