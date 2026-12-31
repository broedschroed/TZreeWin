// SPDX-License-Identifier: GPL-3.0-or-later

//! The two bottom lines: the Normal command menu of the Directory or File
//! Window (1.0, "Menu of Commands"), or instead an open input prompt with
//! its cursor, a one-key menu such as the quit confirmation, or a status
//! message.
//!
//! While Ctrl or Alt is held, the lines list that modifier's commands.
//! Only commands bound in the v1 keymap are listed (`docs/keymap-v1.md`).

use tzw_core::app::{
    FilterOption, HistoryRow, LogEntryKind, LogList, PromptKind, ASK_EACH_LABEL, ASK_EACH_MENU,
    RUN_MENU,
};
use tzw_core::input::InputLine;
use tzw_core::keys::Window;

use super::{Held, Renderer};
use crate::grid::{char_width, keep_end, keep_start, str_width, Grid, Palette, Style};

/// Menu item: highlighted key, then the rest of the text.
pub(super) type Item = (&'static str, &'static str);

const DIR_MENU: [&[Item]; 2] = [
    &[
        ("B", "ranch"),
        ("C", "ompare"),
        ("E", "dit"),
        ("F", "ilter"),
        ("G", "lobal"),
        ("I", "nvert"),
        ("O", "penFM"),
        ("Q", "uit"),
        ("S", "howall"),
        ("T", "ag"),
        ("U", "ntag"),
        ("*", " log"),
        // Last: shown only in a wide window.
        ("N", "ew date"),
    ],
    &[
        ("M", "kdir"),
        ("R", "ename"),
        ("D", "el"),
        ("A", "ttrib"),
        ("\\", " treespec"),
        ("|", " spell"),
        ("F3", " refresh"),
        ("F8", " split"),
        ("L", "og"),
        ("<>", " drive"),
        ("X", " execute"),
    ],
];

const FILE_MENU: [&[Item]; 2] = [
    &[
        ("A", "ttrib"),
        ("C", "opy"),
        ("D", "elete"),
        ("E", "dit"),
        ("F", "ilter"),
        ("I", "nvert"),
        ("M", "ove"),
        ("O", "pen"),
        ("Q", "uit"),
        ("R", "ename"),
        ("T", "ag"),
        ("U", "ntag"),
        ("V", "iew"),
        ("X", " execute"),
    ],
    &[
        ("Enter/Esc", " dirs"),
        ("S-F5", " archive"),
        ("\\", " treespec"),
        ("|", " spell"),
        ("F3", " refresh"),
        ("F8", " split"),
        ("L", "og"),
        ("<>", " drive"),
        ("N", "ew date"),
        // Last: shown only in a wide window.
        ("J", " compare"),
    ],
];

const DIR_CTRL: [&[Item]; 2] = [
    &[
        ("B/S/G", " tagged"),
        ("F", " last filter"),
        ("H", "idden"),
        ("I", "nvert all"),
        ("T/U", " all"),
        ("\\", " last spec"),
    ],
    &[
        ("Enter", " tags-only"),
        ("F7/F8/F9", " tag/untag/invert branch"),
        ("Tab/Home/End", " level"),
    ],
];

const DIR_ALT: [&[Item]; 2] = [
    &[
        ("A", "ttrib"),
        ("E", "dit (alternate)"),
        ("F", "ile display"),
        ("G", "raft"),
        ("M", "irror"),
        ("P", "rune"),
        ("R", "elease drive"),
        ("S", "ort"),
        ("T", "erminal here"),
        ("X", " execute in terminal"),
    ],
    &[("C", "ompare branch")],
];

const FILE_CTRL: [&[Item]; 2] = [
    &[
        ("", "Tagged:"),
        ("A", "ttrib"),
        ("C", "opy"),
        ("D", "elete"),
        ("E", "dit"),
        ("M", "ove"),
        ("O", "pen"),
        ("R", "ename"),
        ("S", "earch"),
        ("N", "ew date"),
    ],
    &[
        ("T/U", " all"),
        ("H", "idden"),
        ("F", " last"),
        ("I", "nvert"),
        ("Enter", " tags-only"),
        ("F5", " pack"),
        ("\\", " spec"),
        // Last: shown only in a wide window.
        ("J", " compare"),
    ],
];

