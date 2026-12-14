// SPDX-License-Identifier: GPL-3.0-or-later

//! The Extended Statistics window (`/`, `?`): the drive on the left, its
//! files on the right, over everything between the title and bottom lines.

use tzw_core::app::DriveStats;

use super::filewin::{group_digits, size_text};
use super::Renderer;
use crate::grid::{keep_end, keep_start, str_width};

/// Width of a label with its value right-aligned behind it.
const FIGURE_W: usize = 34;
/// Room for the value itself.
const VALUE_W: usize = 19;
/// Shown for what is not known.
const UNKNOWN: &str = "-";

impl Renderer<'_> {
    pub(super) fn draw_statistics(&mut self, s: DriveStats) {
        self.title_line();
        let cols = self.lay.cols;
        let bottom = self.lay.bottom;
        // The column between the two halves.
        let mid = cols / 2 - 1;

        let border = self.pal.border;
        self.g.put(1, 0, '┌', border);
        self.g.fill(1, 1, cols - 2, '─', border);
        self.g.put(1, cols - 1, '┐', border);
        self.g.put(1, 2, '┤', border);
        let used = self.g.put_str(1, 3, 10, "Statistics", self.pal.title);
        self.g.put(1, 3 + used, '├', border);
        for r in 2..bottom {
            self.g.put(r, 0, '│', border);
            self.g.put(r, mid, '│', border);
            self.g.put(r, cols - 1, '│', border);
        }
        self.g.put(bottom, 0, '└', border);
        self.g.fill(bottom, 1, cols - 2, '─', border);
        self.g.put(1, mid, '┬', border);
        self.g.put(bottom, mid, '┴', border);
        self.g.put(bottom, cols - 1, '┘', border);

        self.drive_figures(s, 2, mid - 3);
        self.file_figures(s, mid + 2, cols - mid - 4);
        if !self.app.tree().show_hidden() {
            self.hidden_label();
        }
        let hint = "Esc/Enter close   <> drive";
        self.text(self.lay.rows - 1, self.app.message().unwrap_or(hint));
    }

    /// The left half, in the `w` columns from `x`.
    fn drive_figures(&mut self, s: DriveStats, x: usize, w: usize) {
        let tree = self.app.tree();
        let mounts = tree.mounts();
        let path = tree.path(s.drive);
        let fstype = mounts.fstype_of(&path).unwrap_or(UNKNOWN);
        let point = mounts
            .innermost(&path)
            .map_or_else(|| UNKNOWN.into(), |m| super::shown_path(tree, m));
        let size = |b: Option<u64>| b.map_or_else(|| UNKNOWN.into(), |b| size_text(b, VALUE_W));

        self.long_figure(3, x, w, "Path", &super::shown_path(tree, &path));
        self.figure(6, x, w, "File system", fstype);
        self.long_figure(7, x, w, "Mount point", &point);
        self.figure(10, x, w, "Size", &size(self.ctx.disk_size));
        self.figure(11, x, w, "Used", &size(self.ctx.disk_used));
        self.figure(12, x, w, "Free", &size(self.ctx.disk_free));
    }

    /// The right half, in the `w` columns from `x`.
    fn file_figures(&mut self, s: DriveStats, x: usize, w: usize) {
        let pane = self.app.pane();
        let style = if pane.filter.is_default() {
            self.normal()
        } else {
            self.pal.filter_active
        };
        let used = self.g.put_str(3, x, w, "Filter  ", self.normal());
        let case = if pane.filter.case_sensitive() {
            "Aa "
        } else {
            ""
        };
        let spec = keep_start(&format!("{case}{}", pane.filter_text), w - used);
        self.g.put_str(3, x + used, w - used, &spec, style);

        let count = |n: usize| group_digits(n as u64);
        let size = |b: u64| size_text(b, VALUE_W);
        let average = match s.shown.files {
            0 => UNKNOWN.into(),
            n => size(s.shown.bytes / n as u64),
        };
        let t = s.total;
        for (r, label, value) in [
            (5, "Total files", count(t.files)),
            (6, "Total bytes", size(t.bytes)),
            (7, "Matching files", count(s.matching.files)),
            (8, "Matching bytes", size(s.matching.bytes)),
            (9, "Tagged files", count(t.tagged)),
            (10, "Tagged bytes", size(t.tagged_bytes)),
            (12, "Logged directories", count(s.logged_dirs)),
            (13, "Displayed files", count(s.shown.files)),
            (14, "Average size", average),
        ] {
            self.figure(r, x, w, label, &value);
        }
    }

    /// `label` at `x`, `value` right-aligned behind it.
    fn figure(&mut self, r: usize, x: usize, w: usize, label: &str, value: &str) {
        let w = w.min(FIGURE_W);
        let used = self.g.put_str(r, x, w, label, self.normal());
        let room = w.saturating_sub(used + 1);
        let value = keep_end(value, room);
        let c = x + w - str_width(&value);
        self.g.put_str(r, c, room, &value, self.normal());
    }

    /// `label` in row `r` and a long `value` over the whole column below it.
    fn long_figure(&mut self, r: usize, x: usize, w: usize, label: &str, value: &str) {
        self.g.put_str(r, x, w, label, self.normal());
        let value = keep_end(value, w - 2);
        self.g.put_str(r + 1, x + 2, w - 2, &value, self.normal());
    }
}
