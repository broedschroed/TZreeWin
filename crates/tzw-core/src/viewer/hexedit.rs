// SPDX-License-Identifier: GPL-3.0-or-later

//! The hex editor of the viewer (manual 3.8.6): `E` in Hex mode edits the
//! visible page in place. Bytes are only replaced, never inserted or
//! removed; the file never changes size.
//!
//! # State (ruling)
//!
//! The edit state ([`HexEdit`]) is owned by the [`Viewer`] next to the
//! [`Source`](super::Source), not inside it: the changes are a small map of
//! offsets to (original, new) bytes, overlaid on the mapped bytes only when
//! rows are laid out for display. The map, the `SIGBUS` backstop and the
//! search and index code never see an edited byte; they keep reading the
//! file as it is on disk.
//!
//! # Saving (ruling)
//!
//! - **Which file.** The viewer keeps the file it read open for the whole
//!   session, and records its stamp (device, inode, file type, size and
//!   modification time, `durable::Stamp::content`, the same comparison as
//!   "changed since it was logged") from that open handle. The write handle
//!   comes from the viewed path *now* (links followed, as when it was
//!   opened for reading): an `O_PATH` handle of it is checked first, which
//!   opens no FIFO or device, then the write handle is opened through
//!   that checked handle (no `O_CREAT`, no `O_TRUNC`; see
//!   `Source::open_for_write` and `tzw_sys::write_open`, also for the
//!   fallback where the system cannot reopen a handle), and compared again with `fstat` of the *handle itself*. Since the read handle keeps the
//!   inode alive, no other file can have its device and inode number: an
//!   equal identity proves the write handle is the file that was read. Its
//!   size and time prove it has not been changed since; the original bytes
//!   of every changed run are read back through the read handle as well
//!   and compared (a change within one tick of a coarse time stamp).
//! - **Not `O_NOFOLLOW`.** The viewer follows a symbolic link to show its
//!   target, so the target is what the user edits; `O_NOFOLLOW` would
//!   refuse every linked file and still not cover links in parent
//!   directories. A link pointed elsewhere meanwhile is caught by the
//!   identity check of the opened handle.
//! - **Not a reopen of the read handle.** That would always reach
//!   the inode read, even after the path was replaced (an editor saving by
//!   rename): the change would go to a file nobody sees any more. That is
//!   refused instead ("changed since it was read").
//! - **Hard links.** Writing in place changes the file under all its names
//!   (the App re-reads only the viewed name and its link target).
//! - **Rows no longer visible** (the window became smaller): their changes
//!   are kept and saved; [`EditInfo::off_screen`] counts them and the
//!   message says "(K not on the screen)".
//! - **Writing.** Each run of changed bytes is written with `pwrite` at its
//!   offset, then the file is `fsync`ed. Bytes past the mapped length are
//!   never written (the cursor cannot reach them), so the file neither
//!   grows nor shrinks and the map stays valid; on Linux the map shows the
//!   new bytes at once (one page cache).
//! - **After writing** (also after a partial write) the source is mapped
//!   again from the same open handle, which takes the new stamp; the line
//!   index starts over (a changed byte may be a line end), the search hit
//!   is cleared. Size, position, mode and bookmarks stay valid. If the new
//!   map does not show the written bytes (overlayfs: the write copied the
//!   file up, the read handle still maps the lower one), the message says
//!   F3 shows the file as it is now.
//! - **Failures** keep the editor open with every change that was not
//!   written; a partial write says how many bytes were written, a failed
//!   `fsync` says the bytes are written but may be lost in a crash. Either
//!   way the App is told the file changed (`Outcome::Written`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::File;
use std::io;

use super::charset::Charset;
use super::index::LineIndex;
use super::keys::Outcome;
use super::layout::{self, HEX_BYTES, NO_OFFSET};
use super::source::{changed_since_read, CHANGED_SINCE_READ};
use super::Viewer;
use crate::keys::{Key, KeyCode};
use crate::width::char_width;

/// The two cursor areas of the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditArea {
    /// The hexadecimal digits.
    Hex,
    /// The characters.
    Text,
}

