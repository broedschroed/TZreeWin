// SPDX-License-Identifier: GPL-3.0-or-later

//! The internal viewer (manual 3.8): a view of one file in the Alpha,
//! Dump, Hex, Junk or Wrap mode, with navigation, bookmarks and searching,
//! and a hex editor that replaces bytes in place (`hexedit`, 3.8.6). GUI-free; the renderer reads [`Viewer::rows`] and the App
//! passes keys to [`Viewer::handle_key`].
//!
//! The file is memory mapped (`source`), never read or split into lines
//! as a whole: the position is a byte offset (the start of the top row),
//! rows are found by bounded scans around it (`layout`), line numbers come
//! from a lazy index built in bounded steps (`index`), and searches run in
//! chunks (`search`). Opening a file of any size costs the same.
//!
//! Long running work (a search through a big file, going to a line not yet
//! indexed) is *pending*: the key does a first bounded step and
//! [`Viewer::tick`] (called from the UI timer) continues; any key stops
//! it, Esc only stops it.

mod charset;
mod hexedit;
mod index;
mod keys;
mod layout;
mod search;
mod source;

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub use charset::Charset;
pub use hexedit::{CellEdit, EditArea, EditInfo, HexEdit, SaveHooks};
use index::LineIndex;
use layout::Params;
pub(crate) use search::{step_forward, Step};
pub(crate) use source::Source;

pub use keys::{Outcome, PromptKind, ViewerPrompt};
pub use layout::{oem_glyph, LINE_CAP};
pub use search::{SearchKind, SearchSpec, MAX_NEEDLE, SEARCH_CHUNK};
pub use source::MAX_MAPS;

use crate::width::char_width;

/// Display mode (manual 3.8.1). `Auto` is only a request: [`Viewer::
/// set_mode`] resolves it to Hex for binary data and Alpha otherwise
/// (display mode detection), so [`Viewer::mode`] never returns it.
///
/// Ruling: the plan named `Text, Hex, Auto`; the manual defines five modes
/// and wins. `Text` is Alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Alpha,
    Dump,
    Hex,
    Junk,
    Wrap,
    Auto,
}

impl Mode {
    /// Upper-case name for the menu line.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Alpha | Mode::Auto => "ALPHA",
            Mode::Dump => "DUMP",
            Mode::Hex => "HEX",
            Mode::Junk => "JUNK",
            Mode::Wrap => "WRAP",
        }
    }

    /// Modes with lines (Line, Tab width).
    pub fn is_text(self) -> bool {
        matches!(self, Mode::Alpha | Mode::Wrap)
    }
}

/// One row of a Hex display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexRow {
    pub offset: usize,
    /// Up to 16 bytes (fewer on the last row, none past the end).
    pub bytes: Vec<u8>,
}

impl HexRow {
    /// `offset  hh .. hh  hh .. hh  glyphs` with `digits` offset digits;
    /// `mask` shows bytes outside 20..7F as periods.
    pub fn format(&self, digits: usize, mask: bool) -> String {
        layout::hex_cells(self.offset, &self.bytes, digits, mask, Charset::Utf8)
            .into_iter()
            .map(|(c, _)| c)
            .collect()
    }
}

/// Search hit state of a displayed cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    None,
    /// Another match of the search string on the page.
    Other,
    /// The current hit.
    Current,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewCell {
    pub ch: char,
    pub hit: Hit,
    /// Hex editor marks (all false outside the editor).
    pub edit: CellEdit,
}

/// A displayed row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewRow {
    /// File offset where the row starts.
    pub offset: usize,
    pub cells: Vec<ViewCell>,
}

impl ViewRow {
    pub fn text(&self) -> String {
        self.cells.iter().map(|c| c.ch).collect()
    }

    /// Display width in columns.
    pub fn width(&self) -> usize {
        self.cells.iter().map(|c| char_width(c.ch)).sum()
    }
}

/// The search state shown on the menu and used by the continue keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchState {
    /// The active search string, if any.
    pub spec: Option<SearchSpec>,
    /// The search string before it (Ctrl-Search toggles).
    pub previous: Option<SearchSpec>,
    /// Direction of the last search (the arrow on the menu).
    pub forward: bool,
    /// Range of the current hit.
    pub hit: Option<(usize, usize)>,
    /// Prompt settings: string type (F4) and case (F2).
    pub kind: SearchKind,
    pub case_insensitive: bool,
    /// F8: continue by pages of hits instead of hit by hit.
    pub page_hits: bool,
    /// `C`: the character set text is read in.
    pub charset: Charset,
}

