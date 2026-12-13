// SPDX-License-Identifier: GPL-3.0-or-later

//! Drives (manual 2.8): L logs a directory as a drive of its own, `<` `>`
//! switch between the logged drives, Alt-R releases the current one.
//!
//! All drives are roots of the one tree (see [`crate::tree::Tree::drives`]),
//! so ids, tags, split screen and file operations work across them. The
//! current drive is always the one of the active pane's directory; each
//! drive remembers where the highlight was when it was left. A mount point
//! inside a drive is a door: `+`, Enter, `*`, L and Treespec lead into it as
//! a drive of its own.

use std::path::{Path, PathBuf};

use super::prompt::{history_key, is, menu_char, PromptKind};
use super::{beep, redraw, App, Effect};
use crate::keys::{Key, KeyCode};
use crate::tree::DirId;

impl App {
    /// Makes the drive of the active pane's directory the current one.
    pub(super) fn sync_drive(&mut self) {
        if let Some(top) = self.tree.drive_of(self.pane.dir) {
            self.tree.set_current_drive(top);
        }
    }

    /// Notes where the highlight is on the current drive.
    fn remember_place(&mut self) {
        if let Some(top) = self.tree.drive_of(self.pane.dir) {
            self.drive_places.insert(top, self.pane.dir);
        }
    }

    /// Where the highlight was on the drive of `top`, else its top.
    pub(super) fn place_on(&self, top: DirId) -> DirId {
        self.drive_places
            .get(&top)
            .copied()
            .filter(|&d| self.tree.drive_of(d) == Some(top) && self.tree.is_attached(d))
            .unwrap_or(top)
    }

    /// Goes to directory `d` of drive `top` (made current).
    fn enter_drive(&mut self, top: DirId, d: DirId) {
        self.remember_place();
        self.tree.set_current_drive(top);
        self.go_to(d);
    }

    /// The drive before or after the one of `d`, wrapping; `None` with one
    /// drive.
    pub(super) fn neighbour_drive(&self, d: DirId, next: bool) -> Option<DirId> {
        let drives = self.tree.drives();
        if drives.len() < 2 {
            return None;
        }
        let cur = self.tree.drive_of(d).unwrap_or(self.tree.root());
        let i = drives.iter().position(|&t| t == cur).unwrap_or(0);
        let n = drives.len();
        Some(drives[if next { (i + 1) % n } else { (i + n - 1) % n }])
    }

    /// `<` / `>`: the previous / next logged drive.
    pub(super) fn switch_drive(&mut self, next: bool) -> Vec<Effect> {
        let Some(top) = self.neighbour_drive(self.pane.dir, next) else {
            return Vec::new();
        };
        let place = self.place_on(top);
        self.enter_drive(top, place);
        redraw()
    }

    /// Reads the mount list again and brings the lists up to date if it
    /// changed. A command being asked about is cancelled only if the
    /// change concerns what it refers to; true if it was.
    pub(super) fn mounts_now(&mut self) -> bool {
        if self.is_busy() {
            return false;
        }
        let refers = self.command_paths();
        let before = self.tree.structure_generation();
        let change = self.tree.reload_mounts();
        if change.is_empty() {
            return false;
        }
        let touched = crate::mounts::touches(&change.changed, &refers).is_some();
        if touched {
            // It reads what may be another filesystem now.
            self.cancel_stale_draft();
            let keep = matches!(
                self.pane.prompt.as_ref().map(|p| &p.kind),
                Some(PromptKind::Treespec { .. } | PromptKind::Log)
            );
            if !keep {
                self.close_prompt();
            }
        } else {
            // Nothing it refers to was dropped or moved.
            let now = self.tree.structure_generation();
            self.carry_op_draft(before, now);
            self.carry_dir_draft(before, now);
            self.carry_attr_draft(before, now);
        }
        self.after_mount_change();
        touched
    }