const FILE_ALT: [&[Item]; 2] = [
    &[
        ("C", "opy with paths"),
        ("E", "dit (alternate)"),
        ("M", "ove with paths"),
        ("O", "pen"),
        ("R", "elease drive"),
        ("S", "ort"),
        ("T", "ag"),
        ("U", "ntag"),
        ("X", " execute in terminal"),
    ],
    &[
        ("F5", " open archive"),
        ("F", "ile display"),
        ("D", "uplicates (compare filter)"),
        ("J", " compare (alt)"),
    ],
];

// Inside an archive: only what works there. Nothing is listed that the
// archive refuses ("Not available inside an archive").
const ARC_DIR: [&[Item]; 2] = [
    &[
        ("Enter", " files"),
        ("B", "ranch"),
        ("S", "howall"),
        ("G", "lobal"),
        ("C", " extract"),
        ("F", "ilter"),
        ("I", "nvert"),
        ("T", "ag"),
    ],
    &[
        ("U", "ntag"),
        ("Esc", " leave archive"),
        ("|", " spell"),
        ("F3", " refresh"),
        ("/", " statistics"),
        ("Q", "uit"),
    ],
];

const ARC_FILE: [&[Item]; 2] = [
    &[
        ("C", " extract"),
        ("V", "iew"),
        ("O", "pen"),
        ("F", "ilter"),
        ("I", "nvert"),
        ("T", "ag"),
        ("U", "ntag"),
        ("Q", "uit"),
    ],
    &[
        ("Esc", " dirs"),
        ("|", " spell"),
        ("F3", " refresh"),
        ("/", " statistics"),
    ],
];

const ARC_DIR_CTRL: [&[Item]; 2] = [
    &[
        ("B/S/G", " tagged"),
        ("F", " last filter"),
        ("H", "idden"),
        ("I", "nvert all"),
        ("T/U", " all"),
    ],
    &[
        ("Enter", " tags-only"),
        ("F7/F8/F9", " tag/untag/invert branch"),
        ("Tab/Home/End", " level"),
    ],
];

const ARC_DIR_ALT: [&[Item]; 2] = [
    &[
        ("C", " extract with paths"),
        ("F", "ile display"),
        ("S", "ort"),
    ],
    &[],
];

const ARC_FILE_CTRL: [&[Item]; 2] = [
    &[
        ("C", " extract tagged"),
        ("T/U", " all"),
        ("H", "idden"),
        ("F", " last"),
        ("I", "nvert"),
        ("Enter", " tags-only"),
    ],
    &[],
];

const ARC_FILE_ALT: [&[Item]; 2] = [
    &[
        ("C", " extract with paths"),
        ("O", "pen"),
        ("S", "ort"),
        ("T", "ag"),
        ("U", "ntag"),
        ("F", "ile display"),
    ],
    &[],
];

/// Width of the menu titles (`DIR`, `FILE`, `COMMANDS`).
const TITLE_W: usize = 10;

