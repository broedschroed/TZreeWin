// SPDX-License-Identifier: GPL-3.0-or-later

//! Small file window (1.2.1) and expanded file windows (1.2.2): one file
//! per row with the tag diamond (2.10), name, size, date and time, plus the
//! directory in the Branch, Showall and Global windows.

use std::time::SystemTime;

use tzw_core::app::AskMark;
use tzw_core::attrs::mode_string;
use tzw_core::filter::Date;
use tzw_core::tree::DirId;
use tzw_core::view::{split_extension, DisplayMode, FileRef, SortKey, WindowKind};

use super::Renderer;
use crate::grid::{display_name, keep_start, Style};

/// Width of the size column: bytes up to 9,999,999,999, larger sizes in
/// K/M/G/T units (see [`size_text`]).
const SIZE_W: usize = 13;
/// `YYYY-MM-DD HH:MM`.
const DATE_W: usize = 16;
/// `YYYY-MM-DD` (narrow windows).
const DAY_W: usize = 10;
/// Size column where the attributes leave little room (`1,023 K`).
const SMALL_SIZE_W: usize = 7;
/// `-rwxr-xr-x`.
const ATTR_W: usize = 10;

impl Renderer<'_> {
    /// Files of the current directory under the directory window; no
    /// highlight (the highlight stays in the directory window).
    pub(super) fn small_file_window(&mut self) {
        let top = self.lay.sep + 1;
        let h = self.lay.bottom - top;
        let files = &self.pane.files;
        if files.is_empty() {
            let tree = self.app.tree();
            let any = tree.files(self.pane.dir).iter().any(|e| tree.shows_file(e));
            self.no_files_message(top, any);
            return;
        }
        for (i, &f) in files.iter().take(h).enumerate() {
            self.file_row(top + i, f, false, false);
        }
    }

    /// Expanded file window over the whole left area.
    pub(super) fn file_window(&mut self, kind: WindowKind) {
        let top = self.lay.top;
        let h = self.lay.body_h();
        let files = &self.pane.files;
        // Clamped: a stale row must not point past a shrunk list.
        let row = self.pane.file_row.min(files.len().saturating_sub(1));
        let show_dir = kind != WindowKind::Normal;
        let scroll = self.scroll_for(files.len(), row, h);
        if files.is_empty() {
            let any = if self.active {
                self.stats.0.files > 0
            } else {
                // The inactive side has no cached statistics.
                !self.pane.filter.is_default()
                    || (kind == WindowKind::Normal
                        && self
                            .app
                            .tree()
                            .files(self.pane.dir)
                            .iter()
                            .any(|e| self.app.tree().shows_file(e)))
            };
            self.no_files_message(top, any);
        }
        for (i, &f) in files.iter().enumerate().skip(scroll).take(h) {
            self.file_row(top + i - scroll, f, show_dir, i == row);
        }
        let spw = self.sort_label(show_dir);
        self.border_label(2, &spw);
        // Outside Tags-Only the list is exactly the matching set, whose
        // tagged count is cached; a Tags-Only list may still hold files
        // untagged since the last refresh (1.7.1), so count those.
        let tagged = if !self.active {
            self.app.inactive_listed_tagged()
        } else if self.pane.tags_only || self.pane.compare_filter.is_some() {
            let tree = self.app.tree();
            files
                .iter()
                .filter(|r| {
                    tree.files(r.dir)
                        .get(r.idx)
                        .is_some_and(|e| tree.is_tagged(e))
                })
                .count()
        } else {
            self.stats.1.tagged
        };
        let pos = if files.is_empty() { 0 } else { row + 1 };
        let ord = if tagged > 0 {
            format!("{tagged} {pos}/{}", files.len())
        } else {
            format!("{pos}/{}", files.len())
        };
        self.border_label(self.lay.bottom, &ord);
    }

    /// "No files" or "No files match the filter" (1.2.1). `any` tells
    /// whether the window's scope has files at all.
    fn no_files_message(&mut self, r: usize, any: bool) {
        let msg = if self.pane.compare_filter.is_some() {
            tzw_core::app::NO_MATCH
        } else if any {
            "No files match the filter"
        } else {
            "No files"
        };
        let w = self.lay.left_w.saturating_sub(2);
        self.g
            .put_str(r, self.lay.x0 + 3, w, msg, self.pal.list_title);
    }

    /// The columns of a file line of width `w` behind the names.
    fn columns(&self, w: usize) -> Columns {
        // Blank and diamond in front, one blank behind.
        let room = |c: &Columns| w.saturating_sub(2 + c.tail());
        let columns = |attrs, size_w, date_w| Columns {
            attrs,
            size_w,
            date_w,
        };
        match self.pane.display {
            DisplayMode::LongName => columns(false, 0, 0),
            // The time of day is dropped if fewer than 16 columns would
            // remain for the names (narrow split sides).
            DisplayMode::Standard => {
                let full = columns(false, SIZE_W, DATE_W);
                if room(&full) >= 16 {
                    full
                } else {
                    columns(false, SIZE_W, DAY_W)
                }
            }
            // First the time of day goes, then the size gets narrower,
            // last the date goes too.
            DisplayMode::Attributes => {
                let full = columns(true, SIZE_W, DATE_W);
                if room(&full) >= 16 {
                    return full;
                }
                [
                    columns(true, SIZE_W, DAY_W),
                    columns(true, SMALL_SIZE_W, DAY_W),
                    columns(true, SIZE_W, 0),
                ]
                .into_iter()
                .find(|c| room(c) >= 12)
                .unwrap_or_else(|| columns(true, SMALL_SIZE_W, 0))
            }
        }
    }

    /// One file line at row `r`: blank, tag diamond, name, the columns of
    /// the display format, optionally the directory relative to the root. `current`: the
    /// highlighted file (highlight bar on the active side; on the inactive
    /// side of a split a highlighted `►`, or the highlighted tag diamond).
    fn file_row(&mut self, r: usize, f: FileRef, show_dir: bool, current: bool) {
        let tree = self.app.tree();
        if !self.dir_ok(f.dir) {
            return;
        }
        let Some(e) = tree.files(f.dir).get(f.idx) else {
            return; // stale reference after a relog, until the next refresh
        };
        let x = self.lay.x0 + 1;
        let w = self.lay.left_w;
        let tagged = self.is_tagged(f, tree.is_tagged(e));
        let tag_bg = self.pal.tag_bg.unwrap_or(self.pal.list.bg);
        // Answers so far to the per-file questions of Ctrl-D / F4 rename.
        let mark = self.app.ask_mark(f);
        let style = if current && self.active {
            self.pal.highlight
        } else if mark == Some(AskMark::Approved) {
            Style {
                fg: self.pal.error.fg,
                bg: self.pal.list.bg,
                bold: true,
            }
        } else if mark == Some(AskMark::Declined) {
            self.pal.list
        } else if tagged && self.pal.tagged_line {
            Style {
                bg: tag_bg,
                ..self.pal.tag
            }
        } else {
            self.pal.list
        };
        self.g.fill(r, x, w, ' ', style);
        let marker = current && !self.active;
        if tagged {
            let tag = if marker {
                self.pal.highlight
            } else {
                // On the highlight bar the mark stands on the bar.
                let bg = if (current && self.active) || mark.is_some() {
                    style.bg
                } else {
                    tag_bg
                };
                Style { bg, ..self.pal.tag }
            };
            self.g.put(r, x + 1, '◆', tag);
        } else if marker {
            self.g.put(r, x + 1, '►', self.pal.highlight);
        }
        // name [' ' dir] | [' ' attributes] | [' ' size] | [' ' date] | ' '
        let cols = self.columns(w);
        let text_w = w.saturating_sub(2 + cols.tail()).max(3);
        // Lists across directories say where a file is in every format; the
        // long name format leaves the name more of the line.
        let (name_w, dir_w) = if show_dir {
            let long = self.pane.display == DisplayMode::LongName;
            let n = if long { text_w * 3 / 4 } else { text_w * 3 / 5 }.max(1);
            (n, text_w - n - 1)
        } else {
            (text_w, 0)
        };
        let name = display_name(&e.name);
        let nx = x + 2;
        self.name_cells(r, nx, name_w, &name, style);
        let mut cx = nx + name_w;
        if dir_w > 0 {
            let rel = rel_dir(self, f.dir);
            self.g
                .put_str(r, cx + 1, dir_w, &keep_start(&rel, dir_w), style);
            cx += 1 + dir_w;
        }
        if cols.attrs {
            self.g
                .put_str(r, cx + 1, ATTR_W, &mode_string(e.mode), style);
            cx += 1 + ATTR_W;
        }
        if cols.size_w > 0 {
            let size = size_text(e.size, cols.size_w);
            let sx = cx + 1 + cols.size_w.saturating_sub(size.len());
            self.g.put_str(r, sx, cols.size_w, &size, style);
            cx += 1 + cols.size_w;
        }
        if cols.date_w > 0 {
            let date = format_time(e.mtime, self.ctx.utc_offset_secs);
            let date: String = date.chars().take(cols.date_w).collect();
            self.g.put_str(r, cx + 1, cols.date_w, &date, style);
        }
    }

    /// A file name in `w` cells at column `x`. With an extension column the
    /// extension starts in it, so that extensions stand under each other.
    fn name_cells(&mut self, r: usize, x: usize, w: usize, name: &str, style: Style) {
        // At least 4 cells and a blank stay for the name in front.
        let ext_w = self.app.ext_width().min(w.saturating_sub(5));
        let (stem, ext) = split_extension(name);
        if ext_w < 2 || ext.is_empty() {
            self.g.put_str(r, x, w, &keep_start(name, w), style);
            return;
        }
        let stem_w = w - ext_w - 1;
        self.g
            .put_str(r, x, stem_w, &keep_start(stem, stem_w), style);
        self.g
            .put_str(r, x + w - ext_w, ext_w, &keep_start(ext, ext_w), style);
    }

    /// The `SpW` indicator (1.0): sort letter (lower case ascending, upper
    /// case descending), `p` in path mode, `W` for written timestamps.
    pub(super) fn sort_label(&self, path_mode: bool) -> String {
        let sort = self.pane.sort;
        let c = match sort.key {
            SortKey::Name => 'n',
            SortKey::Extension => 'e',
            SortKey::Size => 's',
            SortKey::Date => 'd',
            SortKey::Attr => 'a',
            SortKey::Dir => 'p',
        };
        let c = if sort.ascending {
            c
        } else {
            c.to_ascii_uppercase()
        };
        format!("{c}{}W", if path_mode { 'p' } else { '-' })
    }
}