impl Default for SearchState {
    fn default() -> SearchState {
        SearchState {
            spec: None,
            previous: None,
            forward: true,
            hit: None,
            kind: SearchKind::Text,
            case_insensitive: true,
            page_hits: false,
            charset: Charset::Utf8,
        }
    }
}

/// Work continued by [`Viewer::tick`].
#[derive(Debug, Clone)]
enum Pending {
    Search {
        spec: SearchSpec,
        forward: bool,
        pos: usize,
        /// Where it started (for the progress display).
        origin: usize,
    },
    GotoLine(u64),
}

/// True if `off` lies in one of the sorted, non-overlapping `ranges`.
fn in_ranges(ranges: &[(usize, usize)], off: usize) -> bool {
    let i = ranges.partition_point(|&(a, _)| a <= off);
    i > 0 && off < ranges[i - 1].1
}

/// A "keep going?" check that turns false after `d`.
pub fn deadline(d: Duration) -> impl FnMut() -> bool {
    let end = Instant::now() + d;
    move || Instant::now() < end
}

/// Tab widths cycled by the Tab key (3.8.2).
const TAB_WIDTHS: [usize; 5] = [2, 3, 4, 6, 8];

/// Default text area until the UI reports its size.
const DEFAULT_SIZE: (usize, usize) = (78, 20);

/// Time a key may spend on searching or indexing before the work becomes
/// pending (continued by [`Viewer::tick`]). At least one unit (a search
/// chunk, an index block) is always done.
pub const KEY_TIME: Duration = Duration::from_millis(8);

/// The viewer of one file.
pub struct Viewer {
    path: PathBuf,
    /// The path shown to the user if it differs from `path` (an archive
    /// whose listing is viewed from a temporary file, manual 3.8.7).
    shown: Option<PathBuf>,
    /// The viewed file is generated (an archive listing): always UTF-8.
    generated: bool,
    /// The viewed file is a read-only copy of an archive member: not
    /// edited.
    member: bool,
    src: Source,
    index: RefCell<LineIndex>,
    mode: Mode,
    prev_mode: Mode,
    /// Start of the top row.
    top: usize,
    /// Horizontal scroll in columns.
    left: usize,
    width: usize,
    height: usize,
    tab: usize,
    mask: bool,
    line_mode: bool,
    ruler: bool,
    /// Highlighted row in Line mode.
    cursor: usize,
    bookmarks: [Option<usize>; 10],
    search: SearchState,
    pending: Option<Pending>,
    message: Option<String>,
    prompt: Option<ViewerPrompt>,
    /// The hex editor, while it is open (see `hexedit`).
    edit: Option<HexEdit>,
    save_hooks: SaveHooks,
}

impl std::fmt::Debug for Viewer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Viewer")
            .field("path", &self.path)
            .field("len", &self.src.len())
            .field("mode", &self.mode)
            .field("top", &self.top)
            .finish_non_exhaustive()
    }
}

impl Viewer {
    /// Opens `path` (a regular file) in the mode chosen by display mode
    /// detection.
    pub fn open(path: &Path) -> io::Result<Viewer> {
        let src = Source::open(path)?;
        let len = src.len();
        let mut v = Viewer {
            path: path.to_path_buf(),
            shown: None,
            generated: false,
            member: false,
            src,
            index: RefCell::new(LineIndex::new(len)),
            mode: Mode::Alpha,
            prev_mode: Mode::Alpha,
            top: 0,
            left: 0,
            width: DEFAULT_SIZE.0,
            height: DEFAULT_SIZE.1,
            tab: 8,
            mask: false,
            line_mode: false,
            ruler: false,
            cursor: 0,
            bookmarks: [None; 10],
            search: SearchState::default(),
            pending: None,
            message: None,
            prompt: None,
            edit: None,
            save_hooks: SaveHooks::default(),
        };
        v.mode = v.detect_mode();
        v.prev_mode = v.mode;
        Ok(v)
    }

    /// Re-reads the file from disk (F3), keeping the position as far as
    /// possible.
    pub fn reload(&mut self) -> io::Result<()> {
        let src = Source::open(&self.path)?;
        self.index = RefCell::new(LineIndex::new(src.len()));
        self.src = src;
        self.pending = None;
        self.search.hit = None;
        let top = self.top;
        self.top = self.clamp_top(self.align(top));
        self.fix_cursor();
        Ok(())
    }

    // -- getters ------------------------------------------------------------

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The path to show in the title: [`Viewer::path`] unless set with
    /// [`Viewer::set_shown_path`].
    pub fn shown_path(&self) -> &Path {
        self.shown.as_deref().unwrap_or(&self.path)
    }

    /// Shows `p` instead of the viewed file's path.
    pub fn set_shown_path(&mut self, p: PathBuf) {
        self.shown = Some(p);
        self.generated = true;
        self.reread_search_strings();
    }