impl Renderer<'_> {
    pub(super) fn bottom_lines(&mut self) {
        let r1 = self.lay.rows - 2;
        let r2 = self.lay.rows - 1;
        if self.app.is_busy() {
            self.busy_bottom_lines(true);
            return;
        }
        if let Some(PromptKind::Prune { unlogged }) = self.app.prompt().map(|p| p.kind) {
            self.prune_lines(r1, r2, unlogged);
            return;
        }
        if let Some((label, line)) = self.app.input() {
            if let Some(list) = self.app.log_list() {
                self.log_list_box(r1, list);
            }
            let history = self.app.history_window();
            if let Some((entries, selected)) = &history {
                self.history_box(r1, entries, *selected);
            }
            self.input_line(r1, &label, line);
            let hint = match self.app.prompt().map(|p| p.kind) {
                _ if history.is_some() => {
                    "Enter take  Esc close  Ins mark  Del remove  Ctrl-letter bookmark  + append"
                }
                Some(PromptKind::OpDest | PromptKind::GraftDest | PromptKind::CompareDest) => {
                    "Enter accept  Esc cancel  F2 browse  Up/Down/F3 history  Tab/Shift-Tab dirs"
                }
                Some(PromptKind::MirrorDest { .. }) => {
                    "Enter  Esc cancel  F2 browse  F4 replace: Older Diff Always neVer  Tab dirs"
                }
                Some(PromptKind::Treespec { .. }) => {
                    "Enter accept  Esc cancel  F2 browse  Up/Down history"
                }
                Some(PromptKind::Log) => {
                    "Up/Down choose  Enter log  Esc cancel  F2 browse  F3 last  path, smb:// or sftp://"
                }
                Some(PromptKind::Attributes) => {
                    "Enter accept  Esc cancel  Up/Down/F3 history  octal (644) or +x go-w u=rw,go=r"
                }
                Some(PromptKind::NewDate) => {
                    "Enter/Esc  Up/Dn history  F5 last  F6 now  Tab own  F7 times  F8 other  F9 mode"
                }
                Some(PromptKind::CompareFilterOptions { .. }) => {
                    "Enter accept   Esc cancel   sizes this far apart count as equal: 0, 512, 4K, 2M"
                }
                Some(PromptKind::CompareFiles { .. }) => {
                    "Enter accept   Esc cancel   Up/Down/F3 history   Tab/Shift-Tab files"
                }
                Some(PromptKind::MakeDir) => {
                    "Enter accept   Esc cancel   / or \\ separate levels"
                }
                Some(PromptKind::PackName) => {
                    "Enter accept   Esc cancel   Tab/Shift-Tab type: .zip .tar .tar.gz .tar.xz .tar.bz2 .7z"
                }
                // Tab builds filters from the highlighted file.
                Some(PromptKind::Filter { .. }) if self.app.cursor().file.is_some() => {
                    "Enter  Esc cancel  Up/Down history  F2 case sensitive  F4 current  Tab suggest"
                }
                Some(PromptKind::Filter { .. }) => {
                    "Enter accept   Esc cancel   Up/Down history   F2 case sensitive   F4 current"
                }
                Some(PromptKind::TaggedSearch { .. }) => {
                    "Enter Esc  F2 case  F4 text/hex/unicode  F5 all/first/last  F6 KB  F7 charset"
                }
                Some(PromptKind::Rename) if self.app.case_edit_active() => {
                    "Enter  Esc  Up/Down history  Tab case (Ctrl: ext)  F4 preview  mask or \"old\"new\""
                }
                Some(PromptKind::Rename) => {
                    "Enter  Esc  Up/Down history  F4 preview  mask (* ? <>) or \"old\"new\"codes"
                }
                // Tab changes the case of a single name only.
                Some(PromptKind::OpAs) if self.app.case_edit_active() => {
                    "Enter new name   Tab Case   F3 Last"
                }
                Some(PromptKind::OpAs) => "Enter filename mask   F3 Last",
                _ => "Enter accept   Esc cancel   Up/Down history",
            };
            self.text(r2, hint);
            return;
        }
        if let Some(p) = self.app.prompt() {
            let w = self.lay.cols;
            let label = fit_prompt_label(p.kind, &p.label(), w);
            self.g.put_str(r1, 0, w, &label, self.pal.title);
            if let PromptKind::CompareOptions { criteria } = p.kind {
                self.compare_keys(r2, criteria.case_sensitive);
                return;
            }
            if p.kind == PromptKind::CompareFilterMenu {
                self.compare_filter_keys(r2);
                return;
            }
            let hint = match p.kind {
                PromptKind::QuitConfirm => "Y or Q quits, any other key cancels",
                PromptKind::MakePath
                | PromptKind::FileExists
                | PromptKind::ConfirmMany { .. }
                | PromptKind::DeleteConfirm
                | PromptKind::DirDelete
                | PromptKind::ReleaseDrive { unmount: false }
                | PromptKind::ArchiveExists => {
                    "Y yes   N or Esc cancel"
                }
                PromptKind::ReleaseDrive { unmount: true } => {
                    "Y release and unmount   N release only   Esc cancel"
                }
                PromptKind::SourcePaths { .. } => {
                    "F full  C current  R relative  P cycle  Enter accept  Esc cancel"
                }
                PromptKind::ExtractPaths { .. } => {
                    "C current (with its name)  R relative  P cycle  Enter accept  Esc cancel"
                }
                PromptKind::ReplaceMenu => {
                    "Y replace  N/Enter keep (stay tagged)  D diff  O older  V never  R rename seq  Esc cancel"
                }
                PromptKind::IntoItself => "R copy as name(2)   Esc cancel",
                PromptKind::CompareFilterOptions {
                    option: FilterOption::ZeroBytes(_),
                } => "Y list them too   N leave them out   Esc cancel",
                PromptKind::RunConfirm => "Y run   N or Esc cancel",
                PromptKind::AskEach => "Y yes   N skip this file   A yes to all that are left   Esc cancel all",
                _ => "Press the highlighted letter   Esc cancel",
            };
            self.text(r2, hint);
            return;
        }
        let file = matches!(self.app.window(), Window::File(_));
        let (title1, menu) = if self.app.in_archive() {
            match (self.ctx.held, file) {
                (None, false) => ("ARCHIVE", ARC_DIR),
                (None, true) => ("ARCHIVE", ARC_FILE),
                (Some(Held::Ctrl), false) => ("CTRL ARC", ARC_DIR_CTRL),
                (Some(Held::Ctrl), true) => ("CTRL ARC", ARC_FILE_CTRL),
                (Some(Held::Alt), false) => ("ALT ARC", ARC_DIR_ALT),
                (Some(Held::Alt), true) => ("ALT ARC", ARC_FILE_ALT),
            }
        } else {
            match (self.ctx.held, file) {
                (None, false) => ("DIR", DIR_MENU),
                (None, true) => ("FILE", FILE_MENU),
                (Some(Held::Ctrl), false) => ("CTRL DIR", DIR_CTRL),
                (Some(Held::Ctrl), true) => ("CTRL FILE", FILE_CTRL),
                (Some(Held::Alt), false) => ("ALT DIR", DIR_ALT),
                (Some(Held::Alt), true) => ("ALT FILE", FILE_ALT),
            }
        };
        // A held modifier's menu goes before a status message.
        // A message that fits in the statistics panel stays out of the menu.
        let in_panel = self.panel_message().is_some();
        match self
            .app
            .message()
            .filter(|_| self.ctx.held.is_none() && !in_panel)
        {
            Some(msg) => {
                let w = self.lay.cols;
                self.g.put_str(r1, 0, w, msg, self.pal.error);
            }
            None => self.menu_line(r1, title1, menu[0]),
        }
        self.menu_line(r2, "COMMANDS", menu[1]);
    }

    /// The Prune question takes both lines, so the path, the warning and
    /// the typed word are all visible.
    fn prune_lines(&mut self, r1: usize, r2: usize, unlogged: bool) {
        let Some(p) = self.app.prompt() else {
            return;
        };
        let w = self.lay.cols;
        let title = "Prune ";
        let path = tail(&p.info, w.saturating_sub(str_width(title)));
        self.g
            .put_str(r1, 0, w, &format!("{title}{path}"), self.pal.title);
        let label = match (unlogged, self.app.tree().show_hidden()) {
            (true, true) => "Not fully logged: unseen files are deleted too. Type PRUNE:",
            (true, false) => "Not fully logged; unseen and hidden files are deleted. Type PRUNE:",
            (false, true) => "Deletes everything in it. Type PRUNE (Esc cancels):",
            (false, false) => "Hidden files are deleted too. Type PRUNE (Esc cancels):",
        };
        self.input_line(r2, label, &p.line);
    }

    /// Bottom lines while a job runs: the quit confirmation if open, else
    /// the message (if any) and the abort hint. With `progress` (the windows
    /// are on the screen) the progress text has the message line, and a
    /// message takes the place of the hint.
    pub(super) fn busy_bottom_lines(&mut self, progress: bool) {
        let r1 = self.lay.rows - 2;
        let r2 = self.lay.rows - 1;
        let w = self.lay.cols;
        if let Some(p) = self.app.prompt() {
            self.g.put_str(r1, 0, w, &p.label(), self.pal.title);
            self.text(
                r2,
                "Y or Q aborts the operation and quits, any other key cancels",
            );
            return;
        }
        let hint = "Esc aborts the operation (after the current file)   Q quit";
        if progress {
            // The count comes first; the highlight shows the file anyway.
            let status = keep_start(self.app.busy_status().unwrap_or(""), w);
            self.g.put_str(r1, 0, w, &status, self.pal.title);
            match self.app.message() {
                Some(msg) => {
                    self.g.put_str(r2, 0, w, msg, self.pal.error);
                }
                None => self.text(r2, hint),
            }
            return;
        }
        if let Some(msg) = self.app.message() {
            self.g.put_str(r1, 0, w, msg, self.pal.error);
        }
        self.text(r2, hint);
    }

    /// The L list in a box just above the input line `r1`: as many
    /// entries as fit, the selected one highlighted and in view (the last
    /// ones, next to the line, while none is).
    fn log_list_box(&mut self, r1: usize, list: &LogList) {
        let rows: Vec<String> = (list.entries.iter())
            .map(|e| {
                let kind = match e.kind {
                    LogEntryKind::Drive => "drive",
                    LogEntryKind::Volume => "disk",
                    LogEntryKind::Mountable => "mount",
                    LogEntryKind::Share => "share",
                    LogEntryKind::Recent => "recent",
                };
                let w = self.lay.cols.saturating_sub(4);
                let label_w = (w * 3 / 5).max(10);
                format!(
                    "{kind:<7}{:<label_w$}  {}",
                    keep_end(&e.label, label_w),
                    e.detail
                )
            })
            .collect();
        let title = " Drives, volumes and shares ";
        self.list_box(r1, title, &rows, list.selected, "(nothing to offer yet)");
    }

    /// The history window: the mark or bookmark, then the entry.
    fn history_box(&mut self, r1: usize, entries: &[HistoryRow<'_>], selected: usize) {
        let rows: Vec<String> = (entries.iter())
            .map(|e| {
                let mark = match e.mark {
                    None => ' ',
                    Some(m) => m.unwrap_or('*'),
                };
                format!("{mark} {}", e.text)
            })
            .collect();
        self.list_box(r1, " History ", &rows, Some(selected), "");
    }

    /// A framed list above the input line, scrolled so that `selected` shows.
    fn list_box(
        &mut self,
        r1: usize,
        title: &str,
        rows: &[String],
        selected: Option<usize>,
        empty: &str,
    ) {
        let cols = self.lay.cols;
        // Rows 0 and 1 (title, path) stay.
        let room = r1.saturating_sub(2);
        if room < 3 || cols < 20 {
            return;
        }
        let shown = rows.len().clamp(1, room - 2);
        let bottom = r1 - 1;
        let top = bottom - shown - 1;
        let n = self.pal.history;
        let b = Style {
            bg: n.bg,
            ..self.pal.border
        };
        for r in top..=bottom {
            self.g.fill(r, 0, cols, ' ', n);
        }
        self.g.put(top, 0, '┌', b);
        self.g.fill(top, 1, cols - 2, '─', b);
        self.g.put(top, cols - 1, '┐', b);
        self.g.put_str(top, 2, cols - 4, title, self.pal.title);
        self.g.put(bottom, 0, '└', b);
        self.g.fill(bottom, 1, cols - 2, '─', b);
        self.g.put(bottom, cols - 1, '┘', b);
        if rows.is_empty() {
            self.g.put(top + 1, 0, '│', b);
            self.g.put(top + 1, cols - 1, '│', b);
            self.g.put_str(top + 1, 2, cols - 4, empty, n);
            return;
        }
        let len = rows.len();
        let first = match selected {
            Some(i) if i < len.saturating_sub(shown) => i,
            _ => len - shown,
        }
        .min(len - shown);
        let w = cols - 4;
        for (row, i) in (first..first + shown).enumerate() {
            let r = top + 1 + row;
            self.g.put(r, 0, '│', b);
            self.g.put(r, cols - 1, '│', b);
            let style = if selected == Some(i) {
                self.pal.highlight
            } else {
                n
            };
            self.g.fill(r, 1, cols - 2, ' ', style);
            self.g
                .put_str(r, 2, w, &keep_end_or_start(&rows[i], w), style);
        }
    }

    /// The keys of the compare options, the case option with its state.
    fn compare_keys(&mut self, r: usize, case_sensitive: bool) {
        let case = if case_sensitive { "ase:yes" } else { "ase:no" };
        let items: [Item; 10] = [
            ("I", "dentical"),
            ("U", "nique"),
            ("N", "ewer"),
            ("O", "lder"),
            ("S", "ize"),
            ("B", "inary"),
            ("C", case),
            ("F12", " reset"),
            ("Enter", ""),
            ("Esc", ""),
        ];
        let cols = self.lay.cols;
        let mut c = 0;
        for (key, rest) in items {
            if c + str_width(key) + str_width(rest) > cols {
                break;
            }
            c += self.g.put_str(r, c, cols - c, key, self.pal.menu_key);
            c += self.g.put_str(r, c, cols - c, rest, self.pal.normal);
            c += 2;
        }
    }

    /// The keys of the Compare filter menu; the key may be inside the word
    /// (`siZe`).
    fn compare_filter_keys(&mut self, r: usize) {
        let items: [(&str, &str, &str); 9] = [
            ("", "D", "uplicate"),
            ("si", "Z", "e"),
            ("", "C", "ontent"),
            ("", "U", "nique"),
            ("", "I", "dentical dates"),
            ("", "N", "ewest"),
            ("", "O", "ldest"),
            ("", "A", "ll"),
            ("", "Esc", ""),
        ];
        let cols = self.lay.cols;
        let mut c = 0;
        for (before, key, after) in items {
            if c + str_width(before) + str_width(key) + str_width(after) > cols {
                break;
            }
            c += self.g.put_str(r, c, cols - c, before, self.pal.normal);
            c += self.g.put_str(r, c, cols - c, key, self.pal.menu_key);
            c += self.g.put_str(r, c, cols - c, after, self.pal.normal);
            c += 2;
        }
    }

    pub(super) fn text(&mut self, r: usize, s: &str) {
        let w = self.lay.cols;
        self.g.put_str(r, 0, w, s, self.normal());
    }

    fn menu_line(&mut self, r: usize, title: &str, items: &[Item]) {
        let cols = self.lay.cols;
        draw_menu_line(self.g, &self.pal, r, cols, title, items);
    }

    /// `label text` with the cursor; the text scrolls horizontally so the
    /// cursor stays visible.
    fn input_line(&mut self, r: usize, label: &str, line: &InputLine) {
        let cols = self.lay.cols;
        let selected = self.app.prompt_selected();
        draw_input_line_sel(self.g, &self.pal, r, cols, label, line, selected);
    }
}

