// SPDX-License-Identifier: GPL-3.0-or-later

//! Display rows of the five viewer modes (manual 3.8.1, 3.8.2) and moving
//! between them. Everything works on byte offsets: a row starts at a file
//! offset, and the next / previous row start is found by a bounded scan
//! around it, so no mode ever needs the whole file.
//!
//! - **Alpha**: one row per line (LF, CR LF or CR end a line, the ends are
//!   not shown). Lines longer than [`LINE_CAP`] bytes continue on the next
//!   row (cut before a UTF-8 character, never inside it). Tabs expand to the tab width, other control characters show as
//!   their OEM (code page 437) glyphs, invalid UTF-8 as U+FFFD.
//! - **Wrap**: Alpha rows wrapped at the window width.
//! - **Dump**: every byte as an OEM glyph, the window width per row, the
//!   hexadecimal offset on the left.
//! - **Hex**: 16 bytes per row: offset, hex pairs, OEM glyphs.
//! - **Junk**: only the bytes 0x20..0x7E, the window width per row.
//!
//! Mask (3.8.2): in Alpha and Wrap the bytes A0..FF lose their high bit,
//! bytes below 20 become blanks (nulls) and 80..9F spaces; in Dump and Hex
//! everything outside 20..7F shows as a period; Junk is unaffected.

use super::charset::Charset;
use super::source::Source;
use super::Mode;
use crate::width::char_width;

/// Longest line shown on one row in Alpha mode (bytes); longer lines
/// continue on the next row.
pub const LINE_CAP: usize = 8192;

/// How far back a line start is searched before giving up (bytes).
const BACK_LIMIT: usize = 64 * 1024;

/// Bytes a Junk row may span looking for printable characters.
const JUNK_SCAN: usize = 64 * 1024;

/// Bytes per Hex row.
pub(crate) const HEX_BYTES: usize = 16;

/// Cell offset of decoration (offset column, separators).
pub(crate) const NO_OFFSET: usize = usize::MAX;

/// Code page 437 glyphs of the bytes 00..1F.
const OEM_LOW: [char; 32] = [
    ' ', '☺', '☻', '♥', '♦', '♣', '♠', '•', '◘', '○', '◙', '♂', '♀', '♪', '♫', '☼', //
    '►', '◄', '↕', '‼', '¶', '§', '▬', '↨', '↑', '↓', '→', '←', '∟', '↔', '▲', '▼',
];

/// Code page 437 glyphs of the bytes 80..FF.
const OEM_HIGH: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', //
    'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', //
    'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', //
    '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', //
    '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', //
    '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀', //
    'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', //
    '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{a0}',
];

