// SPDX-License-Identifier: GPL-3.0-or-later

//! Treespec navigation (manual 1.3.3) without drive letters, `%VAR%`, the F5
//! edit mode and the F6 directory list. The line holds a Linux path; every
//! edit navigates to the matching directory, edits leading nowhere are
//! rejected with a beep.

use super::prompt::{history_key, is, plain_char, Prompt, PromptKind};
use super::{beep, redraw, App, Effect};
use crate::keys::{Key, KeyCode, Window};
use crate::tree::DirId;
use crate::view::WindowKind;

impl App {
    /// Path of `d` as text (lossy UTF-8).
    fn path_text(&self, d: DirId) -> String {
        self.tree.path(d).to_string_lossy().into_owned()
    }

    /// Path of `d` with a trailing `/`.
    fn path_slash(&self, d: DirId) -> String {
        let mut s = self.path_text(d);
        if !s.ends_with('/') {
            s.push('/');
        }
        s
    }

    /// Child of `d` matching `part`: exact name, else the first name starting
    /// with `part`, else the first starting with it case-insensitively.
    fn child_matching(&self, d: DirId, part: &str) -> Option<DirId> {
        let kids = self.tree.children(d);
        let name = |c: &DirId| self.tree.dir_name(*c).to_string_lossy().into_owned();
        let lower = part.to_lowercase();
        kids.iter()
            .find(|c| name(c) == part)
            .or_else(|| kids.iter().find(|c| name(c).starts_with(part)))
            .or_else(|| {
                kids.iter()
                    .find(|c| name(c).to_lowercase().starts_with(&lower))
            })
            .copied()
    }

    /// The directory a Treespec line leads to, if any.
    /// Levels passed on the way are logged if need be (1.3.3).
    /// A line leading above the root raises the root (the tree begins at
    /// the start directory, not at `/`).
    fn treespec_resolve(&mut self, text: &str) -> Option<DirId> {
        let (root, rest) = loop {
            let root = self.tree.root();
            let root_text = self.path_text(root);
            let r = root_text.trim_end_matches('/');
            // Part of the root's own path, not ending in `/`: still there.
            if r.starts_with(text) && !text.ends_with('/') {
                return Some(root);
            }
            if let Some(rest) = text.strip_prefix(r).and_then(|s| s.strip_prefix('/')) {
                break (root, rest);
            }
            if !text.starts_with('/') || self.is_busy() || !self.tree.raise_root() {
                return None;
            }
        };
        let mut cur = root;
        for part in rest.split('/').filter(|p| !p.is_empty()) {
            if !self.tree.is_logged(cur) {
                self.expand(cur);
            }
            cur = self.child_matching(cur, part)?;
        }
        Some(cur)
    }

    /// `\` / `;`. Directory window and Normal File Window: Treespec prompt
    /// (switching to the directory window). Branch/Showall/Global: Normal
    /// File Window of the highlighted file's directory.
    pub(super) fn treespec(&mut self) -> Vec<Effect> {
        match self.pane.window {
            Window::File(WindowKind::Normal) | Window::Dir => {
                let kind = PromptKind::Treespec {
                    origin: self.pane.dir,
                    origin_window: self.pane.window,
                    completed: false,
                    hidden_off: !self.tree.show_hidden(),
                };
                if self.pane.window != Window::Dir {
                    self.pane.window = Window::Dir;
                    self.refresh();
                }
                self.histories.treespec.end_browse();
                if !self.tree.is_logged(self.pane.dir) {
                    self.expand(self.pane.dir);
                }
                let text = self.path_slash(self.pane.dir);
                self.open(kind, &text);
                redraw()
            }
            Window::File(_) => {
                let Some(f) = self.current_file() else {
                    return beep();
                };
                self.pane.window = Window::File(WindowKind::Normal);
                self.pane.tags_only = false;
                self.set_dir(f.dir);
                if let Some(i) = self.pane.files.iter().position(|r| *r == f) {
                    self.set_row(i);
                }
                redraw()
            }
            _ => Vec::new(),
        }
    }