    /// Views a copy of an archive member, shown as `p` (its path in the
    /// archive); `listing`: the copy is shown as its archive listing.
    /// Not edited.
    pub fn set_member(&mut self, p: PathBuf, listing: bool) {
        self.shown = Some(p);
        self.generated = listing;
        self.member = true;
        self.reread_search_strings();
    }

    /// True for a copy of an archive member ([`Viewer::set_member`]).
    pub fn is_member(&self) -> bool {
        self.member
    }

    /// The character set the file is read in. A file shown under another
    /// path is a generated listing and always UTF-8.
    pub fn charset(&self) -> Charset {
        if self.generated {
            Charset::Utf8
        } else {
            self.search.charset
        }
    }

    /// Reads the file, and the search strings, in another character set.
    pub fn set_charset(&mut self, charset: Charset) {
        self.search.charset = charset;
        self.reread_search_strings();
    }

    /// Encodes the search strings in the character set of the file; one
    /// that the set cannot express is dropped.
    fn reread_search_strings(&mut self) {
        let charset = self.charset();
        let reread = |spec: &mut Option<SearchSpec>| {
            if let Some(s) = spec.take() {
                *spec = if s.charset == charset {
                    Some(s)
                } else {
                    SearchSpec::parse_in(&s.text, s.kind, s.case_insensitive, charset).ok()
                };
            }
        };
        reread(&mut self.search.spec);
        reread(&mut self.search.previous);
        self.search.hit = None;
        self.pending = None;
    }

    /// File size as mapped.
    pub fn len(&self) -> usize {
        self.src.len()
    }

