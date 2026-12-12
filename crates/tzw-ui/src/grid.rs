// SPDX-License-Identifier: GPL-3.0-or-later

//! A character grid (one [`Cell`] per terminal column) with colors, the
//! default color palette and terminal width helpers.
//!
//! Wide characters (East Asian wide / fullwidth, emoji) occupy two cells:
//! the character itself followed by a [`WIDE_CONTINUATION`] cell, which
//! [`Grid::text_of_row`] skips and a painter must not draw.

/// RGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b }
    }
}

/// Foreground, background and weight of a run of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
}

impl Style {
    pub const fn new(fg: Color, bg: Color, bold: bool) -> Style {
        Style { fg, bg, bold }
    }

    /// Foreground and background swapped.
    pub const fn inverted(self) -> Style {
        Style {
            fg: self.bg,
            bg: self.fg,
            bold: self.bold,
        }
    }
}

/// Named color roles of the main display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Ordinary text (file and directory names, statistics).
    pub normal: Style,
    /// The highlight bar: `normal` inverted.
    pub highlight: Style,
    /// Tag diamond.
    pub tag: Style,
    /// Directory tree branch characters.
    pub directory: Style,
    /// Window frames.
    pub border: Style,
    /// Filter indicator `-` (filter other than `*.*`).
    pub filter_active: Style,
    /// Filter indicator diamond (Tags-Only mode).
    pub tags_only: Style,
    /// Error and status messages.
    pub error: Style,
    /// Title line, labels, box titles.
    pub title: Style,
    /// Command letters in the menu lines.
    pub menu_key: Style,
}

/// The default colors (a dark blue background as in the original).
pub fn default_palette() -> Palette {
    let bg = Color::rgb(0, 0, 128);
    let white = Color::rgb(230, 230, 230);
    let normal = Style::new(white, bg, false);
    Palette {
        normal,
        highlight: normal.inverted(),
        tag: Style::new(Color::rgb(255, 255, 85), bg, true),
        directory: Style::new(Color::rgb(85, 255, 255), bg, false),
        border: Style::new(Color::rgb(170, 170, 170), bg, false),
        filter_active: Style::new(Color::rgb(255, 85, 85), bg, true),
        tags_only: Style::new(Color::rgb(255, 255, 85), bg, true),
        error: Style::new(Color::rgb(255, 85, 85), bg, true),
        title: Style::new(Color::rgb(255, 255, 255), bg, true),
        menu_key: Style::new(Color::rgb(255, 255, 85), bg, true),
    }
}

/// Marks the second cell of a wide character.
pub const WIDE_CONTINUATION: char = '\0';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
}

impl Cell {
    pub fn new(ch: char, s: Style) -> Cell {
        Cell {
            ch,
            fg: s.fg,
            bg: s.bg,
            bold: s.bold,
        }
    }
}

/// `rows` x `cols` cells, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    /// Text cursor as `(row, col)` while an input line is open.
    pub cursor: Option<(usize, usize)>,
}

impl Grid {
    /// A grid filled with spaces in `style`.
    pub fn new(cols: usize, rows: usize, style: Style) -> Grid {
        Grid {
            cols,
            rows,
            cells: vec![Cell::new(' ', style); cols * rows],
            cursor: None,
        }
    }

    pub fn cell(&self, r: usize, c: usize) -> &Cell {
        &self.cells[r * self.cols + c]
    }

    /// Text of row `r` (wide continuation cells skipped).
    pub fn text_of_row(&self, r: usize) -> String {
        self.cells[r * self.cols..(r + 1) * self.cols]
            .iter()
            .filter(|c| c.ch != WIDE_CONTINUATION)
            .map(|c| c.ch)
            .collect()
    }

    /// Sets one cell; ignored outside the grid. Breaking up a wide
    /// character blanks its other half.
    pub fn put(&mut self, r: usize, c: usize, ch: char, s: Style) {
        if r >= self.rows || c >= self.cols {
            return;
        }
        let i = r * self.cols + c;
        if self.cells[i].ch == WIDE_CONTINUATION && c > 0 {
            self.cells[i - 1].ch = ' ';
        }
        if c + 1 < self.cols && self.cells[i + 1].ch == WIDE_CONTINUATION {
            self.cells[i + 1].ch = ' ';
        }
        self.cells[i] = Cell::new(ch, s);
    }

    /// Writes `n` copies of `ch` starting at `(r, c)`.
    pub fn fill(&mut self, r: usize, c: usize, n: usize, ch: char, s: Style) {
        for i in 0..n {
            self.put(r, c + i, ch, s);
        }
    }