    /// What an open command refers to: the current directory and the
    /// paths of its draft, each also as a real path.
    fn command_paths(&self) -> Vec<PathBuf> {
        let mut out = vec![self.tree.path(self.pane.dir)];
        out.extend(self.op_draft_paths());
        out.extend(self.dir_draft_paths());
        out.extend(self.attr_draft_paths());
        let real: Vec<PathBuf> = (out.iter())
            .map(|p| crate::mounts::real_as_far_as_possible(p))
            .collect();
        out.extend(real);
        out.retain(|p| !p.as_os_str().is_empty());
        out
    }

    /// After the tree dropped what was read under a changed mount: a valid
    /// place on each side, the emptied last drive read again, and the
    /// message.
    pub(super) fn after_mount_change(&mut self) {
        let Some(change) = self.tree.take_mount_note() else {
            return;
        };
        if !self.tree.is_attached(self.pane.dir) {
            let place = self.place_on(self.tree.root());
            self.pane.dir = place;
            self.pane.file_row = 0;
            self.pane.scroll = 0;
            self.clear_list();
        }
        let d = self.tree.nearest_visible(self.pane.dir);
        let top = self.tree.top_of(d);
        if !self.tree.is_logged(top) {
            self.expand(top);
        }
        self.set_dir(d);
        self.fit_inactive();
        if let Some(msg) = change.message() {
            self.set_message(msg);
        }
    }

    // -- L --------------------------------------------------------------------

    /// L: the prompt for the directory to log.
    pub(super) fn log_cmd(&mut self) -> Vec<Effect> {
        if self.is_busy() {
            return beep();
        }
        self.histories.log.end_browse();
        self.open(PromptKind::Log, "");
        redraw()
    }