    pub fn is_empty(&self) -> bool {
        self.src.len() == 0
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Start of the top row.
    pub fn top(&self) -> usize {
        self.top
    }

    /// Horizontal scroll (columns).
    pub fn left(&self) -> usize {
        self.left
    }

    pub fn tab_width(&self) -> usize {
        self.tab
    }

    pub fn mask(&self) -> bool {
        self.mask
    }

    pub fn line_mode(&self) -> bool {
        self.line_mode
    }

    pub fn ruler(&self) -> bool {
        self.ruler
    }

    /// Highlighted row in Line mode.
    pub fn cursor_row(&self) -> usize {
        self.cursor
    }

    pub fn search_state(&self) -> &SearchState {
        &self.search
    }

    /// Takes over search strings and settings (from the previous viewer
    /// session); the hit is not carried over.
    pub fn set_search_state(&mut self, mut st: SearchState) {
        st.hit = None;
        self.search = st;
        self.reread_search_strings();
    }

    /// Range of the current search hit.
    pub fn hit(&self) -> Option<(usize, usize)> {
        self.search.hit
    }

    /// Status message (cleared by the next key).
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    pub fn prompt(&self) -> Option<&ViewerPrompt> {
        self.prompt.as_ref()
    }

    /// True if the file changed size on disk since it was opened (F3
    /// reloads).
    pub fn changed_on_disk(&self) -> bool {
        self.src.changed()
    }

    /// Progress text of pending work, e.g. `Searching 42%`.
    pub fn pending_status(&self) -> Option<String> {
        let len = self.src.len().max(1);
        match &self.pending {
            Some(Pending::Search {
                forward,
                pos,
                origin,
                ..
            }) => {
                let done = pos.abs_diff(*origin);
                let total = if *forward {
                    len - origin.min(&len)
                } else {
                    *origin
                }
                .max(1);
                Some(format!("Searching {}%", done * 100 / total))
            }
            Some(Pending::GotoLine(_)) => {
                let done = self.index.borrow().indexed_to();
                Some(format!("Counting lines {}%", done * 100 / len))
            }
            None => None,
        }
    }

    /// Hex digits of the offset column.
    pub fn offset_digits(&self) -> usize {
        layout::offset_digits(self.src.len())
    }

    /// Number of lines, once the index is complete (see [`Viewer::tick`]).
    pub fn line_count(&self) -> Option<usize> {
        self.index.borrow().line_count(&self.src)
    }

    /// 1-based line number at `off`, if the line index already covers
    /// it. Read-only: the index grows by keys, [`Viewer::tick`] and
    /// [`Viewer::index_more`] only.
    pub fn line_number_at(&self, off: usize) -> Option<u64> {
        self.index
            .borrow()
            .ends_before(&self.src, off)
            .map(|n| n + 1)
    }

    /// Text of line `n` (0-based) without its line end, invalid UTF-8 as
    /// U+FFFD, at most [`LINE_CAP`] bytes; empty past the end. Indexes the
    /// file up to that line (unbounded; the UI uses offsets instead).
    pub fn line(&self, n: usize) -> String {
        let Some(start) = self.line_start_sync(n as u64) else {
            return String::new();
        };
        self.charset()
            .decode_text(layout::line_bytes(&self.src, start))
    }

    fn line_start_sync(&self, n: u64) -> Option<usize> {
        let mut idx = self.index.borrow_mut();
        loop {
            if let Some(s) = idx.line_start(&self.src, n) {
                return Some(s);
            }
            if idx.complete() || !idx.step(&self.src, index::BLOCK) {
                return None;
            }
        }
    }

    /// Hex row `row` (bytes `row * 16 ..`).
    pub fn hex_row(&self, row: usize) -> HexRow {
        let offset = row.saturating_mul(layout::HEX_BYTES);
        HexRow {
            offset,
            bytes: self
                .src
                .get(offset, offset.saturating_add(layout::HEX_BYTES))
                .to_vec(),
        }
    }

    // -- layout -------------------------------------------------------------

    fn params(&self, width: usize) -> Params {
        Params {
            mode: self.mode,
            width,
            tab: self.tab,
            mask: self.mask,
            digits: self.offset_digits(),
            charset: self.charset(),
        }
    }

    fn p(&self) -> Params {
        self.params(self.width)
    }

    fn align(&self, off: usize) -> usize {
        layout::align(&self.src, &self.p(), off)
    }

    fn next_row(&self, start: usize) -> Option<usize> {
        layout::next(&self.src, &self.p(), start)
    }

    fn prev_row(&self, start: usize) -> Option<usize> {
        layout::prev(&self.src, &self.p(), start)
    }

    /// Size of the text area (columns, rows).
    pub fn set_size(&mut self, width: usize, height: usize) {
        let (w, h) = (width.max(1), height.max(1));
        if (w, h) == (self.width, self.height) {
            return;
        }
        self.width = w;
        self.height = h;
        if self.edit.is_some() {
            // The page being edited stays where it is.
            self.fix_edit_cursor();
            return;
        }
        let top = self.align(self.top);
        self.top = self.clamp_top(top);
        if !self.mode_scrolls_horizontally() {
            self.left = 0;
        }
        self.fix_cursor();
    }

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// The rows of a `width` x `height` text area from the top row, with
    /// search hits marked.
    pub fn rows(&self, width: usize, height: usize) -> Vec<ViewRow> {
        self.rows_impl(width, height, None)
    }

    /// [`Viewer::rows`] cut to what a `width` columns wide window shows at
    /// the current horizontal scroll (cells past `left + width` columns
    /// are dropped before hits are marked). The renderer uses this.
    pub fn rows_visible(&self, width: usize, height: usize) -> Vec<ViewRow> {
        let limit = if self.mode_scrolls_horizontally() {
            self.left + width
        } else {
            width
        };
        self.rows_impl(width, height, Some(limit))
    }

    fn rows_impl(&self, width: usize, height: usize, col_limit: Option<usize>) -> Vec<ViewRow> {
        let p = self.params(width.max(1));
        if self.src.safe_len() == 0 {
            return Vec::new();
        }
        let mut starts = Vec::with_capacity(height);
        let mut s = layout::align(&self.src, &p, self.top);
        for _ in 0..height {
            starts.push(s);
            match layout::next(&self.src, &p, s) {
                Some(n) => s = n,
                None => break,
            }
        }
        let page_end = if starts.len() == height {
            s
        } else {
            self.src.safe_len()
        };
        // Sorted, non-overlapping; bounded by the bytes of the page.
        let hits = match &self.search.spec {
            Some(spec) if !starts.is_empty() => search::matches_in(
                &self.src,
                spec,
                starts[0],
                page_end.max(starts[0] + 1),
                usize::MAX,
            ),
            _ => Vec::new(),
        };
        let current = self.search.hit;
        let editing = self.edit.is_some() && self.mode == Mode::Hex;
        starts
            .iter()
            .map(|&start| {
                let mut cells = if editing {
                    self.edit_cells(start)
                } else {
                    layout::cells(&self.src, &p, start)
                };
                let mut marks = if editing {
                    self.edit_marks(&cells, start)
                } else {
                    Vec::new()
                };
                if let Some(limit) = col_limit {
                    let mut col = 0;
                    let keep = cells
                        .iter()
                        .position(|&(c, _)| {
                            col += char_width(c);
                            col > limit
                        })
                        .unwrap_or(cells.len());
                    cells.truncate(keep);
                    marks.truncate(keep);
                }
                let cells = cells
                    .into_iter()
                    .enumerate()
                    .map(|(i, (ch, off))| {
                        let hit = if off == layout::NO_OFFSET {
                            Hit::None
                        } else if current.is_some_and(|(a, b)| off >= a && off < b) {
                            Hit::Current
                        } else if in_ranges(&hits, off) {
                            Hit::Other
                        } else {
                            Hit::None
                        };
                        let edit = marks.get(i).copied().unwrap_or_default();
                        ViewCell { ch, hit, edit }
                    })
                    .collect();
                ViewRow {
                    offset: start,
                    cells,
                }
            })
            .collect()
    }

    /// Row starts of the current page.
    fn page_starts(&self) -> Vec<usize> {
        if self.src.safe_len() == 0 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(self.height);
        let mut s = self.top;
        for _ in 0..self.height {
            out.push(s);
            match self.next_row(s) {
                Some(n) => s = n,
                None => break,
            }
        }
        out
    }

    /// First offset after the current page.
    pub fn page_end(&self) -> usize {
        let starts = self.page_starts();
        match starts.last() {
            Some(&last) if starts.len() == self.height => {
                self.next_row(last).unwrap_or(self.src.safe_len())
            }
            _ => self.src.safe_len(),
        }
    }

    /// Offset of the highlighted row (Line mode) or the top row.
    pub fn cursor_offset(&self) -> usize {
        let mut s = self.top;
        for _ in 0..self.cursor {
            match self.next_row(s) {
                Some(n) => s = n,
                None => break,
            }
        }
        s
    }

    // -- modes and display options ------------------------------------------

    fn detect_mode(&self) -> Mode {
        let sample = self.src.get(0, 4096);
        // NUL bytes, or more than 10 % (and more than 2) other control
        // characters than tab, line ends, form feed and escape.
        let controls = sample
            .iter()
            .filter(|&&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0C | 0x1B))
            .count();
        let binary = sample.contains(&0) || (controls > 2 && controls * 10 > sample.len());
        if binary {
            Mode::Hex
        } else {
            Mode::Alpha
        }
    }

