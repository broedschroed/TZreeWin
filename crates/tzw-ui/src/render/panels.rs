// SPDX-License-Identifier: GPL-3.0-or-later

//! Right-hand boxes: FILE filter box (1.4), DISK spec box (1.5) and the
//! statistics panel (1.6.1).

use tzw_core::attrs::mode_string;
use tzw_core::keys::Window;
use tzw_core::view::WindowKind;

use super::filewin::{group_digits, size_text};
use super::Renderer;
use crate::grid::{display_name, keep_start, str_width, Style};

impl Renderer<'_> {
    pub(super) fn boxes(&mut self) {
        let top = self.lay.top;
        let x = self.lay.right_x;
        let w = self.lay.right_w;
        let title = self.pal.title;

        // FILE filter box; a cut filter ends in `→` (1.4).
        let pane = self.pane;
        let filter_style = if pane.filter.is_default() {
            self.normal()
        } else {
            self.pal.filter_active
        };
        let used = self.g.put_str(top, x, w, " FILE  ", title);
        // "Aa": the filter tells capital and small letters apart.
        let text = if pane.filter.case_sensitive() {
            format!("Aa {}", pane.filter_text)
        } else {
            pane.filter_text.clone()
        };
        let spec = keep_start(&text, w - used - 1);
        self.g.put_str(top, x + used, w - used, &spec, filter_style);
        self.right_separator(top + 1);

        // DISK spec box: name of the current drive's top and the free space.
        let tree = self.app.tree();
        let drive = tree.root();
        let root = (tree.mounts().address_of(&tree.path(drive)))
            .unwrap_or_else(|| display_name(tree.dir_name(drive)));
        let used = self.g.put_str(top + 2, x, w, " DISK  ", title);
        let root = keep_start(&root, w - used - 1);
        self.g
            .put_str(top + 2, x + used, w - used, &root, self.normal());
        let free = self.ctx.disk_free.map(|b| size_text(b, w - 8));
        self.line(top + 3, "  Free", free.as_deref().unwrap_or("?"));
        self.right_separator(top + 4);

        self.statistics(top + 5);
    }

    /// Statistics panel from row `r` to the bottom border.
    fn statistics(&mut self, mut r: usize) {
        let app = self.app;
        let tree = app.tree();
        let pane = app.pane();
        let title = match *app.window() {
            Window::File(WindowKind::Normal) => "DIRECTORY Statistics",
            Window::File(WindowKind::Branch) => "BRANCH Statistics",
            Window::File(WindowKind::Showall) => "SHOWALL Statistics",
            Window::File(WindowKind::Global) => "GLOBAL Statistics",
            _ => "DISK Statistics",
        };
        let (total, matching) = self.stats;
        let end = self.lay.bottom;
        let x = self.lay.right_x;
        let w = self.lay.right_w;

        let mut rows: Vec<(String, Option<String>, Style)> = Vec::new();
        let head = self.pal.title;
        let match_style = if pane.filter.is_default() {
            head
        } else {
            self.pal.filter_active
        };
        let tag_style = if matching.tagged > 0 {
            self.pal.tag
        } else {
            head
        };
        rows.push((format!(" {title}"), None, head));
        for (name, files, bytes, style) in [
            ("Total", total.files, total.bytes, head),
            ("Matching", matching.files, matching.bytes, match_style),
            ("Tagged", matching.tagged, matching.tagged_bytes, tag_style),
        ] {
            rows.push((format!(" {name}"), None, style));
            rows.push((
                "  Files".into(),
                Some(group_digits(files as u64)),
                self.normal(),
            ));
            rows.push((
                "  Bytes".into(),
                Some(size_text(bytes, w - 8)),
                self.normal(),
            ));
        }
        // Current directory with the size of its files, or current file.
        let cur_dir = self.pane.dir;
        let (name, bytes, mode) = match self
            .current_file()
            .and_then(|f| tree.files(f.dir).get(f.idx))
        {
            Some(e) => (display_name(&e.name), e.size, e.mode),
            None => {
                let name = if tree.parent(cur_dir).is_none() {
                    super::shown_path(tree, &tree.path(cur_dir))
                } else {
                    display_name(tree.dir_name(cur_dir))
                };
                let shown = tree.files(cur_dir).iter().filter(|e| tree.shows_file(e));
                (name, shown.map(|e| e.size).sum(), tree.dir_mode(cur_dir))
            }
        };
        // The attributes share the heading line: the panel has no line to
        // spare at the smallest size.
        let attributes = if mode == 0 {
            String::new()
        } else {
            mode_string(mode)
        };
        rows.push((format!(" Current  {attributes}"), None, head));
        rows.push((
            format!("  {}", keep_start(&name, w - 3)),
            None,
            self.normal(),
        ));
        rows.push((
            "  Bytes".into(),
            Some(size_text(bytes, w - 8)),
            self.normal(),
        ));

        for (label, value, style) in rows {
            if r >= end {
                break;
            }
            match value {
                Some(v) => self.line(r, &label, &v),
                None => {
                    self.g.put_str(r, x, w, &label, style);
                }
            }
            r += 1;
        }
    }

    /// `label` on the left, `value` right-aligned (one blank column before
    /// the border); the label gives way to a long value.
    fn line(&mut self, r: usize, label: &str, value: &str) {
        let x = self.lay.right_x;
        let w = self.lay.right_w;
        let vw = str_width(value).min(w - 1);
        let lw = str_width(label);
        if lw + 1 + vw < w {
            self.g.put_str(r, x, lw, label, self.normal());
        }
        self.g.put_str(r, x + w - 1 - vw, vw, value, self.normal());
    }
}
