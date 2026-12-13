// SPDX-License-Identifier: GPL-3.0-or-later

//! The two bottom lines: the Normal command menu of the Directory or File
//! Window (1.0, "Menu of Commands"), or instead an open input prompt with
//! its cursor, a one-key menu such as the quit confirmation, or a status
//! message.
//!
//! While Ctrl or Alt is held, the lines list that modifier's commands.
//! Only commands bound in the v1 keymap are listed (`docs/keymap-v1.md`).

use tzw_core::app::PromptKind;
use tzw_core::input::InputLine;
use tzw_core::keys::Window;

use super::{Held, Renderer};
use crate::grid::{char_width, str_width, Grid, Palette};

/// Menu item: highlighted key, then the rest of the text.
pub(super) type Item = (&'static str, &'static str);

const DIR_MENU: [&[Item]; 2] = [
    &[
        ("B", "ranch"),
        ("E", "dit"),
        ("F", "ilter"),
        ("G", "lobal"),
        ("I", "nvert"),
        ("Q", "uit"),
        ("S", "howall"),
        ("T", "ag"),
        ("U", "ntag"),
        ("*", " log"),
        ("+", " expand"),
        ("-", " close"),
    ],
    &[
        ("M", "kdir"),
        ("R", "ename"),
        ("D", "el"),
        ("A", "ttrib"),
        ("Enter", " files"),
        ("\\", " treespec"),
        ("|", " spell"),
        ("F3", " refresh"),
        ("F8", " split"),
        ("L", "og"),
        ("<>", " drive"),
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
    ],
    &[
        ("Enter/Esc", " dirs"),
        ("^Enter", " tags-only"),
        ("^T/^U", " all"),
        ("\\", " treespec"),
        ("|", " spell"),
        ("F3", " refresh"),
        ("F8", " split"),
        ("L", "og"),
        ("<>", " drive"),
    ],
];

const DIR_CTRL: [&[Item]; 2] = [
    &[
        ("B", "ranch tagged"),
        ("F", " last filter"),
        ("G", "lobal tagged"),
        ("I", "nvert all"),
        ("S", "howall tagged"),
        ("T", "ag all"),
        ("U", "ntag all"),
    ],
    &[
        ("Enter", " tags-only"),
        ("H", "idden files"),
        ("\\", " last treespec"),
        ("Tab/Home/End", " same level"),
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
    ],
    &[],
];

const FILE_CTRL: [&[Item]; 2] = [
    &[
        ("A", "ttrib tagged"),
        ("C", "opy tagged"),
        ("D", "elete tagged"),
        ("E", "dit tagged"),
        ("O", "pen tagged"),
        ("M", "ove tagged"),
    ],
    &[
        ("R", "ename tagged"),
        ("T/U", " all"),
        ("H", "idden"),
        ("F", " last filter"),
        ("I", "nvert all"),
        ("Enter", " tags-only"),
        ("F5", " pack"),
        ("\\", " last spec"),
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
    ],
    &[("F5", " extract"), ("F", "ile display")],
];

/// Width of the menu titles (`DIR`, `FILE`, `COMMANDS`).
const TITLE_W: usize = 10;

impl Renderer<'_> {
    pub(super) fn bottom_lines(&mut self) {
        let r1 = self.lay.rows - 2;
        let r2 = self.lay.rows - 1;
        if let Some(PromptKind::Prune { unlogged }) = self.app.prompt().map(|p| p.kind) {
            self.prune_lines(r1, r2, unlogged);
            return;
        }
        if let Some((label, line)) = self.app.input() {
            self.input_line(r1, &label, line);
            let hint = match self.app.prompt().map(|p| p.kind) {
                Some(PromptKind::OpDest | PromptKind::GraftDest) => {
                    "Enter accept  Esc cancel  F2 browse  Up/Down/F3 history  Tab/Shift-Tab dirs"
                }
                Some(PromptKind::MirrorDest { .. }) => {
                    "Enter  Esc cancel  F2 browse  F4 replace: Older Diff Always neVer  Tab dirs"
                }
                Some(PromptKind::Treespec { .. }) => {
                    "Enter accept  Esc cancel  F2 browse  Up/Down history"
                }
                Some(PromptKind::Log) => {
                    "Enter log  Esc cancel  F2 browse  Up/Down/F3 history  ~ home"
                }
                Some(PromptKind::Attributes) => {
                    "Enter accept  Esc cancel  Up/Down/F3 history  octal (644) or +x go-w u=rw,go=r"
                }
                Some(PromptKind::MakeDir) => {
                    "Enter accept   Esc cancel   / or \\ separate levels"
                }
                Some(PromptKind::PackName) => {
                    "Enter accept   Esc cancel   Tab/Shift-Tab type: .zip .tar .tar.gz .tar.xz .tar.bz2 .7z"
                }
                Some(PromptKind::Rename) => {
                    "Enter accept   Esc cancel   Up/Down/F3 history   mask (* ? / <>) or \"old\"new\"codes"
                }
                _ => "Enter accept   Esc cancel   Up/Down history",
            };
            self.text(r2, hint);
            return;
        }
        if let Some(p) = self.app.prompt() {
            let w = self.lay.cols;
            self.g.put_str(r1, 0, w, &p.label(), self.pal.title);
            let hint = match p.kind {
                PromptKind::QuitConfirm => "Y or Q quits, any other key cancels",
                PromptKind::MakePath
                | PromptKind::FileExists
                | PromptKind::ConfirmMany { .. }
                | PromptKind::DeleteConfirm
                | PromptKind::DirDelete
                | PromptKind::ReleaseDrive
                | PromptKind::ArchiveExists => {
                    "Y yes   N or Esc cancel"
                }
                PromptKind::SourcePaths { .. } => {
                    "F full  C current  R relative  P cycle  Enter accept  Esc cancel"
                }
                PromptKind::ReplaceMenu => {
                    "Y replace  N/Enter keep (stay tagged)  D diff  O older  V never  R rename seq  Esc cancel"
                }
                PromptKind::IntoItself => "R copy as name(2)   Esc cancel",
                _ => "Press the highlighted letter   Esc cancel",
            };
            self.text(r2, hint);
            return;
        }
        let file = matches!(self.app.window(), Window::File(_));
        let (title1, menu) = match (self.ctx.held, file) {
            (None, false) => ("DIR", DIR_MENU),
            (None, true) => ("FILE", FILE_MENU),
            (Some(Held::Ctrl), false) => ("CTRL DIR", DIR_CTRL),
            (Some(Held::Ctrl), true) => ("CTRL FILE", FILE_CTRL),
            (Some(Held::Alt), false) => ("ALT DIR", DIR_ALT),
            (Some(Held::Alt), true) => ("ALT FILE", FILE_ALT),
        };
        // A held modifier's menu goes before a status message.
        match self.app.message().filter(|_| self.ctx.held.is_none()) {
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

    /// Bottom lines of the busy screen: the quit confirmation if open,
    /// else the message (if any) and the abort hint.
    pub(super) fn busy_bottom_lines(&mut self) {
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
        if let Some(msg) = self.app.message() {
            self.g.put_str(r1, 0, w, msg, self.pal.error);
        }
        self.text(
            r2,
            "Esc aborts the operation (after the current file)   Q quit",
        );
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
        draw_input_line(self.g, &self.pal, r, cols, label, line);
    }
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
    g.put_str(r, lw, avail, &visible, pal.normal);
    if lw + before < cols {
        g.cursor = Some((r, lw + before));
    }
}
