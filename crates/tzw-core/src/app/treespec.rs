// SPDX-License-Identifier: GPL-3.0-or-later

//! Treespec navigation (manual 1.3.3) without drive letters, `%VAR%`, the F5
//! edit mode and the F6 directory list. The line holds a Linux path; every
//! edit navigates to the matching directory, edits leading nowhere are
//! rejected with a beep.

use std::path::{Path, PathBuf};

use super::fileops::is_lossy;
use super::prompt::{history_key, is, plain_char, Prompt, PromptKind};
use super::{beep, redraw, App, Effect};
use crate::input::InputLine;
use crate::keys::{Key, KeyCode, Window};
use crate::tree::DirId;
use crate::view::WindowKind;

impl App {
    /// Path of `d` as text (lossy UTF-8).
    fn path_text(&self, d: DirId) -> String {
        self.tree.path(d).to_string_lossy().into_owned()
    }

    /// Path of `d` with a trailing `/`, for the input line.
    fn path_slash(&mut self, d: DirId) -> String {
        let mut s = self.path_text(d);
        if !s.ends_with('/') {
            s.push('/');
        }
        self.remember_line(&s, d);
        s
    }

    /// A line that does not spell its directory exactly (a name that is not
    /// UTF-8) is remembered with it.
    fn remember_line(&mut self, text: &str, d: DirId) {
        let path = self.tree.path(d);
        if is_lossy(text.trim_end_matches('/'), &path) {
            self.raw_dests.insert(text.to_string(), path);
        }
    }