/// Widths of the columns behind the names of a file line.
struct Columns {
    attrs: bool,
    /// 0: no size column.
    size_w: usize,
    /// 0: no date column.
    date_w: usize,
}

impl Columns {
    /// Columns used behind the names, each with its blank, and the blank at
    /// the end of the line.
    fn tail(&self) -> usize {
        let with_blank = |w: usize| if w > 0 { w + 1 } else { 0 };
        with_blank(if self.attrs { ATTR_W } else { 0 })
            + with_blank(self.size_w)
            + with_blank(self.date_w)
            + 1
    }
}

/// Directory of a file relative to the top of its drive (`.` for the
/// top); the full path for a file of another drive than the one the side
/// shows (Global).
fn rel_dir(r: &Renderer<'_>, d: DirId) -> String {
    let tree = r.app.tree();
    let own = r.pane.dir;
    let top = tree.top_of(d);
    if (own.0 as usize) < tree.dir_count() && tree.top_of(own) != top {
        return super::shown_path(tree, &tree.path(d));
    }
    let root = tree.path(top);
    let p = tree.path(d);
    match p.strip_prefix(&root) {
        Ok(rel) if !rel.as_os_str().is_empty() => display_name(rel.as_os_str()),
        _ => ".".into(),
    }
}

/// `1234567` as `1,234,567`.
pub(super) fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Size in bytes with digit grouping if it fits `w` columns, otherwise in
/// the smallest binary unit that fits (`12,345 G`).
pub(super) fn size_text(n: u64, w: usize) -> String {
    let s = group_digits(n);
    if s.len() <= w {
        return s;
    }
    let mut v = n;
    for unit in ["K", "M", "G", "T", "P", "E"] {
        v /= 1024;
        let s = format!("{} {unit}", group_digits(v));
        if s.len() <= w {
            return s;
        }
    }
    s
}