/// `text` cut at its end to `cols` columns.
fn keep_end_or_start(text: &str, cols: usize) -> String {
    let mut out = String::new();
    let mut width = 0;
    for c in text.chars() {
        width += char_width(c);
        if width > cols {
            break;
        }
        out.push(c);
    }
    out
}

/// `text` if it fits into `cols` columns, else `...` and its end.
fn tail(text: &str, cols: usize) -> String {
    if str_width(text) <= cols {
        return text.to_owned();
    }
    let mut width = 3;
    let mut start = text.len();
    for (i, c) in text.char_indices().rev() {
        width += char_width(c);
        if width > cols {
            break;
        }
        start = i;
    }
    format!("...{}", &text[start..])
}

/// A menu line: the title, then the items (highlighted key, rest) as far
/// as they fit into `cols` columns. Returns the columns used.
pub(super) fn draw_menu_line(
    g: &mut Grid,
    pal: &Palette,
    r: usize,
    cols: usize,
    title: &str,
    items: &[Item],
) -> usize {
    let title_w = TITLE_W.min(cols);
    g.put_str(r, 0, title_w, title, pal.title);
    let mut c = title_w;
    for (key, rest) in items {
        let w = str_width(key) + str_width(rest);
        if c + w > cols {
            break;
        }
        c += g.put_str(r, c, cols - c, key, pal.menu_key);
        c += g.put_str(r, c, cols - c, rest, pal.normal);
        c += 2;
    }
    c
}

