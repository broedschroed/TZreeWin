// SPDX-License-Identifier: GPL-3.0-or-later

//! Right-hand boxes: FILE filter box (1.4), DISK spec box (1.5) and the
//! statistics panel (1.6.1).

use tzw_core::attrs::mode_string;
use tzw_core::keys::Window;
use tzw_core::view::WindowKind;

use super::filewin::{group_digits, size_text};
use super::Renderer;
use crate::grid::{char_width, display_name, keep_start, str_width, Style};

/// Rows the statistics panel fills from its first row (heading, three
/// groups of three, the current file or directory).
const STATISTICS_ROWS: usize = 13;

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
        let archive = self.app.in_archive();
        let used = self.g.put_str(
            top + 2,
            x,
            w,
            if archive { " ARCHIVE  " } else { " DISK  " },
            title,
        );
        let root = keep_start(&root, w - used - 1);
        self.g
            .put_str(top + 2, x + used, w - used, &root, self.normal());
        if let Some(format) = self.app.archive_format().filter(|_| archive) {
            self.line(top + 3, "  Format", &format.to_string());
        } else {
            let free = self.ctx.disk_free.map(|b| size_text(b, w - 8));
            self.line(top + 3, "  Free", free.as_deref().unwrap_or("?"));
        }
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
            _ if app.in_archive() => "ARCHIVE Statistics",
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

        debug_assert_eq!(rows.len(), STATISTICS_ROWS);
        let message = self.panel_message();
        // The message keeps the bottom rows and a separator above them.
        let end = end - message.as_ref().map_or(0, |m| m.len() + 1);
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
        if let Some(lines) = message {
            self.right_separator(end);
            for (i, line) in lines.iter().enumerate() {
                self.g
                    .put_str(end + 1 + i, x + 1, w - 2, line, self.pal.error);
            }
        }
    }

    /// The status message as lines for the bottom of the statistics panel,
    /// or `None` when there is none or it does not fit there (no panel,
    /// a Split Screen, too few spare rows): it then takes the first menu
    /// line as before.
    pub(super) fn panel_message(&self) -> Option<Vec<String>> {
        let msg = self.app.message()?;
        let w = self.lay.right_w;
        if w < 10 || self.app.inactive_pane().is_some() {
            return None;
        }
        let spare = self
            .lay
            .bottom
            .saturating_sub(self.lay.top + 5 + STATISTICS_ROWS);
        let lines = wrap(msg, w - 2);
        // A separator row above the lines.
        (!lines.is_empty() && lines.len() < spare).then_some(lines)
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

/// `text` broken into lines of at most `width` columns: at blanks, and
/// inside a word that is longer than a line.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    let push = |line: &mut String, used: &mut usize, lines: &mut Vec<String>| {
        if !line.is_empty() {
            lines.push(std::mem::take(line));
        }
        *used = 0;
    };
    for word in text.split_whitespace() {
        let w = str_width(word);
        if used > 0 && used + 1 + w > width {
            push(&mut line, &mut used, &mut lines);
        }
        if w > width {
            // Inside the word, at the column limit.
            for c in word.chars() {
                let cw = char_width(c);
                if used + cw > width {
                    push(&mut line, &mut used, &mut lines);
                }
                line.push(c);
                used += cw;
            }
            continue;
        }
        if used > 0 {
            line.push(' ');
            used += 1;
        }
        line.push_str(word);
        used += w;
    }
    push(&mut line, &mut used, &mut lines);
    lines
}