    /// Writes `text` at `(r, c)` using at most `max` columns; returns the
    /// columns used. Control characters show as `?`, zero-width characters
    /// are dropped, a wide character that does not fit becomes a space.
    pub fn put_str(&mut self, r: usize, c: usize, max: usize, text: &str, s: Style) -> usize {
        let max = max.min(self.cols.saturating_sub(c));
        let mut used = 0;
        for ch in text.chars() {
            let ch = if ch.is_control() { '?' } else { ch };
            match char_width(ch) {
                0 => {}
                1 => {
                    if used + 1 > max {
                        break;
                    }
                    self.put(r, c + used, ch, s);
                    used += 1;
                }
                _ => {
                    if used + 2 > max {
                        if used < max {
                            self.put(r, c + used, ' ', s);
                            used += 1;
                        }
                        break;
                    }
                    self.put(r, c + used, ch, s);
                    self.put(r, c + used + 1, ' ', s);
                    self.cells[r * self.cols + c + used + 1].ch = WIDE_CONTINUATION;
                    used += 2;
                }
            }
        }
        used
    }

    /// Changes the colors of `n` cells starting at `(r, c)`, keeping the
    /// characters.
    pub fn restyle(&mut self, r: usize, c: usize, n: usize, s: Style) {
        if r >= self.rows {
            return;
        }
        let end = (c + n).min(self.cols);
        for cell in &mut self.cells[r * self.cols + c.min(end)..r * self.cols + end] {
            cell.fg = s.fg;
            cell.bg = s.bg;
            cell.bold = s.bold;
        }
    }
}

/// Terminal columns of `c`: 0 for combining marks and other zero-width
/// characters, 2 for East Asian wide / fullwidth characters and common
/// emoji, 1 otherwise. A conservative table, not full Unicode
/// `EastAsianWidth`: rare wide characters outside the listed blocks count
/// as 1.
pub fn char_width(c: char) -> usize {
    let u = c as u32;
    if u < 0x300 {
        return 1;
    }
    let zero = matches!(u,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x0610..=0x061A
        | 0x064B..=0x065F | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064
        | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0xFEFF
        | 0xE0100..=0xE01EF);
    if zero {
        return 0;
    }
    let wide = matches!(u,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F
        | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD);
    if wide {
        2
    } else {
        1
    }
}

/// Terminal columns of `s` (control characters count as 1, see
/// [`Grid::put_str`]).
pub fn str_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

/// Lossy display form of a file name: invalid UTF-8 becomes U+FFFD,
/// control characters become `?`.
pub fn display_name(name: &std::ffi::OsStr) -> String {
    name.to_string_lossy()
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// Shortens `s` to at most `width` columns, keeping the end and marking the
/// cut with a leading `…`.
pub fn keep_end(s: &str, width: usize) -> String {
    if str_width(s) <= width {
        return s.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut out: Vec<char> = Vec::new();
    let mut w = 0;
    for c in s.chars().rev() {
        let cw = char_width(c);
        if w + cw > width - 1 {
            break;
        }
        w += cw;
        out.push(c);
    }
    out.push('…');
    out.into_iter().rev().collect()
}

/// Shortens `s` to at most `width` columns, marking a cut with a trailing
/// `→` (manual 1.4: a filter longer than the box).
pub fn keep_start(s: &str, width: usize) -> String {
    if str_width(s) <= width {
        return s.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = char_width(c);
        if w + cw > width - 1 {
            break;
        }
        w += cw;
        out.push(c);
    }
    out.push('→');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths() {
        assert_eq!(char_width('a'), 1);
        assert_eq!(char_width('ä'), 1);
        assert_eq!(char_width('日'), 2);
        assert_eq!(char_width('\u{0301}'), 0);
        assert_eq!(str_width("a日b"), 4);
    }

    #[test]
    fn put_str_clips_wide_chars_at_the_edge() {
        let s = default_palette().normal;
        let mut g = Grid::new(5, 1, s);
        assert_eq!(g.put_str(0, 0, 5, "ab日日", s), 5);
        assert_eq!(g.text_of_row(0), "ab日 ");
        g.put(0, 3, 'x', s);
        assert_eq!(g.text_of_row(0), "ab x ");
    }

    #[test]
    fn shortening() {
        assert_eq!(keep_end("/a/b/c", 4), "…b/c");
        assert_eq!(keep_start("*.txt *.rs", 6), "*.txt→");
        assert_eq!(keep_end("日本語", 4), "…語");
        assert_eq!(keep_start("abc", 3), "abc");
    }
}