    /// Switches the display mode (`Auto`: detect). The top row stays at
    /// the same place in the file.
    pub fn set_mode(&mut self, mode: Mode) {
        let mode = if mode == Mode::Auto {
            self.detect_mode()
        } else {
            mode
        };
        if mode != self.mode {
            self.prev_mode = self.mode;
            self.mode = mode;
        }
        if !self.mode.is_text() {
            self.line_mode = false;
            self.cursor = 0;
        }
        if !self.mode_scrolls_horizontally() {
            self.left = 0;
        }
        let top = self.align(self.top);
        self.top = self.clamp_top(top);
        self.fix_cursor();
    }

    /// The mode key for `mode`: switch to it, or back to the previous mode
    /// if it is already active (3.8.1).
    pub fn toggle_mode(&mut self, mode: Mode) {
        if self.mode == mode {
            self.set_mode(self.prev_mode);
        } else {
            self.set_mode(mode);
        }
    }

    fn mode_scrolls_horizontally(&self) -> bool {
        matches!(self.mode, Mode::Alpha | Mode::Hex)
    }

    pub fn set_tab_width(&mut self, tab: usize) {
        self.tab = tab.max(1);
        self.refresh_layout();
    }

    /// Tab: the next of 2, 3, 4, 6, 8.
    pub fn cycle_tab_width(&mut self) {
        let i = TAB_WIDTHS
            .iter()
            .position(|&t| t == self.tab)
            .map_or(0, |i| (i + 1) % TAB_WIDTHS.len());
        self.set_tab_width(TAB_WIDTHS[i]);
    }

    pub fn set_mask(&mut self, mask: bool) {
        self.mask = mask;
        self.refresh_layout();
    }

    pub fn set_ruler(&mut self, ruler: bool) {
        self.ruler = ruler;
    }

    /// Line mode (Alpha and Wrap only); false if not available.
    pub fn set_line_mode(&mut self, on: bool) -> bool {
        if on && !self.mode.is_text() {
            return false;
        }
        self.line_mode = on;
        self.cursor = 0;
        if on && self.pending.is_none() {
            self.work(&mut deadline(KEY_TIME));
        }
        true
    }

    fn refresh_layout(&mut self) {
        let top = self.align(self.top);
        self.top = self.clamp_top(top);
    }

    // -- vertical movement --------------------------------------------------

    /// The top row of the last page (the last row at the bottom).
    fn max_top(&self) -> usize {
        let len = self.src.safe_len();
        if len == 0 {
            return 0;
        }
        let mut t = self.align(len - 1);
        for _ in 1..self.height {
            match self.prev_row(t) {
                Some(p) => t = p,
                None => break,
            }
        }
        t
    }