    /// The remembered directory a line starts with, and what follows it.
    pub(super) fn remembered<'a>(&self, text: &'a str) -> Option<(PathBuf, &'a str)> {
        self.raw_dests
            .iter()
            .filter(|(k, _)| text == k.as_str() || (k.ends_with('/') && text.starts_with(*k)))
            .max_by_key(|(k, _)| k.len())
            .map(|(k, p)| (p.clone(), &text[k.len()..]))
    }

    /// The directory at exactly `path`, logging (and raising the root) as
    /// need be.
    fn exact_dir(&mut self, path: &Path) -> Option<DirId> {
        let (mut cur, root) = loop {
            // The drive holding it (the innermost one if several do).
            let hit = (self.tree.drives().iter())
                .map(|&t| (t, self.tree.path(t)))
                .filter(|(_, p)| path.starts_with(p))
                .max_by_key(|(_, p)| p.as_os_str().len());
            if let Some(found) = hit {
                break found;
            }
            if self.is_busy() {
                return None;
            }
            if !self.tree.raise_root() {
                let real = self.tree.real_of(Path::new(path))?;
                return self.area_dir(&real);
            }
        };
        for name in path.strip_prefix(&root).ok()?.iter() {
            if self.tree.is_door(cur) {
                cur = self.door_drive_now(cur);
            }
            if !self.tree.is_logged(cur) {
                self.expand(cur);
            }
            cur = (self.tree.children(cur).iter().copied())
                .find(|&c| self.tree.dir_name(c) == name)?;
        }
        Some(cur)
    }

    /// Child of `d` matching `part`: exact name, else the first name starting
    /// with `part`, else the first starting with it case-insensitively. A
    /// `part` with a replacement character must fit one name only: it may
    /// stand for different bytes.
    fn child_matching(&self, d: DirId, part: &str) -> Option<DirId> {
        let kids = self.tree.children(d);
        let name = |c: &DirId| self.tree.dir_name(*c).to_string_lossy().into_owned();
        let lower = part.to_lowercase();
        let tiers: [&dyn Fn(&str) -> bool; 3] = [&|n| n == part, &|n| n.starts_with(part), &|n| {
            n.to_lowercase().starts_with(&lower)
        }];
        for fits in tiers {
            let mut hits = kids.iter().filter(|c| fits(&name(c)));
            if let Some(&first) = hits.next() {
                let ambiguous = part.contains('\u{fffd}') && hits.next().is_some();
                return (!ambiguous).then_some(first);
            }
        }
        None
    }

    /// The directory a Treespec line leads to, if any.
    /// Levels passed on the way are logged if need be (1.3.3).
    /// A line leading above the root raises the root (the tree begins at
    /// the start directory, not at `/`).
    fn treespec_resolve(&mut self, text: &str) -> Option<DirId> {
        if let Some((path, rest)) = self.remembered(text) {
            let dir = self.exact_dir(&path)?;
            return self.treespec_descend(dir, rest);
        }
        let (root, rest) = loop {
            let current = self.tree.root();
            let mut order = vec![current];
            order.extend(self.tree.drives().iter().filter(|&&t| t != current));
            // Part of a drive's own path, not ending in `/`: still there.
            if !text.ends_with('/') {
                let partial = order.iter().copied().find(|&t| {
                    let p = self.path_text(t);
                    p.trim_end_matches('/').starts_with(text)
                });
                if let Some(t) = partial {
                    return Some(t);
                }
            }
            // Below a drive: the innermost drive holding it.
            let below = (order.iter().copied())
                .filter_map(|t| {
                    let p = self.path_text(t);
                    let r = p.trim_end_matches('/');
                    let rest = text.strip_prefix(r)?.strip_prefix('/')?;
                    Some((t, r.len(), rest))
                })
                .max_by_key(|(_, len, _)| *len);
            if let Some((t, _, rest)) = below {
                break (t, rest);
            }
            // On the way to a drive (`/`, `/home/`): raising the root to
            // it would take in other drives, so that waits until the line
            // leads somewhere else.
            if self.tree.raise_takes_drive(current) {
                let on_way = order
                    .iter()
                    .copied()
                    .find(|&t| self.path_text(t).starts_with(text));
                if let Some(t) = on_way {
                    return Some(t);
                }
            }
            if !text.starts_with('/') || self.is_busy() {
                return None;
            }
            if !self.tree.raise_root() {
                // Above a mount point: another mounted area.
                return self.treespec_other_area(text);
            }
        };
        self.treespec_descend(root, rest)
    }

    /// A line leading out of the drive's mounted area: the drive of the
    /// area it leads to, logged if there is none yet.
    fn treespec_other_area(&mut self, text: &str) -> Option<DirId> {
        let cut = text.rfind('/')? + 1;
        let (dir_text, rest) = text.split_at(cut);
        let real = self.tree.real_of(Path::new(dir_text))?;
        let d = self.area_dir(&real)?;
        self.treespec_descend(d, rest)
    }

    /// Follows the names of `rest` down from `cur`.
    fn treespec_descend(&mut self, mut cur: DirId, rest: &str) -> Option<DirId> {
        for part in rest.split('/').filter(|p| !p.is_empty()) {
            if self.tree.is_door(cur) {
                cur = self.door_drive_now(cur);
            }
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
                self.treespec_collapsed = (self.tree.attached_dirs().into_iter())
                    .filter(|&d| self.tree.is_collapsed(d))
                    .collect();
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
    pub(super) fn treespec_take(&mut self, path: &Path) {
        let line = format!("{}/", path.to_string_lossy().trim_end_matches('/'));
        if is_lossy(line.trim_end_matches('/'), path) {
            self.raw_dests.insert(line.clone(), path.to_owned());
        }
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
    pub(super) fn go_to(&mut self, d: DirId) {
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

    /// Collapses what was collapsed when Treespec opened, on both sides. A
    /// directory that has lost its subdirectories meanwhile stays as it is.
    fn collapse_again(&mut self) {
        for d in std::mem::take(&mut self.treespec_collapsed) {
            if self.tree.is_attached(d) && !self.tree.children(d).is_empty() {
                self.tree.set_collapsed(d, true);
            }
        }
        self.collapse_inactive();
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
            self.collapse_again();
            self.set_dir(origin);
            return redraw();
        }
        // Enter / Shift-Esc: stay on the directory reached; Enter logs it.
        if is(k, KeyCode::Enter) || (k.code == KeyCode::Esc && k.mods.shift) {
            self.histories.treespec.push(&text);
            self.close_prompt();
            if is(k, KeyCode::Enter) && !self.tree.is_logged(self.pane.dir) {
                if self.tree.is_door(self.pane.dir) {
                    return self.enter_door(self.pane.dir);
                }
                self.expand(self.pane.dir);
            }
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
            self.remember_line(&t, d);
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
        self.treespec_follow(&text, before)
    }

    /// After the Treespec line changed from `text`: goes where it leads, or
    /// takes the change back if it leads nowhere.
    pub(super) fn treespec_follow(&mut self, text: &str, before: Option<InputLine>) -> Vec<Effect> {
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