/// `YYYY-MM-DD HH:MM` of `t` shifted by `offset` seconds.
fn format_time(t: SystemTime, offset: i64) -> String {
    let secs = match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX / 2),
        Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX / 2),
    };
    let secs = secs.saturating_add(offset);
    let day = Date::from_days(secs.div_euclid(86_400));
    let sod = secs.rem_euclid(86_400);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        day.y,
        day.m,
        day.d,
        sod / 3600,
        sod % 3600 / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn digits_are_grouped() {
        assert_eq!(group_digits(0), "0");
        assert_eq!(group_digits(999), "999");
        assert_eq!(group_digits(1000), "1,000");
        assert_eq!(group_digits(1_234_567), "1,234,567");
        assert_eq!(size_text(9_999_999_999, 13), "9,999,999,999");
        assert_eq!(size_text(10_000_000_000, 13), "9,765,625 K");
        assert_eq!(size_text(u64::MAX, 13), "16,777,215 T");
    }

    #[test]
    fn times_are_formatted() {
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_767_323_045);
        assert_eq!(format_time(t, 0), "2026-01-02 03:04");
        assert_eq!(format_time(t, -4 * 3600), "2026-01-01 23:04");
        let before = SystemTime::UNIX_EPOCH - Duration::from_secs(60);
        assert_eq!(format_time(before, 0), "1969-12-31 23:59");
    }
}