    fn clamp_top(&self, top: usize) -> usize {
        top.min(self.max_top())
    }

    /// Scrolls `delta` rows (negative: up), stopping at the first page and
    /// the last page.
    pub fn scroll(&mut self, delta: isize) {
        if delta > 0 {
            // Row starts from the top; the top may move as far as a full
            // page still follows it.
            let n = delta as usize;
            let mut starts = vec![self.top];
            let mut s = self.top;
            while starts.len() < n + self.height {
                match self.next_row(s) {
                    Some(x) => {
                        s = x;
                        starts.push(x);
                    }
                    None => break,
                }
            }
            let i = n.min(starts.len().saturating_sub(self.height));
            self.top = starts[i];
        } else {
            for _ in 0..delta.unsigned_abs() {
                match self.prev_row(self.top) {
                    Some(p) => self.top = p,
                    None => break,
                }
            }
        }
        self.fix_cursor();
    }

    /// Number of rows on the current page.
    fn page_len(&self) -> usize {
        self.page_starts().len().max(1)
    }

    fn fix_cursor(&mut self) {
        let n = self.page_len();
        self.cursor = self.cursor.min(n - 1);
    }

    pub fn home(&mut self) {
        self.top = 0;
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.top = self.max_top();
        self.cursor = if self.line_mode {
            self.page_len() - 1
        } else {
            0
        };
    }

    /// Up / Down: in Line mode the highlight moves first; once it sits on
    /// the first or last visible line, the text scrolls instead.
    pub fn line_up(&mut self) {
        if self.line_mode && self.cursor > 0 {
            self.cursor -= 1;
        } else {
            self.scroll(-1);
        }
    }

    pub fn line_down(&mut self) {
        if self.line_mode && self.cursor + 1 < self.page_len() {
            self.cursor += 1;
        } else {
            self.scroll(1);
            if self.line_mode {
                self.cursor = self.page_len() - 1;
            }
        }
    }

    /// PgUp / PgDn: in Line mode the highlight first jumps to the first or
    /// last visible line.
    pub fn page_up(&mut self) {
        if self.line_mode && self.cursor > 0 {
            self.cursor = 0;
        } else {
            self.scroll(-(self.height as isize));
        }
    }

    pub fn page_down(&mut self) {
        let last = self.page_len() - 1;
        if self.line_mode && self.cursor < last {
            self.cursor = last;
        } else {
            self.scroll(self.height as isize);
            if self.line_mode {
                self.cursor = self.page_len() - 1;
            }
        }
    }

    /// Ctrl-Up / Ctrl-Down (Line mode): the text scrolls under a fixed
    /// highlight, which is pushed along only at the first or last visible
    /// line.
    pub fn scroll_keep_line(&mut self, down: bool) {
        let before = self.top;
        if down {
            self.scroll(1);
            if self.top != before && self.cursor > 0 {
                self.cursor -= 1;
            }
        } else {
            self.scroll(-1);
            if self.top != before && self.cursor + 1 < self.page_len() {
                self.cursor += 1;
            }
        }
        self.fix_cursor();
    }

    /// Ctrl-PgUp / Ctrl-PgDn (Line mode): scroll so the highlighted line
    /// goes to the bottom / top of the window, then by pages.
    pub fn page_keep_line(&mut self, down: bool) {
        if down {
            if self.cursor > 0 {
                let c = self.cursor;
                self.scroll(c as isize);
                self.cursor = 0;
            } else {
                self.scroll(self.height as isize);
            }
        } else {
            let last = self.height - 1;
            if self.cursor < last {
                let c = self.cursor;
                let before = self.top;
                self.scroll(-((last - c) as isize));
                let moved = self.rows_between(self.top, before);
                self.cursor = c + moved;
            } else {
                self.scroll(-(self.height as isize));
            }
        }
        self.fix_cursor();
    }

    /// Rows from `a` down to `b` (a <= b), bounded by the window height.
    fn rows_between(&self, a: usize, b: usize) -> usize {
        let mut s = a;
        let mut n = 0;
        while s < b && n < self.height {
            match self.next_row(s) {
                Some(x) => s = x,
                None => break,
            }
            n += 1;
        }
        n
    }

    /// Numpad-5 in Line mode: the highlighted line to the middle.
    pub fn center_line(&mut self) {
        let mid = self.height / 2;
        if self.cursor > mid {
            let d = self.cursor - mid;
            let before = self.top;
            self.scroll(d as isize);
            let moved = self.rows_between(before, self.top);
            self.cursor -= moved;
        } else if self.cursor < mid {
            let d = mid - self.cursor;
            let before = self.top;
            self.scroll(-(d as isize));
            let moved = self.rows_between(self.top, before);
            self.cursor += moved;
        }
        self.fix_cursor();
    }

