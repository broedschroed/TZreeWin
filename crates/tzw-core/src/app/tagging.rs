// SPDX-License-Identifier: GPL-3.0-or-later

//! Tag commands of the directory and file windows (manual 2.2, 2.3, 2.5,
//! 2.6, 2.7) and the Tags-Only mode (1.7.1).

use super::{redraw, App, Effect};
use crate::keys::Window;
use crate::tags::TagsOnly;
use crate::tree::Tree;
use crate::view::{stats_for, WindowKind};

impl App {
    /// T / U. File window: the highlighted file, then the next file.
    /// Directory window: matching files of the current directory, then the
    /// next directory.
    pub(super) fn tag_current(&mut self, tagged: bool) -> Vec<Effect> {
        match self.pane.window {
            Window::File(_) => {
                let Some(r) = self.current_file() else {
                    return Vec::new();
                };
                self.tree.set_tag(r.dir, r.idx, tagged);
            }
            _ => {
                self.tree
                    .tag_matching_in_dir(self.pane.dir, &self.pane.filter, tagged);
            }
        }
        self.move_by(1);
        redraw()
    }

    /// Ctrl-T / Ctrl-U. File window: all listed files. Directory window: all
    /// matching files of the tree (the "disk").
    pub(super) fn tag_all(&mut self, tagged: bool) -> Vec<Effect> {
        match self.pane.window {
            Window::File(_) => {
                for r in self.pane.files.iter().copied() {
                    self.tree.set_tag(r.dir, r.idx, tagged);
                }
            }
            _ => {
                self.tree.tag_matching_all(&self.pane.filter, tagged);
            }
        }
        redraw()
    }

    /// Ctrl-F7 / Ctrl-F8: matching files of the current directory and below.
    pub(super) fn tag_branch(&mut self, tagged: bool) -> Vec<Effect> {
        self.tree
            .tag_matching_branch(self.pane.dir, &self.pane.filter, tagged);
        redraw()
    }

    /// Ctrl-F9.
    pub(super) fn invert_branch(&mut self) -> Vec<Effect> {
        self.tree
            .invert_tags_branch(self.pane.dir, &self.pane.filter);
        redraw()
    }

    /// Invert menu, tags choice. File window: the highlighted file (`all` =
    /// all listed files). Directory window: matching files of the current
    /// directory (`all` = of the whole tree).
    pub(super) fn invert_tags(&mut self, all: bool) -> Vec<Effect> {
        match (self.pane.window, all) {
            (Window::File(_), false) => {
                let Some(r) = self.current_file() else {
                    return Vec::new();
                };
                let t = self.tree.is_tagged(&self.tree.files(r.dir)[r.idx]);
                self.tree.set_tag(r.dir, r.idx, !t);
            }
            (Window::File(_), true) => {
                for r in self.pane.files.iter().copied() {
                    if let Some(t) = self
                        .tree
                        .files(r.dir)
                        .get(r.idx)
                        .map(|e| self.tree.is_tagged(e))
                    {
                        self.tree.set_tag(r.dir, r.idx, !t);
                    }
                }
            }
            (_, false) => {
                self.tree
                    .invert_tags_in_dir(self.pane.dir, &self.pane.filter);
            }
            (_, true) => {
                self.tree.invert_tags_all(&self.pane.filter);
            }
        }
        redraw()
    }

    /// Alt-Tag / Alt-Untag Up or Down: the highlighted file and every listed
    /// file above (`up`) or below it.
    pub(super) fn tag_range(&mut self, up: bool, tagged: bool) -> Vec<Effect> {
        if self.current_file().is_none() {
            return Vec::new();
        }
        let row = self.pane.file_row;
        let range = if up {
            0..row + 1
        } else {
            row..self.pane.files.len()
        };
        for r in self.pane.files[range].iter().copied() {
            self.tree.set_tag(r.dir, r.idx, tagged);
        }
        redraw()
    }

    /// Ctrl-Enter / Ctrl-F4 in a file window (rule 1.7.1).
    pub(super) fn tags_only(&mut self) -> Vec<Effect> {
        let shown = self.pane.files.len();
        let tagged_shown = self
            .pane
            .files
            .iter()
            .filter(|r| {
                self.tree
                    .files(r.dir)
                    .get(r.idx)
                    .is_some_and(|e| self.tree.is_tagged(e))
            })
            .count();
        match Tree::tags_only_decision(shown, tagged_shown, self.pane.tags_only) {
            TagsOnly::Enter | TagsOnly::ReduceToTagged => self.pane.tags_only = true,
            TagsOnly::Exit => self.pane.tags_only = false,
            TagsOnly::NoAction => return Vec::new(),
        }
        self.refresh();
        redraw()
    }

    /// Ctrl-Enter / Ctrl-B / Ctrl-S / Ctrl-G in the directory window: open
    /// the file window in Tags-Only mode, only if matching tagged files
    /// exist (1.7.1).
    pub(super) fn open_files_tagged(&mut self, kind: WindowKind) -> Vec<Effect> {
        let (_, matching) = stats_for(&self.tree, kind, self.pane.dir, &self.pane.filter, true);
        if matching.files == 0 {
            return Vec::new();
        }
        self.pane.window = Window::File(kind);
        self.pane.tags_only = true;
        self.pane.file_row = 0;
        self.pane.scroll = 0;
        // Start on the first row, like opening the window and then
        // switching to Tags-Only.
        self.clear_list();
        self.refresh();
        redraw()
    }
}