/// `label text` with the cursor in the first `cols` columns of row `r`;
/// the text scrolls horizontally so the cursor stays visible.
pub(super) fn draw_input_line(
    g: &mut Grid,
    pal: &Palette,
    r: usize,
    cols: usize,
    label: &str,
    line: &InputLine,
) {
    draw_input_line_sel(g, pal, r, cols, label, line, false);
}

/// [`draw_input_line`]; a `selected` text is drawn in the highlight
/// colours (the first typed key replaces it).
pub(super) fn draw_input_line_sel(
    g: &mut Grid,
    pal: &Palette,
    r: usize,
    cols: usize,
    label: &str,
    line: &InputLine,
    selected: bool,
) {
    let lw = g.put_str(r, 0, cols, label, pal.title) + 1;
    let avail = cols.saturating_sub(lw + 1);
    let chars: Vec<char> = line.text.chars().collect();
    let cursor = line.cursor.min(chars.len());
    // First visible character: the cursor column must be < avail.
    let mut start = 0;
    let mut before: usize = chars[..cursor].iter().map(|&c| char_width(c)).sum();
    while before >= avail && start < cursor {
        before -= char_width(chars[start]);
        start += 1;
    }
    let visible: String = chars[start..].iter().collect();
    let style = if selected { pal.highlight } else { pal.normal };
    g.put_str(r, lw, avail, &visible, style);
    if lw + before < cols {
        g.cursor = Some((r, lw + before));
    }
}