    /// Jumps to `tenths` x 10 % of the file.
    pub fn goto_percent(&mut self, percent: usize) {
        let off = (self.src.len() as u128 * percent.min(100) as u128 / 100) as usize;
        self.goto_offset(off);
    }

    /// Shows the row containing `off` at the top (or the last page).
    pub fn goto_offset(&mut self, off: usize) {
        let row = self.align(off);
        self.top = self.clamp_top(row);
        self.cursor = if self.line_mode {
            self.rows_between(self.top, row)
        } else {
            0
        };
        self.fix_cursor();
    }

    /// Goes to line `n` (1-based), indexing as far as needed (unbounded).
    pub fn goto_line(&mut self, n: u64) {
        let target = n.max(1) - 1;
        let off = match self.line_start_sync(target) {
            Some(s) => s,
            None => self.src.safe_len(),
        };
        self.goto_offset(off);
    }

    /// Goes to line `n` (1-based) if the index reaches it within the key
    /// budget, else leaves it pending.
    fn start_goto_line(&mut self, n: u64) {
        self.pending = Some(Pending::GotoLine(n.max(1)));
        self.work(&mut deadline(KEY_TIME));
    }

    // -- horizontal movement ------------------------------------------------

    /// Widest row of the current page (layout only, no hit marking).
    fn page_width(&self) -> usize {
        let p = self.p();
        self.page_starts()
            .iter()
            .map(|&s| {
                layout::cells(&self.src, &p, s)
                    .iter()
                    .map(|&(c, _)| char_width(c))
                    .sum::<usize>()
            })
            .max()
            .unwrap_or(0)
    }

    /// Left / Right (2 columns), Ctrl-Left / Ctrl-Right (20 columns).
    pub fn hscroll(&mut self, delta: isize) {
        if !self.mode_scrolls_horizontally() {
            return;
        }
        if delta < 0 {
            self.left = self.left.saturating_sub(delta.unsigned_abs());
        } else {
            let max = self.page_width().saturating_sub(self.width);
            self.left = (self.left + delta as usize).min(max.max(self.left));
        }
    }

    /// Ctrl-Home / Ctrl-End: the leftmost / rightmost character of the
    /// page visible.
    pub fn hscroll_edge(&mut self, right: bool) {
        if !self.mode_scrolls_horizontally() {
            return;
        }
        self.left = if right {
            self.page_width().saturating_sub(self.width)
        } else {
            0
        };
    }

    // -- bookmarks ----------------------------------------------------------

    /// Ctrl-0..9: remembers the highlighted row (Line mode) or the top
    /// row.
    pub fn set_bookmark(&mut self, n: u8) {
        let off = self.cursor_offset();
        if let Some(b) = self.bookmarks.get_mut(n as usize) {
            *b = Some(off);
        }
    }

    /// Alt-0..9: goes to the bookmark; false if it is not set.
    pub fn goto_bookmark(&mut self, n: u8) -> bool {
        match self.bookmarks.get(n as usize).copied().flatten() {
            Some(off) => {
                self.goto_offset(off);
                true
            }
            None => false,
        }
    }

    // -- searching ----------------------------------------------------------

    /// Searches `needle` (plain bytes) from `from`: forward the first
    /// match at or after it, backward the last match before it. Moves to
    /// the hit. Runs to the end (unbounded); the UI uses bounded steps.
    pub fn find(
        &mut self,
        needle: &[u8],
        from: usize,
        forward: bool,
        case_insensitive: bool,
    ) -> Option<usize> {
        if needle.is_empty() {
            return None;
        }
        let spec = SearchSpec::bytes(needle, case_insensitive);
        self.search(&spec, from, forward)
    }

    /// [`Viewer::find`] with a parsed search string.
    pub fn search(&mut self, spec: &SearchSpec, from: usize, forward: bool) -> Option<usize> {
        self.search.spec = Some(spec.clone());
        self.search.forward = forward;
        let mut pos = from;
        loop {
            let step = if forward {
                search::step_forward(&self.src, spec, pos)
            } else {
                search::step_backward(&self.src, spec, pos)
            };
            match step {
                search::Step::Found(s, e) => {
                    self.show_hit(s, e);
                    return Some(s);
                }
                search::Step::Continue(p) => pos = p,
                search::Step::NotFound => return None,
            }
        }
    }

    fn show_hit(&mut self, s: usize, e: usize) {
        self.search.hit = Some((s, e));
        let row = self.align(s);
        let visible = row >= self.top && row < self.page_end();
        if !visible {
            self.top = self.clamp_top(row);
        }
        if self.line_mode {
            self.cursor = self.rows_between(self.top, row);
            self.fix_cursor();
        }
    }