/// The OEM (code page 437) glyph of a byte.
pub fn oem_glyph(b: u8) -> char {
    match b {
        0x00..=0x1F => OEM_LOW[b as usize],
        0x7F => '⌂',
        0x80..=0xFF => OEM_HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

/// A byte in the Dump / Hex character columns.
pub(crate) fn dump_glyph(b: u8, mask: bool, charset: Charset) -> char {
    if mask && !(0x20..=0x7F).contains(&b) {
        '.'
    } else {
        charset.glyph(b)
    }
}

fn is_end(b: u8) -> bool {
    b == b'\n' || b == b'\r'
}

/// Layout parameters.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Params {
    pub mode: Mode,
    /// Text width in columns.
    pub width: usize,
    pub tab: usize,
    pub mask: bool,
    /// Hex digits of the offset column.
    pub digits: usize,
    pub charset: Charset,
}

impl Params {
    /// Bytes per row in Dump mode.
    fn dump_width(&self) -> usize {
        self.width.saturating_sub(self.digits + 1).max(1)
    }
}

/// Hex digits needed for offsets of a file of `len` bytes (at least 8).
pub(crate) fn offset_digits(len: usize) -> usize {
    let mut d = 1;
    let mut v = len.saturating_sub(1) >> 4;
    while v > 0 {
        d += 1;
        v >>= 4;
    }
    d.max(8)
}

/// A laid-out row: cells with the file offset each one shows.
pub(crate) type Cells = Vec<(char, usize)>;

// -- Alpha ----------------------------------------------------------------

/// Content end and next row start of the Alpha row at `s`.
fn alpha_line(src: &Source, s: usize) -> (usize, usize) {
    let bytes = src.get(s, s.saturating_add(LINE_CAP));
    match bytes.iter().position(|&b| is_end(b)) {
        Some(i) => {
            let e = s + i;
            let crlf = bytes[i] == b'\r' && src.byte(e + 1) == Some(b'\n');
            (e, if crlf { e + 2 } else { e + 1 })
        }
        None => {
            let mut e = s + bytes.len();
            if bytes.len() == LINE_CAP && src.byte(e).is_some_and(is_continuation) {
                // The cut would split a UTF-8 character: end the row before
                // its lead byte instead.
                let lead = (1..=3)
                    .take_while(|&i| i < bytes.len())
                    .find(|&i| !is_continuation(bytes[bytes.len() - i]));
                if let Some(i) = lead {
                    if bytes[bytes.len() - i] >= 0xC0 {
                        e -= i;
                    }
                }
            }
            (e, e)
        }
    }
}

fn is_continuation(b: u8) -> bool {
    (0x80..0xC0).contains(&b)
}

/// The Alpha row of the line starting at `s0` that contains `off`
/// (walking its rows forward; the line is at most [`BACK_LIMIT`] long).
fn seg_containing(src: &Source, s0: usize, off: usize) -> usize {
    let mut s = s0;
    loop {
        let (_, next) = alpha_line(src, s);
        if next > off || next <= s {
            return s;
        }
        s = next;
    }
}

/// The row before a continuation row at `start` of a line longer than
/// [`BACK_LIMIT`]: about [`LINE_CAP`] back, adjusted for a cut moved to a
/// character boundary.
fn far_prev(src: &Source, start: usize) -> usize {
    let base = start.saturating_sub(LINE_CAP);
    (0..=3)
        .map(|d| base + d)
        .find(|&p| p < start && alpha_line(src, p).1 == start)
        .unwrap_or(base)
}

/// Start of the line containing `off` (just after the previous line end),
/// searching at most [`BACK_LIMIT`] bytes back.
fn line_start_back(src: &Source, off: usize) -> Option<usize> {
    let lo = off.saturating_sub(BACK_LIMIT);
    let bytes = src.get(lo, off);
    match bytes.iter().rposition(|&b| is_end(b)) {
        Some(i) => Some(lo + i + 1),
        None if lo == 0 => Some(0),
        None => None,
    }
}

/// Start of the Alpha row containing `off`.
fn alpha_align(src: &Source, off: usize) -> usize {
    let mut off = off;
    if off > 0 && src.byte(off - 1) == Some(b'\r') && src.byte(off) == Some(b'\n') {
        off -= 1; // inside a CR LF
    }
    match line_start_back(src, off) {
        Some(s0) => seg_containing(src, s0, off),
        None => off,
    }
}

fn alpha_next(src: &Source, start: usize, len: usize) -> Option<usize> {
    let (_, next) = alpha_line(src, start);
    (next > start && next < len).then_some(next)
}

fn alpha_prev(src: &Source, start: usize) -> Option<usize> {
    if start == 0 {
        return None;
    }
    let before = src.byte(start - 1)?;
    if is_end(before) {
        // The last row of the previous line.
        let pe = if before == b'\n' && start >= 2 && src.byte(start - 2) == Some(b'\r') {
            start - 2
        } else {
            start - 1
        };
        Some(match line_start_back(src, pe) {
            Some(s0) => seg_containing(src, s0, pe),
            None => (pe + 1).saturating_sub(LINE_CAP),
        })
    } else {
        // A continuation row of a long line.
        Some(match line_start_back(src, start) {
            Some(s0) => seg_containing(src, s0, start - 1),
            None => far_prev(src, start),
        })
    }
}

/// Cells of the bytes `s..e` (one Alpha row without its line end): tabs
/// expanded, controls as glyphs, invalid UTF-8 as U+FFFD, or masked.
fn text_cells(src: &Source, s: usize, e: usize, p: &Params) -> Cells {
    let bytes = src.get(s, e);
    let mut out = Cells::with_capacity(bytes.len());
    if p.mask {
        for (i, &b) in bytes.iter().enumerate() {
            let c = match b {
                0x00..=0x1F | 0x80..=0x9F => ' ',
                0xA0..=0xFF => (b & 0x7F) as char,
                _ => oem_glyph(b),
            };
            out.push((c, s + i));
        }
        return out;
    }
    let tab = p.tab.max(1);
    let mut col = 0;
    let push_str = |out: &mut Cells, text: &str, base: usize, col: &mut usize| {
        for (k, ch) in text.char_indices() {
            let off = base + k;
            if ch == '\t' {
                let n = tab - *col % tab;
                for _ in 0..n {
                    out.push((' ', off));
                }
                *col += n;
                continue;
            }
            let c = match ch as u32 {
                0..=0x1F => OEM_LOW[ch as usize],
                0x7F => '⌂',
                _ => ch,
            };
            out.push((c, off));
            *col += char_width(c);
        }
    };
    let mut i = 0;
    if p.charset != Charset::Utf8 {
        for (k, &b) in bytes.iter().enumerate() {
            if b == b'\t' {
                push_str(&mut out, "\t", s + k, &mut col);
            } else {
                out.push((p.charset.glyph(b), s + k));
                col += 1;
            }
        }
        i = bytes.len();
    }
    while i < bytes.len() {
        match std::str::from_utf8(&bytes[i..]) {
            Ok(text) => {
                push_str(&mut out, text, s + i, &mut col);
                break;
            }
            Err(err) => {
                let valid = err.valid_up_to();
                // SAFETY-free: the prefix was just validated.
                let text = std::str::from_utf8(&bytes[i..i + valid]).unwrap_or_default();
                push_str(&mut out, text, s + i, &mut col);
                i += valid;
                let bad = err.error_len().unwrap_or(bytes.len() - i).max(1);
                out.push(('\u{FFFD}', s + i));
                col += 1;
                i += bad;
            }
        }
    }
    out
}

// -- Wrap -----------------------------------------------------------------

/// The Wrap rows of the Alpha row at `a`: `(start, cells)` each, and the
/// next Alpha row start.
fn wrap_segments(src: &Source, a: usize, p: &Params) -> (Vec<(usize, Cells)>, usize) {
    let (e, next) = alpha_line(src, a);
    let cells = text_cells(src, a, e, p);
    let w = p.width.max(1);
    let mut segs: Vec<(usize, Cells)> = Vec::new();
    let mut cur = Cells::new();
    let mut cur_start = a;
    let mut col = 0;
    let mut i = 0;
    while i < cells.len() {
        let (c, off) = cells[i];
        let cw = char_width(c);
        if col + cw > w && !cur.is_empty() {
            // The rest of a tab that does not fit is dropped.
            while i < cells.len() && cells[i].1 == off && cur.last().is_some_and(|l| l.1 == off) {
                i += 1;
            }
            segs.push((cur_start, std::mem::take(&mut cur)));
            col = 0;
            match cells.get(i) {
                Some(&(_, o)) => cur_start = o,
                None => break,
            }
            continue;
        }
        cur.push((c, off));
        col += cw;
        i += 1;
    }
    if !cur.is_empty() || segs.is_empty() {
        segs.push((cur_start, cur));
    }
    (segs, next)
}

/// Index of the segment containing `off`.
fn seg_index(segs: &[(usize, Cells)], off: usize) -> usize {
    segs.iter().rposition(|(s, _)| *s <= off).unwrap_or(0)
}

// -- Junk -----------------------------------------------------------------

fn printable(b: u8) -> bool {
    (0x20..=0x7E).contains(&b)
}

/// Cells of the Junk row at `start` and the next row start.
fn junk_row(src: &Source, start: usize, p: &Params) -> (Cells, usize) {
    let w = p.width.max(1);
    let bytes = src.get(start, start.saturating_add(JUNK_SCAN));
    let mut cells = Cells::new();
    let mut i = 0;
    while i < bytes.len() && cells.len() < w {
        if printable(bytes[i]) {
            cells.push((bytes[i] as char, start + i));
        }
        i += 1;
    }
    // The next row starts at the next printable byte.
    let rest = src.get(start + i, (start + i).saturating_add(JUNK_SCAN));
    let skip = rest
        .iter()
        .position(|&b| printable(b))
        .unwrap_or(rest.len());
    (cells, start + i + skip)
}

fn junk_prev(src: &Source, start: usize, p: &Params) -> Option<usize> {
    if start == 0 {
        return None;
    }
    let w = p.width.max(1);
    let lo = start.saturating_sub(JUNK_SCAN);
    let bytes = src.get(lo, start);
    let mut found = 0;
    for (i, &b) in bytes.iter().enumerate().rev() {
        if printable(b) {
            found += 1;
            if found == w {
                return Some(lo + i);
            }
        }
    }
    Some(lo)
}

// -- Rows of any mode ------------------------------------------------------

/// Start of the row containing `off` (clamped to the readable length).
pub(crate) fn align(src: &Source, p: &Params, off: usize) -> usize {
    let len = src.safe_len();
    if len == 0 {
        return 0;
    }
    let off = off.min(len - 1);
    match p.mode {
        Mode::Alpha | Mode::Auto => alpha_align(src, off),
        Mode::Wrap => {
            let a = alpha_align(src, off);
            let (segs, _) = wrap_segments(src, a, p);
            segs[seg_index(&segs, off)].0
        }
        Mode::Dump => off / p.dump_width() * p.dump_width(),
        Mode::Hex => off / HEX_BYTES * HEX_BYTES,
        Mode::Junk => off,
    }
}

/// Start of the row after the row at `start`, if there is one.
pub(crate) fn next(src: &Source, p: &Params, start: usize) -> Option<usize> {
    let len = src.safe_len();
    if start >= len {
        return None;
    }
    let n = match p.mode {
        Mode::Alpha | Mode::Auto => return alpha_next(src, start, len),
        Mode::Wrap => {
            let a = alpha_align(src, start);
            let (segs, next_a) = wrap_segments(src, a, p);
            let i = seg_index(&segs, start);
            match segs.get(i + 1) {
                Some((s, _)) => *s,
                None => {
                    if next_a <= start {
                        return None;
                    }
                    next_a
                }
            }
        }
        Mode::Dump => start / p.dump_width() * p.dump_width() + p.dump_width(),
        Mode::Hex => start / HEX_BYTES * HEX_BYTES + HEX_BYTES,
        Mode::Junk => junk_row(src, start, p).1,
    };
    (n > start && n < len).then_some(n)
}

/// Start of the row before the row at `start`, if there is one.
pub(crate) fn prev(src: &Source, p: &Params, start: usize) -> Option<usize> {
    if start == 0 || src.safe_len() == 0 {
        return None;
    }
    let start = start.min(src.safe_len());
    match p.mode {
        Mode::Alpha | Mode::Auto => alpha_prev(src, start),
        Mode::Wrap => {
            let a = alpha_align(src, start);
            if a < start {
                let (segs, _) = wrap_segments(src, a, p);
                return segs.iter().rev().find(|(s, _)| *s < start).map(|(s, _)| *s);
            }
            let pa = alpha_prev(src, a)?;
            let (segs, _) = wrap_segments(src, pa, p);
            segs.last().map(|(s, _)| *s)
        }
        Mode::Dump => Some(start.saturating_sub(1) / p.dump_width() * p.dump_width()),
        Mode::Hex => Some(start.saturating_sub(1) / HEX_BYTES * HEX_BYTES),
        Mode::Junk => junk_prev(src, start, p),
    }
}

/// Cells of the row at `start` (which must be a row start).
pub(crate) fn cells(src: &Source, p: &Params, start: usize) -> Cells {
    match p.mode {
        Mode::Alpha | Mode::Auto => {
            let (e, _) = alpha_line(src, start);
            text_cells(src, start, e, p)
        }
        Mode::Wrap => {
            let a = alpha_align(src, start);
            let (mut segs, _) = wrap_segments(src, a, p);
            let i = seg_index(&segs, start);
            std::mem::take(&mut segs[i].1)
        }
        Mode::Dump => {
            let w = p.dump_width();
            let mut out = label(start, p.digits);
            out.push((' ', NO_OFFSET));
            for (i, &b) in src.get(start, start + w).iter().enumerate() {
                out.push((dump_glyph(b, p.mask, p.charset), start + i));
            }
            out
        }
        Mode::Hex => hex_cells(
            start,
            src.get(start, start + HEX_BYTES),
            p.digits,
            p.mask,
            p.charset,
        ),
        Mode::Junk => junk_row(src, start, p).0,
    }
}

fn label(offset: usize, digits: usize) -> Cells {
    format!("{offset:0digits$X}")
        .chars()
        .map(|c| (c, NO_OFFSET))
        .collect()
}

/// `offset  hh hh .. hh  hh .. hh  glyphs` (Hex mode row).
pub(crate) fn hex_cells(
    offset: usize,
    bytes: &[u8],
    digits: usize,
    mask: bool,
    charset: Charset,
) -> Cells {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = label(offset, digits);
    out.push((' ', NO_OFFSET));
    out.push((' ', NO_OFFSET));
    for i in 0..HEX_BYTES {
        if i > 0 {
            out.push((' ', NO_OFFSET));
            if i == HEX_BYTES / 2 {
                out.push((' ', NO_OFFSET));
            }
        }
        match bytes.get(i) {
            Some(&b) => {
                out.push((HEX[(b >> 4) as usize] as char, offset + i));
                out.push((HEX[(b & 15) as usize] as char, offset + i));
            }
            None => {
                out.push((' ', NO_OFFSET));
                out.push((' ', NO_OFFSET));
            }
        }
    }
    out.push((' ', NO_OFFSET));
    out.push((' ', NO_OFFSET));
    for (i, &b) in bytes.iter().enumerate() {
        out.push((dump_glyph(b, mask, charset), offset + i));
    }
    out
}

/// Raw bytes of the Alpha line at `start` (without its end), capped at
/// [`LINE_CAP`].
pub(crate) fn line_bytes(src: &Source, start: usize) -> &[u8] {
    let (e, _) = alpha_line(src, start);
    src.get(start, e)
}

/// Raw bytes of the line containing `off` (from its row start, capped at
/// [`LINE_CAP`]).
pub(crate) fn line_at(src: &Source, off: usize) -> &[u8] {
    line_bytes(src, alpha_align(src, off))
}