/// The state of the hex editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexEdit {
    cursor: usize,
    area: EditArea,
    /// One hex digit of the byte under the cursor typed (its high nibble
    /// is replaced already).
    half: bool,
    /// Offset -> (original byte, new byte); only bytes that differ.
    changes: BTreeMap<usize, (u8, u8)>,
    /// Bytes already written by saves that failed part way.
    written: usize,
    /// The last typed byte could not move the cursor on (the last byte
    /// of the page): typing again overwrites it, with a beep.
    stuck: bool,
}

impl HexEdit {
    /// File offset of the byte under the cursor.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn area(&self) -> EditArea {
        self.area
    }

    /// True after the first of two hex digits.
    pub fn half(&self) -> bool {
        self.half
    }

    /// True if the byte at `off` has an unsaved change.
    pub fn is_changed(&self, off: usize) -> bool {
        self.changes.contains_key(&off)
    }

    /// Number of changed bytes.
    pub fn changed_count(&self) -> usize {
        self.changes.len()
    }

    /// Offsets of the changed bytes, ascending.
    pub fn changed(&self) -> impl Iterator<Item = usize> + '_ {
        self.changes.keys().copied()
    }

    /// The new value of `off`, if it is changed.
    pub fn value(&self, off: usize) -> Option<u8> {
        self.changes.get(&off).map(|&(_, n)| n)
    }
}

/// Edit marks of a displayed cell (all false outside the editor).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CellEdit {
    /// The cell shows a changed byte.
    pub changed: bool,
    /// The cursor of the active area: the hex digit typed next, or the
    /// character.
    pub cursor: bool,
    /// The cursor byte in the other area.
    pub mirror: bool,
}

/// What the menu area shows about the byte under the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditInfo {
    pub offset: usize,
    /// The byte as it is now (with the unsaved change).
    pub byte: u8,
    /// Its character in the text area (character set and Mask applied).
    pub ch: char,
    pub area: EditArea,
    /// Number of changed bytes (all of them, also on rows no longer
    /// visible after the window became smaller).
    pub changed: usize,
    /// Of these, the ones not on the visible rows.
    pub off_screen: usize,
    /// Character set and Mask, which cannot be changed while editing.
    pub charset: Charset,
    pub mask: bool,
}

/// The system calls of a save (test hooks).
#[doc(hidden)]
#[derive(Debug, Clone, Copy)]
pub struct SaveHooks {
    pub write_at: fn(&File, &[u8], u64) -> io::Result<usize>,
    pub fsync: fn(&File) -> io::Result<()>,
    /// Runs after the path check, before the path is opened.
    pub before_open: fn(&std::path::Path),
}

impl Default for SaveHooks {
    fn default() -> SaveHooks {
        SaveHooks {
            write_at: |f, buf, off| std::os::unix::fs::FileExt::write_at(f, buf, off),
            fsync: |f| f.sync_all(),
            before_open: |_| {},
        }
    }
}

/// `1 byte` / `N bytes`.
fn bytes(n: usize) -> String {
    if n == 1 {
        "1 byte".into()
    } else {
        format!("{n} bytes")
    }
}

/// The outcome of a save that wrote `n` bytes.
fn written(n: usize, failed: bool) -> Vec<Outcome> {
    let mut out = Vec::new();
    if n > 0 {
        out.push(Outcome::Written);
    }
    if failed {
        out.push(Outcome::Beep);
    }
    out.push(Outcome::Redraw);
    out
}

fn plain(k: Key) -> bool {
    !k.mods.ctrl && !k.mods.alt && !k.mods.shift
}

impl Viewer {
    /// True while the hex editor is open.
    pub fn is_editing(&self) -> bool {
        self.edit.is_some()
    }

    pub fn hex_edit(&self) -> Option<&HexEdit> {
        self.edit.as_ref()
    }

    /// The editable bytes `start..end`: the rows of the window from the
    /// top row, cut at the end of the file.
    pub fn edit_range(&self) -> Option<(usize, usize)> {
        self.edit.as_ref()?;
        Some(self.visible_range())
    }

