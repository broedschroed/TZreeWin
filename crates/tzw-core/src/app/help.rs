// SPDX-License-Identifier: GPL-3.0-or-later

//! F1: the help text (our own, `help.txt`), opened at the section that fits
//! where one is; Alt-F1 opens at "About". It lies over the program, which
//! keeps its state.

use std::sync::OnceLock;

use super::prompt::PromptKind;
use super::{beep, redraw, App, Effect};
use crate::keys::{Key, KeyCode, Window};

const TEXT: &str = include_str!("../help.txt");

struct Help {
    /// The lines as shown (headings without their marker).
    lines: Vec<&'static str>,
    /// `(id, row of the heading)`, in order.
    sections: Vec<(&'static str, usize)>,
}

fn help_text() -> &'static Help {
    static HELP: OnceLock<Help> = OnceLock::new();
    HELP.get_or_init(|| {
        let mut lines = Vec::new();
        let mut sections = Vec::new();
        for line in TEXT.lines() {
            match line.strip_prefix("## ").and_then(|h| h.split_once(" | ")) {
                Some((id, title)) => {
                    sections.push((id, lines.len()));
                    lines.push(title);
                }
                None => lines.push(line),
            }
        }
        lines.push(concat!("Version ", env!("CARGO_PKG_VERSION"), "."));
        Help { lines, sections }
    })
}

impl App {
    /// The open help: all lines and the first one shown.
    pub fn help(&self) -> Option<(&'static [&'static str], usize)> {
        self.help_top.map(|top| (&help_text().lines[..], top))
    }

    /// The section for what is on screen.
    fn help_section(&self) -> &'static str {
        if self.viewer.is_some() {
            return "viewer";
        }
        if let Some(p) = &self.pane.prompt {
            return match p.kind {
                PromptKind::Filter { .. } => "filter",
                PromptKind::Rename | PromptKind::DirRename => "rename",
                PromptKind::OpDest
                | PromptKind::GraftDest
                | PromptKind::MirrorDest { .. }
                | PromptKind::SourcePaths { .. }
                | PromptKind::ReplaceMenu => "copy",
                PromptKind::Log => "drives",
                _ => "lines",
            };
        }
        match self.pane.window {
            Window::Dir => "dir",
            _ => "file",
        }
    }

    fn help_row(&self, id: &str) -> usize {
        (help_text().sections.iter())
            .find(|(s, _)| *s == id)
            .map_or(0, |&(_, row)| row)
    }

    /// F1 and everything typed while the help is open; `None` if `k` is
    /// for the program.
    pub(super) fn help_key(&mut self, k: Key) -> Option<Vec<Effect>> {
        let f1 = k.code == KeyCode::F(1) && !k.mods.ctrl && !k.mods.shift;
        let Some(top) = self.help_top else {
            if !f1 {
                return None;
            }
            let id = if k.mods.alt {
                "about"
            } else {
                self.help_section()
            };
            self.help_top = Some(self.help_row(id));
            return Some(redraw());
        };
        let help = help_text();
        let page = self.page_rows.max(1);
        // Scrolling stops with the last line at the bottom; a section
        // opened near the end may stand further down than that.
        let last = help.lines.len().saturating_sub(page).max(top);
        let rows = help.sections.iter().map(|&(_, row)| row);
        let to = match k.code {
            KeyCode::Esc | KeyCode::Enter | KeyCode::F(1) => {
                self.help_top = None;
                return Some(redraw());
            }
            KeyCode::Up => top.saturating_sub(1),
            KeyCode::Down => (top + 1).min(last),
            KeyCode::PgUp => top.saturating_sub(page),
            KeyCode::PgDn => (top + page).min(last),
            KeyCode::Home => 0,
            KeyCode::End => help.lines.len().saturating_sub(page),
            KeyCode::Left => rows.rev().find(|&r| r < top).unwrap_or(0),
            KeyCode::Right => rows.clone().find(|&r| r > top).unwrap_or(top),
            _ => return Some(beep()),
        };
        self.help_top = Some(to);
        Some(redraw())
    }
}
