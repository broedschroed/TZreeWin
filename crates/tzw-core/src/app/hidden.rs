// SPDX-License-Identifier: GPL-3.0-or-later

//! Ctrl-H: showing and not showing hidden files (see [`crate::hidden`]).
//!
//! Two settings: the user's *preference*, changed only by Ctrl-H and by the
//! stored setting at start, and what is shown now. Going explicitly to a
//! hidden directory (start directory, Treespec) shows hidden entries again
//! without changing the preference.

use std::path::{Component, Path};

use super::{redraw, App, Effect, Pane};
use crate::hidden::is_hidden_name;
use crate::keys::Window;

const REVEALED: &str = "Hidden files are shown again";

/// True if a component of `path` is a hidden name.
pub(super) fn is_hidden_path(path: &Path) -> bool {
    path.components()
        .any(|c| matches!(c, Component::Normal(n) if is_hidden_name(n)))
}

impl App {
    /// What the user chose (to be stored across runs).
    pub fn hidden_preference(&self) -> bool {
        self.hidden_preference
    }

    /// Sets the preference (at start, from the stored setting). If the
    /// current directory is hidden, hidden entries stay shown anyway; true
    /// then, with a message.
    pub fn set_hidden_preference(&mut self, show: bool) -> bool {
        self.hidden_preference = show;
        let reveal = !show && is_hidden_path(&self.tree.path(self.pane.dir));
        self.apply_show_hidden(show || reveal);
        if reveal {
            self.set_message(REVEALED);
        }
        reveal
    }

    pub(super) fn toggle_hidden(&mut self) -> Vec<Effect> {
        let show = !self.tree.show_hidden();
        self.hidden_preference = show;
        self.apply_show_hidden(show);
        self.set_message(if show {
            "Hidden files are shown"
        } else {
            "Hidden files are not shown"
        });
        redraw()
    }

    /// Shows hidden entries because the user went to one of them.
    pub(super) fn reveal_hidden(&mut self) {
        self.apply_show_hidden(true);
        self.set_message(REVEALED);
    }

    /// Switches what is shown. Highlights on something that disappears move
    /// to the next visible file, or to the nearest visible directory.
    pub(super) fn apply_show_hidden(&mut self, show: bool) {
        if self.tree.show_hidden() == show {
            return;
        }
        self.tree.set_show_hidden(show);
        let mut pane = self.pane.clone();
        self.fit_pane(&mut pane);
        if pane.dir != self.pane.dir {
            self.clear_list();
        }
        self.pane = pane;
        self.fit_inactive();
        self.refresh();
    }

    /// Moves a pane off what is not shown: its file list loses the hidden
    /// entries (the highlight goes to the next file that stays) and a file
    /// window of a hidden directory closes.
    pub(super) fn fit_pane(&self, pane: &mut Pane) {
        let tree = &self.tree;
        if tree.show_hidden() {
            return;
        }
        let shown = |r: &crate::view::FileRef| {
            !tree.in_hidden_branch(r.dir)
                && tree
                    .files(r.dir)
                    .get(r.idx)
                    .is_some_and(|f| tree.shows_file(f))
        };
        let row = pane.file_row.min(pane.files.len());
        pane.file_row = pane.files[..row].iter().filter(|r| shown(r)).count();
        pane.files.retain(shown);
        pane.file_row = pane.file_row.min(pane.files.len().saturating_sub(1));
        let dir = tree.nearest_visible(pane.dir);
        if dir != pane.dir {
            pane.dir = dir;
            pane.window = Window::Dir;
            pane.tags_only = false;
            pane.file_row = 0;
            pane.scroll = 0;
            pane.files.clear();
        }
    }
}