    /// Starts a bounded search with the active string: work for up to
    /// [`KEY_TIME`] now, the rest by [`Viewer::tick`].
    fn start_search(&mut self, from: usize, forward: bool) {
        let Some(spec) = self.search.spec.clone() else {
            return;
        };
        self.begin_search(&spec, from, forward);
        self.work(&mut deadline(KEY_TIME));
    }

    /// Makes `spec` the active search string and leaves a search from
    /// `from` pending, without doing any of it ([`Viewer::work`] does).
    pub fn begin_search(&mut self, spec: &SearchSpec, from: usize, forward: bool) {
        self.search.spec = Some(spec.clone());
        self.search.forward = forward;
        self.pending = Some(Pending::Search {
            spec: spec.clone(),
            forward,
            pos: from,
            origin: from,
        });
    }

    /// Continues pending work for at most `max` (UI timer).
    pub fn tick(&mut self, max: Duration) -> bool {
        self.work(&mut deadline(max))
    }

    /// Does one unit of the pending work (a search chunk, an index block),
    /// then more while `more()` says so. Without pending work it only
    /// extends the line index to the highlighted row in Line mode (the
    /// line number display); otherwise nothing is indexed (on demand
    /// only). True if the display may have changed.
    pub fn work(&mut self, more: &mut dyn FnMut() -> bool) -> bool {
        match self.pending.take() {
            Some(Pending::Search {
                spec,
                forward,
                mut pos,
                origin,
            }) => loop {
                let step = if forward {
                    search::step_forward(&self.src, &spec, pos)
                } else {
                    search::step_backward(&self.src, &spec, pos)
                };
                match step {
                    search::Step::Found(s, e) => {
                        self.show_hit(s, e);
                        return true;
                    }
                    search::Step::NotFound => {
                        self.message = Some(format!("Not found: {}", spec.text));
                        return true;
                    }
                    search::Step::Continue(p) => {
                        pos = p;
                        if !more() {
                            self.pending = Some(Pending::Search {
                                spec,
                                forward,
                                pos,
                                origin,
                            });
                            return true;
                        }
                    }
                }
            },
            Some(Pending::GotoLine(n)) => loop {
                let target = n - 1;
                let (found, complete) = {
                    let idx = self.index.borrow();
                    (idx.line_start(&self.src, target), idx.complete())
                };
                if let Some(off) = found {
                    self.goto_offset(off);
                    return true;
                }
                if complete {
                    let len = self.src.safe_len();
                    self.goto_offset(len);
                    self.message = Some(format!("Line {n} is past the end"));
                    return true;
                }
                self.index.borrow_mut().step(&self.src, index::BLOCK);
                if !more() {
                    self.pending = Some(Pending::GotoLine(n));
                    return true;
                }
            },
            None => {
                if !self.line_mode {
                    return false;
                }
                let target = self.cursor_offset();
                let mut any = false;
                loop {
                    let mut idx = self.index.borrow_mut();
                    if idx.complete() || idx.indexed_to() >= target {
                        return any;
                    }
                    idx.step(&self.src, index::BLOCK);
                    any = true;
                    drop(idx);
                    if !more() {
                        return any;
                    }
                }
            }
        }
    }

    /// Indexes the file on demand: one 64 KiB block, then more while
    /// `more()` says so. True if the index grew. ([`Viewer::line_count`]
    /// is known once it is complete.)
    pub fn index_more(&mut self, more: &mut dyn FnMut() -> bool) -> bool {
        let mut idx = self.index.borrow_mut();
        let mut any = false;
        while !idx.complete() {
            idx.step(&self.src, index::BLOCK);
            any = true;
            if !more() {
                break;
            }
        }
        any
    }

    /// Bytes covered by the line index (test hook).
    #[doc(hidden)]
    pub fn indexed_bytes(&self) -> usize {
        self.index.borrow().indexed_to()
    }

    /// Where a pending search continues (test hook).
    #[doc(hidden)]
    pub fn pending_position(&self) -> Option<usize> {
        match &self.pending {
            Some(Pending::Search { pos, .. }) => Some(*pos),
            _ => None,
        }
    }

    /// Number of file size checks so far (test hook).
    #[doc(hidden)]
    pub fn fstat_count(&self) -> u64 {
        self.src.fstat_count()
    }

    /// True while a search or goto runs in steps.
    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Reads one byte of the map without the size check (test hook for
    /// the SIGBUS backstop).
    #[doc(hidden)]
    pub fn debug_read_unchecked(&self, off: usize) -> u8 {
        self.src.read_unchecked(off)
    }
}
