// SPDX-License-Identifier: GPL-3.0-or-later

//! The history window of a command line (manual 3.6): Up or Down opens the
//! list of the line's history, where entries can be taken, removed, marked
//! and bookmarked with a letter or digit. From the line itself Ctrl and the
//! letter fetches a bookmarked entry, Alt and the letter performs it at once.
//!
//! Not here: searching, filtering and sorting of the list.

use super::prompt::{is, PromptKind};
use super::{beep, redraw, App, Effect};
use crate::input::History;
use crate::keys::{Key, KeyCode};

/// Entries moved by PgUp / PgDn.
const PAGE: usize = 10;

/// One row of the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRow<'a> {
    /// `None` not marked, `Some(None)` marked, else the bookmark.
    pub mark: Option<Option<char>>,
    pub text: &'a str,
}

/// Which history a line uses; `None` for lines without one (and for L,
/// which has a list of its own).
fn history_of(kind: PromptKind) -> Option<HistoryId> {
    Some(match kind {
        PromptKind::Filter { .. } => HistoryId::Filter,
        PromptKind::Treespec { .. } => HistoryId::Treespec,
        PromptKind::SpellSearch => HistoryId::Spell,
        PromptKind::OpDest | PromptKind::GraftDest | PromptKind::MirrorDest { .. } => {
            HistoryId::Dest
        }
        PromptKind::OpAs => HistoryId::CopyAs,
        PromptKind::Rename | PromptKind::MakeDir | PromptKind::DirRename => HistoryId::Rename,
        PromptKind::EditName { .. } => HistoryId::Edit,
        PromptKind::OpenWith | PromptKind::Execute { .. } => HistoryId::OpenWith,
        PromptKind::Attributes => HistoryId::Attributes,
        PromptKind::NewDate => HistoryId::NewDate,
        PromptKind::CompareDest => HistoryId::Compare,
        PromptKind::CompareFiles { .. } => HistoryId::CompareFiles,
        PromptKind::TaggedSearch { .. } => HistoryId::ViewSearch,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HistoryId {
    Filter,
    Treespec,
    Spell,
    Dest,
    Rename,
    CopyAs,
    Edit,
    OpenWith,
    Attributes,
    NewDate,
    Compare,
    CompareFiles,
    ViewSearch,
}

/// The letter or digit of a key, for bookmarks.
fn bookmark_char(k: Key) -> Option<char> {
    match k.code {
        KeyCode::Char(c) if c.is_ascii_alphanumeric() => Some(c.to_ascii_lowercase()),
        _ => None,
    }
}

impl App {
    fn history(&self, id: HistoryId) -> &History {
        let h = &self.histories;
        match id {
            HistoryId::Filter => &h.filter,
            HistoryId::Treespec => &h.treespec,
            HistoryId::Spell => &h.spell,
            HistoryId::Dest => &h.dest,
            HistoryId::Rename => &h.rename,
            HistoryId::CopyAs => &h.copy_as,
            HistoryId::Edit => &h.edit,
            HistoryId::OpenWith => &h.open_with,
            HistoryId::Attributes => &h.attributes,
            HistoryId::NewDate => &h.newdate,
            HistoryId::Compare => &h.compare,
            HistoryId::CompareFiles => &h.compare_files,
            HistoryId::ViewSearch => &h.view_search,
        }
    }

    fn history_mut(&mut self, id: HistoryId) -> &mut History {
        let h = &mut self.histories;
        match id {
            HistoryId::Filter => &mut h.filter,
            HistoryId::Treespec => &mut h.treespec,
            HistoryId::Spell => &mut h.spell,
            HistoryId::Dest => &mut h.dest,
            HistoryId::Rename => &mut h.rename,
            HistoryId::CopyAs => &mut h.copy_as,
            HistoryId::Edit => &mut h.edit,
            HistoryId::OpenWith => &mut h.open_with,
            HistoryId::Attributes => &mut h.attributes,
            HistoryId::NewDate => &mut h.newdate,
            HistoryId::Compare => &mut h.compare,
            HistoryId::CompareFiles => &mut h.compare_files,
            HistoryId::ViewSearch => &mut h.view_search,
        }
    }

    /// The rows of the open history window and the highlighted one.
    pub fn history_window(&self) -> Option<(Vec<HistoryRow<'_>>, usize)> {
        let prompt = self.pane.prompt.as_ref()?;
        let selected = prompt.history_row?;
        let id = history_of(prompt.kind)?;
        let h = self.history(id);
        let rows = (h.entries().iter())
            .map(|e| HistoryRow {
                mark: h.mark_of(e),
                text: e,
            })
            .collect();
        Some((rows, selected.min(h.entries().len().saturating_sub(1))))
    }

    fn history_row(&self) -> Option<usize> {
        self.pane.prompt.as_ref()?.history_row
    }

    fn set_history_row(&mut self, row: Option<usize>) {
        if let Some(p) = self.pane.prompt.as_mut() {
            p.history_row = row;
        }
    }

    /// The history keys of an open line. `None` if `k` is not one of them.
    pub(super) fn history_window_key(&mut self, kind: PromptKind, k: Key) -> Option<Vec<Effect>> {
        let id = history_of(kind)?;
        if self.history_row().is_some() {
            return Some(self.in_history_window(id, k));
        }
        let plain = !k.mods.ctrl && !k.mods.alt;
        if plain && (is(k, KeyCode::Up) || is(k, KeyCode::Down)) {
            let n = self.history(id).entries().len();
            if n == 0 {
                return Some(beep());
            }
            self.set_history_row(Some(if k.code == KeyCode::Up { n - 1 } else { 0 }));
            return Some(redraw());
        }
        if k.mods.alt && k.code == KeyCode::Up {
            let text = self.line_text();
            self.history_mut(id).push(&text);
            return Some(redraw());
        }
        // Ctrl or Alt and a letter or digit: only if it is a bookmark, else
        // the key keeps its other meaning.
        if k.mods.ctrl || k.mods.alt {
            let entry = self.history(id).bookmarked(bookmark_char(k)?)?.to_owned();
            return Some(self.take_entry(&entry, k.mods.alt));
        }
        None
    }

    /// Puts `entry` into the line; `run` performs the command at once.
    fn take_entry(&mut self, entry: &str, run: bool) -> Vec<Effect> {
        self.set_history_row(None);
        let text = self.line_text();
        let before = self.pane.prompt.as_ref().map(|p| p.line.clone());
        self.set_line(entry);
        if let Some(p) = self
            .pane
            .prompt
            .as_mut()
            .filter(|p| p.kind == PromptKind::OpAs)
        {
            p.selected = true;
        }
        let treespec = matches!(
            self.pane.prompt.as_ref().map(|p| p.kind),
            Some(PromptKind::Treespec { .. })
        );
        let mut fx = if treespec {
            self.treespec_follow(&text, before)
        } else {
            redraw()
        };
        // Not if the line was refused.
        if run && self.line_text() == entry {
            fx = self.prompt_key(Key::plain(KeyCode::Enter));
        }
        fx
    }

    fn in_history_window(&mut self, id: HistoryId, k: Key) -> Vec<Effect> {
        let n = self.history(id).entries().len();
        let row = self.history_row().unwrap_or(0).min(n.saturating_sub(1));
        let Some(entry) = self.history(id).entries().get(row).cloned() else {
            self.set_history_row(None);
            return redraw();
        };
        let to = |app: &mut App, row: usize| {
            app.set_history_row(Some(row));
            redraw()
        };
        if let Some(c) = bookmark_char(k) {
            if k.mods.ctrl {
                // Set or remove; a letter in use shows where it is.
                if self.history_mut(id).toggle_bookmark(&entry, c) {
                    return redraw();
                }
                let other = self.history(id).bookmarked(c).map(str::to_owned);
                let at =
                    (self.history(id).entries().iter()).position(|e| Some(e) == other.as_ref());
                return match at {
                    Some(at) => to(self, at),
                    None => beep(),
                };
            }
            let Some(marked) = self.history(id).bookmarked(c).map(str::to_owned) else {
                return beep();
            };
            return self.take_entry(&marked, k.mods.alt);
        }
        match k.code {
            KeyCode::Esc => {
                self.set_history_row(None);
                redraw()
            }
            KeyCode::Enter => self.take_entry(&entry, false),
            KeyCode::Up => to(self, row.saturating_sub(1)),
            KeyCode::Down => to(self, (row + 1).min(n - 1)),
            KeyCode::PgUp => to(self, row.saturating_sub(PAGE)),
            KeyCode::PgDn => to(self, (row + PAGE).min(n - 1)),
            KeyCode::Home => to(self, 0),
            KeyCode::End => to(self, n - 1),
            KeyCode::Insert => {
                self.history_mut(id).toggle_mark(&entry);
                // Unmarking may have let it roll off.
                redraw()
            }
            KeyCode::Delete => {
                if self.history(id).mark_of(&entry).is_some() {
                    return beep();
                }
                self.history_mut(id).remove(&entry);
                if n == 1 {
                    self.set_history_row(None);
                    return redraw();
                }
                to(self, row.min(n - 2))
            }
            // Added to what the line holds; the window stays for more.
            KeyCode::Char('+' | '|') => {
                let line = self.line_text();
                let between = match self.pane.prompt.as_ref().map(|p| p.kind) {
                    Some(PromptKind::Filter { .. }) => ",",
                    Some(PromptKind::Rename) => "|",
                    _ => "",
                };
                let between = if line.is_empty() { "" } else { between };
                self.set_line(&format!("{line}{between}{entry}"));
                // The assembled text is edited, not replaced by typing.
                if let Some(p) = self.pane.prompt.as_mut() {
                    p.selected = false;
                }
                redraw()
            }
            _ => beep(),
        }
    }
}