    pub(super) fn log_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            return redraw();
        }
        if is(k, KeyCode::Enter) {
            let text = self.line_text();
            self.close_prompt();
            return self.log_text(&text);
        }
        if let Some(entry) = history_key(&mut self.histories.log, k) {
            if let Some(e) = entry {
                self.set_line(&e);
            }
            return redraw();
        }
        if self.edit(k) {
            redraw()
        } else {
            Vec::new()
        }
    }

    /// The path an L input means: `~` is the home directory, a relative
    /// path is taken from the current directory.
    fn log_target(&self, text: &str) -> PathBuf {
        let home = || self.home.clone().unwrap_or_else(|| PathBuf::from("/"));
        let path = if text == "~" {
            home()
        } else if let Some(rest) = text.strip_prefix("~/") {
            home().join(rest)
        } else if let Some((raw, rest)) = self.remembered(text) {
            raw.join(rest)
        } else {
            PathBuf::from(text)
        };
        if path.is_absolute() {
            path
        } else {
            self.tree.path(self.pane.dir).join(path)
        }
    }

    fn log_text(&mut self, text: &str) -> Vec<Effect> {
        let text = text.trim();
        if text.is_empty() {
            return redraw();
        }
        let path = self.log_target(text);
        let real = match std::fs::canonicalize(&path) {
            Ok(r) if r.is_dir() => r,
            Ok(_) => {
                self.set_message(format!("{text} is not a directory"));
                return beep();
            }
            Err(e) => {
                self.set_message(format!("{text} is not a directory: {e}"));
                return beep();
            }
        };
        self.histories.log.push(text);
        self.log_path(&real)
    }

    /// Logs the directory at the real path `real` as a drive, or goes
    /// there if a drive holds it already.
    pub(super) fn log_path(&mut self, real: &Path) -> Vec<Effect> {
        self.mounts_now();
        if let Some(d) = self.find_on_drives(real) {
            let top = self.tree.top_of(d);
            self.enter_drive(top, d);
            if !self.tree.is_logged(d) {
                self.expand(d);
            }
            return redraw();
        }
        self.cancel_stale_draft();
        self.remember_place();
        let top = self.tree.add_drive(real.to_owned());
        self.tree.set_current_drive(top);
        self.set_dir(top);
        vec![Effect::LogDrive(top), Effect::Redraw]
    }

    /// The directory at the real path `real` on the drive holding it,
    /// logging the levels on the way; `None` if no drive holds it.
    fn find_on_drives(&mut self, real: &Path) -> Option<DirId> {
        let (top, rel) = self.tree.drive_for(real)?;
        let mut cur = top;
        for name in rel.iter() {
            if !self.tree.is_logged(cur) {
                self.expand(cur);
            }
            cur = match self
                .tree
                .children(cur)
                .iter()
                .copied()
                .find(|&c| self.tree.dir_name(c) == name)
            {
                Some(c) => c,
                // Made since its parent was read.
                None if self.tree.is_logged(cur) => self.tree.add_unlogged_child(cur, name),
                None => return Some(cur),
            };
        }
        Some(cur)
    }

    /// The directory at the real path `real` (logging the levels on the
    /// way); a drive for its mounted area is logged one level first if no
    /// drive holds it.
    pub(super) fn area_dir(&mut self, real: &Path) -> Option<DirId> {
        if self.tree.drive_for(real).is_none() {
            self.mounts_now();
            if self.tree.drive_for(real).is_none() {
                let top = self
                    .tree
                    .mounts()
                    .innermost(real)
                    .unwrap_or(real)
                    .to_owned();
                self.cancel_stale_draft();
                let t = self.tree.add_drive(top);
                self.expand(t);
            }
        }
        self.find_on_drives(real)
    }

    /// `+`, Enter or `*` on a mount point: its own drive.
    pub(super) fn enter_door(&mut self, d: DirId) -> Vec<Effect> {
        let path = self.tree.path(d);
        self.log_path(&path)
    }

    /// The drive behind the mount point `d` (logged one level at once if it
    /// is new: Treespec needs its names now).
    pub(super) fn door_drive_now(&mut self, d: DirId) -> DirId {
        let path = self.tree.path(d);
        let top = match self.tree.drive_for(&path) {
            Some((t, _)) => t,
            None => self.tree.add_drive(path),
        };
        if !self.tree.is_logged(top) {
            self.expand(top);
        }
        top
    }

    // -- Alt-R ----------------------------------------------------------------

    /// Alt-R: releases the current drive; asks first if it holds tagged
    /// files. The last drive stays.
    pub(super) fn release_drive_cmd(&mut self) -> Vec<Effect> {
        if self.is_busy() {
            return beep();
        }
        let top = self
            .tree
            .drive_of(self.pane.dir)
            .unwrap_or(self.tree.root());
        if self.tree.drives().len() < 2 {
            self.set_message("The last drive stays logged");
            return beep();
        }
        let tagged = self.tree.drive_tagged(top);
        if tagged == 0 {
            return self.release_drive_now(top);
        }
        let info = format!(
            "Release {} with {tagged} tagged file{}? (Y/N)",
            self.tree.path(top).display(),
            if tagged == 1 { "" } else { "s" }
        );
        self.open_info(PromptKind::ReleaseDrive, "", info);
        redraw()
    }

    pub(super) fn release_drive_key(&mut self, k: Key) -> Vec<Effect> {
        self.close_prompt();
        if menu_char(k) != Some('y') {
            return redraw();
        }
        let top = self
            .tree
            .drive_of(self.pane.dir)
            .unwrap_or(self.tree.root());
        self.release_drive_now(top)
    }

    fn release_drive_now(&mut self, top: DirId) -> Vec<Effect> {
        let path = self.tree.path(top);
        self.cancel_stale_draft();
        if !self.tree.release_drive(top) {
            return beep();
        }
        self.drive_places.remove(&top);
        let now = self.tree.root();
        let place = self.place_on(now);
        self.pane.dir = place;
        self.pane.file_row = 0;
        self.pane.scroll = 0;
        self.clear_list();
        self.refresh();
        self.set_message(format!("Released {}", path.display()));
        redraw()
    }
}