    /// Ctrl-`\`: toggle between the two most recent Treespecs.
    pub(super) fn previous_treespec(&mut self) -> Vec<Effect> {
        if !matches!(
            self.pane.window,
            Window::Dir | Window::File(WindowKind::Normal)
        ) {
            return beep();
        }
        // Toggle (manual 2.3): of the two most recent Treespecs, the newest
        // one that leads somewhere else than the current directory.
        let cur = self.pane.dir;
        let recent: Vec<String> = self
            .histories
            .treespec
            .entries()
            .iter()
            .rev()
            .take(2)
            .cloned()
            .collect();
        let target = recent
            .iter()
            .filter_map(|t| self.treespec_resolve(t))
            .find(|d| *d != cur);
        match target {
            Some(d) => {
                self.go_to(d);
                redraw()
            }
            None => beep(),
        }
    }

    /// Puts the directory picked in the Browse Window into the Treespec
    /// line and goes there.
    pub(super) fn treespec_take(&mut self, path: &str) {
        let line = format!("{}/", path.trim_end_matches('/'));
        match self.treespec_resolve(&line) {
            Some(d) => {
                self.set_line(&line);
                self.set_completed(false);
                self.go_to(d);
            }
            None => self.set_message("Cannot go to this directory"),
        }
    }

    /// Highlights a directory the user asked for by name; a hidden one
    /// shows hidden entries again.
    fn go_to(&mut self, d: DirId) {
        if !self.tree.show_hidden() && self.tree.in_hidden_branch(d) {
            self.reveal_hidden();
        }
        self.set_dir(d);
    }

    fn set_completed(&mut self, completed: bool) {
        if let Some(Prompt {
            kind: PromptKind::Treespec { completed: c, .. },
            ..
        }) = self.pane.prompt.as_mut()
        {
            *c = completed;
        }
    }

    pub(super) fn treespec_key(&mut self, k: Key) -> Vec<Effect> {
        let Some(PromptKind::Treespec {
            origin,
            origin_window,
            completed,
            hidden_off,
        }) = self.pane.prompt.as_ref().map(|p| p.kind)
        else {
            return Vec::new();
        };
        let text = self.line_text();
        // Esc: back to where Treespec started.
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            self.pane.window = origin_window;
            if hidden_off {
                self.apply_show_hidden(false);
            }
            self.set_dir(origin);
            return redraw();
        }
        // Enter / Shift-Esc: stay on the directory reached; Enter logs it.
        if is(k, KeyCode::Enter) || (k.code == KeyCode::Esc && k.mods.shift) {
            if is(k, KeyCode::Enter) && !self.tree.is_logged(self.pane.dir) {
                self.expand(self.pane.dir);
            }
            self.histories.treespec.push(&text);
            self.close_prompt();
            return redraw();
        }
        let cur = self.pane.dir;
        // `\` or `/`: complete the name and add a separator.
        if matches!(plain_char(k), Some('\\' | '/')) {
            if !self.tree.is_logged(cur) {
                self.expand(cur);
            }
            if !text.ends_with('/') {
                let t = self.path_slash(cur);
                self.set_line(&t);
                self.set_completed(false);
            }
            return redraw();
        }
        // Tab / Shift-Tab: complete, then cycle through siblings.
        if k.code == KeyCode::Tab && !k.mods.ctrl && !k.mods.alt {
            let next = !k.mods.shift;
            let target = if text.ends_with('/') {
                let mut kids = self.tree.visible_children(cur);
                if next {
                    kids.next()
                } else {
                    kids.next_back()
                }
            } else if !completed {
                Some(cur)
            } else {
                self.sibling_of(cur, next)
            };
            let Some(d) = target else {
                return beep();
            };
            let t = self.path_text(d);
            self.set_line(&t);
            self.set_completed(true);
            self.set_dir(d);
            return redraw();
        }
        // Editing or history: navigate along, reject lines leading nowhere.
        let before = self.pane.prompt.as_ref().map(|p| p.line.clone());
        if let Some(entry) = history_key(&mut self.histories.treespec, k) {
            match entry {
                Some(e) => self.set_line(&e),
                None => return Vec::new(),
            }
        } else if !self.edit(k) {
            return Vec::new();
        }
        let new_text = self.line_text();
        if new_text == text {
            return redraw();
        }
        match self.treespec_resolve(&new_text) {
            Some(d) => {
                self.set_completed(false);
                self.go_to(d);
                redraw()
            }
            None => {
                if let (Some(p), Some(b)) = (self.pane.prompt.as_mut(), before) {
                    p.line = b;
                }
                beep()
            }
        }
    }
}
