// SPDX-License-Identifier: GPL-3.0-or-later

//! The two bottom lines: the Normal command menu of the Directory or File
//! Window (1.0, "Menu of Commands"), or instead an open input prompt with
//! its cursor, a one-key menu such as the quit confirmation, or a status
//! message.
//!
//! Only commands bound in the v1 keymap are listed (`docs/keymap-v1.md`).
//! The Ctrl and Alt menus are not rendered yet (see the deferred list in
//! the `render` module docs).

use tzw_core::app::PromptKind;
use tzw_core::input::InputLine;
use tzw_core::keys::Window;

use super::Renderer;
use crate::grid::{char_width, str_width};

/// Menu item: highlighted key, then the rest of the text.
type Item = (&'static str, &'static str);

const DIR_MENU: [&[Item]; 2] = [
    &[
        ("B", "ranch"),
        ("F", "ilter"),
        ("G", "lobal"),
        ("I", "nvert"),
        ("Q", "uit"),
        ("S", "howall"),
        ("T", "ag"),
        ("U", "ntag"),
        ("*", " log"),
    ],
    &[
        ("Enter", " files"),
        ("^Enter", " tags-only"),
        ("\\", " treespec"),
        ("|", " spell"),
        ("Alt-S", " sort"),
    ],
];

const FILE_MENU: [&[Item]; 2] = [
    &[
        ("F", "ilter"),
        ("I", "nvert"),
        ("Q", "uit"),
        ("T", "ag"),
        ("U", "ntag"),
        ("V", "iew"),
        ("Alt-T/U", " tag up/down"),
    ],
    &[
        ("Enter/Esc", " dirs"),
        ("^Enter", " tags-only"),
        ("^T/^U", " all"),
        ("Alt-S", " sort"),
        ("\\", " treespec"),
        ("|", " spell"),
    ],
];

/// Width of the menu titles (`DIR`, `FILE`, `COMMANDS`).
const TITLE_W: usize = 10;

impl Renderer<'_> {
    pub(super) fn bottom_lines(&mut self) {
        let r1 = self.lay.rows - 2;
        let r2 = self.lay.rows - 1;
        if let Some((label, line)) = self.app.input() {
            self.input_line(r1, &label, line);
            self.text(r2, "Enter accept   Esc cancel   Up/Down history");
            return;
        }
        if let Some(p) = self.app.prompt() {
            let w = self.lay.cols;
            self.g.put_str(r1, 0, w, &p.label(), self.pal.title);
            let hint = match p.kind {
                PromptKind::QuitConfirm => "Y or Q quits, any other key cancels",
                _ => "Press the highlighted letter   Esc cancel",
            };
            self.text(r2, hint);
            return;
        }
        let (title1, menu) = match self.app.window() {
            Window::File(_) => ("FILE", FILE_MENU),
            _ => ("DIR", DIR_MENU),
        };
        match self.app.message() {
            Some(msg) => {
                let w = self.lay.cols;
                self.g.put_str(r1, 0, w, msg, self.pal.error);
            }
            None => self.menu_line(r1, title1, menu[0]),
        }
        self.menu_line(r2, "COMMANDS", menu[1]);
    }

    fn text(&mut self, r: usize, s: &str) {
        let w = self.lay.cols;
        self.g.put_str(r, 0, w, s, self.normal());
    }

    fn menu_line(&mut self, r: usize, title: &str, items: &[Item]) {
        let cols = self.lay.cols;
        self.g.put_str(r, 0, TITLE_W, title, self.pal.title);
        let mut c = TITLE_W;
        for (key, rest) in items {
            let w = str_width(key) + str_width(rest);
            if c + w > cols {
                break;
            }
            c += self.g.put_str(r, c, cols - c, key, self.pal.menu_key);
            c += self.g.put_str(r, c, cols - c, rest, self.normal());
            c += 2;
        }
    }

    /// `label text` with the cursor; the text scrolls horizontally so the
    /// cursor stays visible.
    fn input_line(&mut self, r: usize, label: &str, line: &InputLine) {
        let cols = self.lay.cols;
        let lw = self.g.put_str(r, 0, cols, label, self.pal.title) + 1;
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
        self.g.put_str(r, lw, avail, &visible, self.normal());
        self.g.cursor = Some((r, lw + before));
    }
}