/// A prompt label that ends in keys to press (the per-file questions, the
/// F4 state of the delete prompt): too long, the front gives way, so the
/// keys stay visible. The end of a path is worth more than its start.
fn fit_prompt_label(kind: PromptKind, label: &str, cols: usize) -> String {
    if str_width(label) <= cols {
        return label.to_owned();
    }
    if kind == PromptKind::RunConfirm {
        // "Run " stays in front; the name gives way from its start.
        let tail = format!("?{RUN_MENU}");
        if let Some(name) = label
            .strip_prefix("Run ")
            .and_then(|l| l.strip_suffix(tail.as_str()))
        {
            let room = cols.saturating_sub(str_width("Run ") + str_width(&tail));
            return format!("Run {}{tail}", keep_end(name, room));
        }
        return label.to_owned();
    }
    let (front, tail, from_end) = match kind {
        PromptKind::AskEach => match label.strip_suffix(ASK_EACH_MENU) {
            Some(front) => (front, ASK_EACH_MENU, true),
            None => return label.to_owned(),
        },
        PromptKind::DeleteConfirm => match label.rfind(ASK_EACH_LABEL) {
            Some(at) => (&label[..at], &label[at..], false),
            None => return label.to_owned(),
        },
        _ => return label.to_owned(),
    };
    let room = cols.saturating_sub(str_width(tail));
    let front = if from_end {
        keep_end(front, room)
    } else {
        keep_start(front, room)
    };
    format!("{front}{tail}")
}