    fn visible_range(&self) -> (usize, usize) {
        let end = self
            .top
            .saturating_add(self.height.saturating_mul(HEX_BYTES))
            .min(self.src.len());
        (self.top, end)
    }

    /// The byte at `off` as the editor shows it (with an unsaved change);
    /// `None` past the end.
    pub fn edit_byte(&self, off: usize) -> Option<u8> {
        if let Some(v) = self.edit.as_ref().and_then(|e| e.value(off)) {
            return Some(v);
        }
        self.src.byte(off)
    }

    /// Offset, byte and character under the cursor, for the menu area.
    pub fn edit_info(&self) -> Option<EditInfo> {
        let e = self.edit.as_ref()?;
        let byte = self.edit_byte(e.cursor).unwrap_or(0);
        let ch = layout::dump_glyph(byte, self.mask, self.charset());
        let (start, end) = self.visible_range();
        Some(EditInfo {
            off_screen: e.changes.range(..start).count() + e.changes.range(end..).count(),
            offset: e.cursor,
            byte,
            ch,
            area: e.area,
            changed: e.changes.len(),
            charset: self.charset(),
            mask: self.mask,
        })
    }

    /// Row (from the top of the window) and column (in the unscrolled
    /// row, see [`Viewer::left`]) of the cursor cell.
    pub fn edit_cursor_cell(&self) -> Option<(usize, usize)> {
        let e = self.edit.as_ref()?;
        let row = e.cursor.checked_sub(self.top)? / HEX_BYTES;
        let start = self.top + row * HEX_BYTES;
        let cells = self.edit_cells(start);
        let marks = self.edit_marks(&cells, start);
        let mut col = 0;
        for (&(c, _), m) in cells.iter().zip(&marks) {
            if m.cursor {
                return Some((row, col));
            }
            col += char_width(c);
        }
        None
    }

    /// Hex row cells at `start` with the unsaved changes applied.
    pub(super) fn edit_cells(&self, start: usize) -> layout::Cells {
        let mut bytes = self.src.get(start, start + HEX_BYTES).to_vec();
        if let Some(e) = &self.edit {
            for (off, (_, new)) in e.changes.range(start..start + bytes.len()) {
                bytes[off - start] = *new;
            }
        }
        let p = self.p();
        layout::hex_cells(start, &bytes, p.digits, p.mask, p.charset)
    }

    /// Edit marks of the hex row `cells` starting at `start`.
    pub(super) fn edit_marks(&self, cells: &layout::Cells, start: usize) -> Vec<CellEdit> {
        let Some(e) = &self.edit else {
            return vec![CellEdit::default(); cells.len()];
        };
        // Cells of a byte come as high digit, low digit, then (after all
        // digits) its character.
        let mut seen = [0u8; HEX_BYTES];
        cells
            .iter()
            .map(|&(_, off)| {
                if off == NO_OFFSET || off < start || off - start >= HEX_BYTES {
                    return CellEdit::default();
                }
                let n = &mut seen[off - start];
                let part = *n;
                *n += 1;
                let mut m = CellEdit {
                    changed: e.is_changed(off),
                    ..CellEdit::default()
                };
                if off == e.cursor {
                    match (e.area, part) {
                        (EditArea::Hex, 0) => m.cursor = !e.half,
                        (EditArea::Hex, 1) => m.cursor = e.half,
                        (EditArea::Hex, _) => m.mirror = true,
                        (EditArea::Text, 2) => m.cursor = true,
                        (EditArea::Text, _) => m.mirror = true,
                    }
                }
                m
            })
            .collect()
    }

    // -- starting and leaving ------------------------------------------------

    /// `E`: starts the editor in Hex mode, or says why not.
    pub(super) fn start_edit(&mut self) -> Vec<Outcome> {
        let refuse = |v: &mut Viewer, why: String| {
            v.message = Some(format!("Edit: {why}"));
            vec![Outcome::Beep, Outcome::Redraw]
        };
        if self.member {
            return refuse(self, "not available for a member of an archive".into());
        }
        if self.shown.is_some() {
            return refuse(self, "not available for an archive listing".into());
        }
        if self.src.len() == 0 {
            return refuse(self, "the file is empty".into());
        }
        if let Err(e) = self.src.check_path(&self.path) {
            return refuse(self, format!("{e} - F3 reloads"));
        }
        self.pending = None;
        self.edit = Some(HexEdit {
            cursor: self.top,
            area: EditArea::Hex,
            half: false,
            changes: BTreeMap::new(),
            written: 0,
            stuck: false,
        });
        self.show_cursor();
        vec![Outcome::Redraw]
    }

    /// Keeps the cursor on the visible rows and the scroll on the cursor
    /// (after a move or a new window size).
    pub(super) fn fix_edit_cursor(&mut self) {
        let (start, end) = self.visible_range();
        if let Some(e) = self.edit.as_mut() {
            if end > start {
                let c = e.cursor.clamp(start, end - 1);
                if c != e.cursor {
                    e.cursor = c;
                    e.half = false;
                }
            }
        }
        self.show_cursor();
    }

    /// Scrolls horizontally so that the cursor cell is visible.
    fn show_cursor(&mut self) {
        let Some((_, col)) = self.edit_cursor_cell() else {
            return;
        };
        let w = self.width.max(1);
        if col < self.left {
            self.left = col;
        } else if col >= self.left + w {
            self.left = col + 1 - w;
        }
    }

    // -- keys ------------------------------------------------------------------

    /// A key while editing. No other viewer key acts (F1 is the App's).
    pub(super) fn edit_key(&mut self, k: Key) -> Vec<Outcome> {
        let redraw = vec![Outcome::Redraw];
        let Some(e) = self.edit.as_ref() else {
            return Vec::new();
        };
        let area = e.area;
        if k.mods.ctrl || k.mods.alt {
            return Vec::new();
        }
        match k.code {
            KeyCode::Tab => {
                if let Some(e) = self.edit.as_mut() {
                    e.half = false;
                    e.stuck = false;
                    e.area = match e.area {
                        EditArea::Hex => EditArea::Text,
                        EditArea::Text => EditArea::Hex,
                    };
                }
                self.show_cursor();
                redraw
            }
            KeyCode::Char(c) => match area {
                EditArea::Hex => self.type_digit(c),
                EditArea::Text => self.type_char(c),
            },
            _ if !plain(k) => Vec::new(),
            KeyCode::Left
            | KeyCode::Right
            | KeyCode::Up
            | KeyCode::Down
            | KeyCode::Home
            | KeyCode::End => {
                self.move_cursor(k.code);
                redraw
            }
            KeyCode::Enter | KeyCode::PgUp | KeyCode::PgDn => match self.save_edits() {
                Ok(n) => {
                    self.leave_edit();
                    match k.code {
                        KeyCode::PgDn => self.page_down(),
                        KeyCode::PgUp => self.page_up(),
                        _ => {}
                    }
                    written(n, false)
                }
                Err(n) => written(n, true),
            },
            KeyCode::F(8) => {
                if let Some(e) = self.edit.as_mut() {
                    let any = !e.changes.is_empty() || e.half;
                    e.changes.clear();
                    e.half = false;
                    e.stuck = false;
                    self.message = Some(if any {
                        "Changes undone".into()
                    } else {
                        "No changes to undo".into()
                    });
                }
                redraw
            }
            KeyCode::Esc => {
                if let Some(e) = self.leave_edit() {
                    if !e.changes.is_empty() || e.half {
                        self.message = Some(match e.written {
                            0 => "Changes discarded".into(),
                            1 => "Changes discarded (1 byte was already written)".into(),
                            n => format!("Changes discarded ({n} bytes were already written)"),
                        });
                    }
                }
                redraw
            }
            _ => Vec::new(),
        }
    }

    fn move_cursor(&mut self, code: KeyCode) {
        let (start, end) = self.visible_range();
        let Some(e) = self.edit.as_mut() else {
            return;
        };
        e.half = false;
        e.stuck = false;
        if end <= start {
            return;
        }
        let last = end - 1;
        let c = e.cursor;
        e.cursor = match code {
            KeyCode::Left if c > start => c - 1,
            KeyCode::Right if c < last => c + 1,
            KeyCode::Up if c >= start + HEX_BYTES => c - HEX_BYTES,
            KeyCode::Down if c + HEX_BYTES <= last => c + HEX_BYTES,
            // The short last row: its last byte.
            KeyCode::Down if (c - start) / HEX_BYTES < (last - start) / HEX_BYTES => last,
            KeyCode::Home => start,
            KeyCode::End => last,
            _ => c,
        };
        self.show_cursor();
    }

    /// Sets the byte under the cursor to `new` (dropping the change if it
    /// is the original value).
    fn set_byte(&mut self, new: u8) {
        let Some(off) = self.edit.as_ref().map(|e| e.cursor) else {
            return;
        };
        let disk = self.src.byte(off);
        let Some(e) = self.edit.as_mut() else {
            return;
        };
        let orig = match e.changes.get(&off) {
            Some(&(o, _)) => o,
            None => match disk {
                Some(b) => b,
                None => return,
            },
        };
        if new == orig {
            e.changes.remove(&off);
        } else {
            e.changes.insert(off, (orig, new));
        }
    }

    /// The cursor to the next byte, if there is one on the page.
    fn advance(&mut self) {
        let (_, end) = self.visible_range();
        if let Some(e) = self.edit.as_mut() {
            e.half = false;
            if e.cursor + 1 < end {
                e.cursor += 1;
            } else {
                e.stuck = true;
            }
        }
        self.show_cursor();
    }

    /// Outcome of a typed byte: a beep when it overwrote the last byte of
    /// the page again.
    fn typed(was_stuck: bool) -> Vec<Outcome> {
        if was_stuck {
            vec![Outcome::Beep, Outcome::Redraw]
        } else {
            vec![Outcome::Redraw]
        }
    }

    /// Closes the editor and puts the window right again (the page stayed
    /// put while editing, also when the window size changed).
    fn leave_edit(&mut self) -> Option<HexEdit> {
        let e = self.edit.take();
        let top = self.align(self.top);
        self.top = self.clamp_top(top);
        let max = self.page_width().saturating_sub(self.width);
        self.left = self.left.min(max);
        self.fix_cursor();
        e
    }

    fn type_digit(&mut self, c: char) -> Vec<Outcome> {
        let Some(d) = c.to_digit(16) else {
            return vec![Outcome::Beep];
        };
        let d = d as u8;
        let Some(e) = self.edit.as_ref() else {
            return Vec::new();
        };
        let (cursor, half, stuck) = (e.cursor, e.half, e.stuck);
        let Some(now) = self.edit_byte(cursor) else {
            return vec![Outcome::Beep];
        };
        if half {
            self.set_byte(now & 0xF0 | d);
            self.advance();
        } else {
            self.set_byte(d << 4 | now & 0x0F);
            if let Some(e) = self.edit.as_mut() {
                e.half = true;
            }
            self.show_cursor();
        }
        Viewer::typed(stuck)
    }

    fn type_char(&mut self, c: char) -> Vec<Outcome> {
        let charset = self.charset();
        let byte = match charset.encode(c).as_deref() {
            _ if c.is_control() => {
                self.message = Some(format!("U+{:04X} cannot be typed", c as u32));
                return vec![Outcome::Beep, Outcome::Redraw];
            }
            Some(&[b]) => b,
            _ => {
                self.message = Some(format!("{c} is not a single byte in {}", charset.name()));
                return vec![Outcome::Beep, Outcome::Redraw];
            }
        };
        let stuck = self.edit.as_ref().is_some_and(|e| e.stuck);
        self.set_byte(byte);
        self.advance();
        Viewer::typed(stuck)
    }

    // -- saving ------------------------------------------------------------------

    /// Writes the changes (see the module docs). On success the message
    /// says how many bytes were written (none: no message); on failure it
    /// says why and the unwritten changes stay. Both give the number of
    /// bytes written.
    fn save_edits(&mut self) -> Result<usize, usize> {
        let Some(e) = self.edit.as_ref() else {
            return Ok(0);
        };
        if e.changes.is_empty() {
            return Ok(0);
        }
        // Runs of consecutive changed bytes: (offset, originals, new).
        let mut runs: Vec<(usize, Vec<u8>, Vec<u8>)> = Vec::new();
        for (&off, &(o, n)) in &e.changes {
            match runs.last_mut() {
                Some((s, os, ns)) if *s + ns.len() == off => {
                    os.push(o);
                    ns.push(n);
                }
                _ => runs.push((off, vec![o], vec![n])),
            }
        }
        let total = e.changes.len();
        let (start, end) = self.visible_range();
        let off_screen = e.changes.range(..start).count() + e.changes.range(end..).count();
        let fail = |v: &mut Viewer, why: String| {
            v.message = Some(format!("Not saved: {why}"));
            Err(0)
        };
        if runs
            .last()
            .is_some_and(|(s, _, ns)| s + ns.len() > self.src.len())
        {
            return fail(self, CHANGED_SINCE_READ.into());
        }
        let hooks = self.save_hooks;
        let file = match self.src.open_for_write(&self.path, hooks.before_open) {
            Ok(f) => f,
            Err(e) => return fail(self, e.to_string()),
        };
        // The bytes to be replaced are still the ones shown.
        for (off, orig, _) in &runs {
            let mut now = vec![0; orig.len()];
            let same = self.src.read_exact_at(&mut now, *off as u64).is_ok() && now == *orig;
            if !same {
                return fail(self, changed_since_read().to_string());
            }
        }
        let mut written = 0usize;
        let mut values = Vec::with_capacity(total);
        let mut error = None;
        'runs: for (off, _, new) in &runs {
            let mut done = 0;
            while done < new.len() {
                let at = (off + done) as u64;
                match (hooks.write_at)(&file, &new[done..], at) {
                    Ok(0) => {
                        error = Some(io::Error::from(io::ErrorKind::WriteZero));
                        break 'runs;
                    }
                    Ok(n) => {
                        let n = n.min(new.len() - done);
                        for o in off + done..off + done + n {
                            values.push((o, new[o - off]));
                        }
                        if let Some(e) = self.edit.as_mut() {
                            for o in off + done..off + done + n {
                                e.changes.remove(&o);
                            }
                            e.written += n;
                        }
                        done += n;
                        written += n;
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => {
                        error = Some(e);
                        break 'runs;
                    }
                }
            }
        }
        let flushed = match &error {
            None => (hooks.fsync)(&file),
            Some(_) => Ok(()),
        };
        drop(file);
        let stale = if written > 0 {
            if self.reread_after_write(&values) {
                "; F3 shows the file as it is now"
            } else {
                ""
            }
        } else {
            ""
        };
        if let Some(e) = error {
            self.message = Some(format!(
                "Not saved: {e} ({written} of {} written){stale}",
                bytes(total)
            ));
            return Err(written);
        }
        if let Err(e) = flushed {
            self.message = Some(format!(
                "Written, but flushing to the disk failed: {e} ({} may be lost in a crash){stale}",
                bytes(written)
            ));
            return Err(written);
        }
        let hidden = match off_screen {
            0 => String::new(),
            k => format!(" ({k} not on the screen)"),
        };
        self.message = Some(format!("{} written{hidden}{stale}", bytes(written)));
        Ok(written)
    }

    /// Maps the open file again after writing `values` to it (see the
    /// module docs). True if the new map does not show them: on overlayfs
    /// a file copied up by the write is not the one the read handle maps;
    /// the source is then marked changed (F3 reads the file as it is now).
    fn reread_after_write(&mut self, values: &[(usize, u8)]) -> bool {
        // On failure the old map shows the new bytes as well; its stamp is
        // old, so a further save is refused until F3.
        if let Ok(src) = self.src.reopen() {
            self.index = RefCell::new(LineIndex::new(src.len()));
            self.src = src;
            self.search.hit = None;
        }
        let stale = values.iter().any(|&(o, v)| self.src.byte(o) != Some(v));
        if stale {
            self.src.mark_changed();
        }
        stale
    }

    /// Replaces the system calls of a save (test hook).
    #[doc(hidden)]
    pub fn set_save_hooks(&mut self, hooks: SaveHooks) {
        self.save_hooks = hooks;
    }
}
