// SPDX-License-Identifier: GPL-3.0-or-later

//! The directory commands of the Directory Window (manual 2.2, 2.4, 3.2):
//! Make, Rename and Delete. Each ends in an [`OpRequest::Dir`] that the
//! front end runs like a file operation (see [`crate::dirops::run`]).
//!
//! The prompts only read the disk. A draft remembers which directory it was
//! opened for (id, name, device/inode, structure generation) and every
//! confirming step checks that it is still that one.

use std::fs;

use super::fileops::{is_char, STALE_MSG};
use super::prompt::{history_key, is};
use super::{beep, redraw, App, Effect, OpRequest, PromptKind};
use crate::dirops::{self, DirAction, DirOp, Ident};
use crate::keys::{Key, KeyCode};
use crate::tree::DirId;

/// A directory command between its key and its request.
#[derive(Debug, Clone)]
pub(super) struct DirDraft {
    dir: DirId,
    name: std::ffi::OsString,
    ident: Ident,
    generation: u64,
}

impl App {
    /// A draft for the current directory; `None` with a message if it
    /// cannot be read.
    fn dir_draft_now(&mut self) -> Option<DirDraft> {
        let dir = self.pane.dir;
        match dirops::ident_at(&self.tree.path(dir)) {
            Ok(ident) => Some(DirDraft {
                dir,
                name: self.tree.dir_name(dir).to_owned(),
                ident,
                generation: self.tree.structure_generation(),
            }),
            Err(e) => {
                self.set_message(format!("Cannot read this directory: {e}"));
                None
            }
        }
    }

    /// Refuses the command for the root of the tree.
    fn not_root(&mut self, verb: &str) -> bool {
        if self.tree.parent(self.pane.dir).is_some() {
            return true;
        }
        self.set_message(format!("The root of the tree cannot be {verb}"));
        false
    }

    fn open_dir_prompt(
        &mut self,
        draft: DirDraft,
        kind: PromptKind,
        text: &str,
        info: String,
    ) -> Vec<Effect> {
        self.dir_draft = Some(draft);
        self.open_info(kind, text, info);
        redraw()
    }

    fn name_text(&self) -> String {
        self.tree
            .dir_name(self.pane.dir)
            .to_string_lossy()
            .into_owned()
    }

    pub(super) fn make_dir_cmd(&mut self) -> Vec<Effect> {
        let Some(draft) = self.dir_draft_now() else {
            return beep();
        };
        let info = format!("Make directory below {}:", self.name_text());
        self.open_dir_prompt(draft, PromptKind::MakeDir, "", info)
    }

    pub(super) fn dir_rename_cmd(&mut self) -> Vec<Effect> {
        if !self.not_root("renamed") {
            return beep();
        }
        let Some(draft) = self.dir_draft_now() else {
            return beep();
        };
        let name = self.name_text();
        self.histories.rename.end_browse();
        let info = format!("Rename directory {name} as:");
        self.open_dir_prompt(draft, PromptKind::DirRename, &name, info)
    }

    pub(super) fn dir_delete_cmd(&mut self) -> Vec<Effect> {
        if !self.not_root("deleted") {
            return beep();
        }
        let Some(draft) = self.dir_draft_now() else {
            return beep();
        };
        match dirops::is_empty_on_disk(&self.tree.path(draft.dir)) {
            Ok(true) => {}
            Ok(false) => {
                self.set_message("Directory is not empty (Alt-P prunes the whole branch)");
                return beep();
            }
            Err(e) => {
                self.set_message(format!("Cannot read this directory: {e}"));
                return beep();
            }
        }
        let info = format!("Delete directory {}? (Y/N)", self.name_text());
        self.open_dir_prompt(draft, PromptKind::DirDelete, "", info)
    }

    pub(super) fn prune_cmd(&mut self) -> Vec<Effect> {
        if !self.not_root("pruned") {
            return beep();
        }
        let Some(draft) = self.dir_draft_now() else {
            return beep();
        };
        let path = self.tree.path(draft.dir);
        if let Some(why) = dirops::protected(&path, self.home.as_deref()) {
            self.set_message(format!("Cannot prune {why}"));
            return beep();
        }
        let unlogged = !dirops::branch_logged(&self.tree, draft.dir);
        let info = path.display().to_string();
        self.open_dir_prompt(draft, PromptKind::Prune { unlogged }, "", info)
    }

    pub(super) fn prune_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            return self.cancel_dir();
        }
        if is(k, KeyCode::Enter) {
            if !self.line_text().eq_ignore_ascii_case("prune") {
                self.cancel_dir();
                self.set_message("Prune cancelled, nothing deleted");
                return redraw();
            }
            let home = self.home.clone();
            return self.finish_dir(DirAction::Prune { home });
        }
        if self.edit(k) {
            redraw()
        } else {
            Vec::new()
        }
    }

    pub(super) fn cancel_dir(&mut self) -> Vec<Effect> {
        self.close_prompt();
        self.dir_draft = None;
        redraw()
    }

    fn fail_dir(&mut self, msg: String) -> Vec<Effect> {
        self.cancel_dir();
        self.set_message(msg);
        beep()
    }

    /// The draft, if its directory is still the one it was made for.
    fn fresh_dir(&mut self) -> Result<DirDraft, Vec<Effect>> {
        let fresh = self.dir_draft.as_ref().filter(|d| {
            d.generation == self.tree.structure_generation()
                && (d.dir.0 as usize) < self.tree.dir_count()
                && self.tree.is_attached(d.dir)
                && self.tree.dir_name(d.dir) == d.name
                && dirops::ident_at(&self.tree.path(d.dir)).is_ok_and(|i| i == d.ident)
        });
        match fresh {
            Some(d) => Ok(d.clone()),
            None => Err(self.fail_dir(STALE_MSG.into())),
        }
    }

    /// Ends the draft with its request.
    fn finish_dir(&mut self, action: DirAction) -> Vec<Effect> {
        let d = match self.fresh_dir() {
            Ok(d) => d,
            Err(fx) => return fx,
        };
        self.cancel_dir();
        vec![Effect::StartOp(OpRequest::Dir(DirOp {
            dir: d.dir,
            name: d.name,
            ident: d.ident,
            action,
        }))]
    }

    /// Shows `e` in front of the label and keeps the prompt open.
    fn prompt_error(&mut self, e: &str) -> Vec<Effect> {
        if let Some(p) = self.pane.prompt.as_mut() {
            let label = p.info.rsplit("  ").next().unwrap_or_default().to_owned();
            p.info = format!("Error: {e}.  {label}");
        }
        beep()
    }

    pub(super) fn make_dir_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            return self.cancel_dir();
        }
        if is(k, KeyCode::Enter) {
            let parts = match dirops::parse_new_dir(&self.line_text()) {
                Ok(p) => p,
                Err(e) => return self.prompt_error(e),
            };
            let d = match self.fresh_dir() {
                Ok(d) => d,
                Err(fx) => return fx,
            };
            let mut target = self.tree.path(d.dir);
            target.extend(&parts);
            if fs::symlink_metadata(&target).is_ok() {
                return self.fail_dir(format!("{} already exists", target.display()));
            }
            return self.finish_dir(DirAction::Make(parts));
        }
        if self.edit(k) {
            redraw()
        } else {
            Vec::new()
        }
    }

    pub(super) fn dir_rename_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            return self.cancel_dir();
        }
        if is(k, KeyCode::Enter) {
            let text = self.line_text();
            let d = match self.fresh_dir() {
                Ok(d) => d,
                Err(fx) => return fx,
            };
            // The prefill is the (lossy) display name: confirmed as it is it
            // means "unchanged", also for a non-UTF-8 name.
            if text == d.name.to_string_lossy() {
                self.cancel_dir();
                self.set_message("Name unchanged");
                return redraw();
            }
            if let Err(e) = dirops::check_plain_name(&text) {
                return self.prompt_error(e);
            }
            self.histories.rename.push(&text);
            let target = self.tree.path(d.dir).with_file_name(&text);
            if fs::symlink_metadata(&target).is_ok() {
                return self.fail_dir(format!("{text} already exists"));
            }
            return self.finish_dir(DirAction::Rename(text.into()));
        }
        if let Some(entry) = history_key(&mut self.histories.rename, k) {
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

    pub(super) fn dir_delete_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) || is_char(k, 'n') {
            return self.cancel_dir();
        }
        if is_char(k, 'y') {
            let d = match self.fresh_dir() {
                Ok(d) => d,
                Err(fx) => return fx,
            };
            if !dirops::is_empty_on_disk(&self.tree.path(d.dir)).is_ok_and(|e| e) {
                return self
                    .fail_dir("Directory is not empty (Alt-P prunes the whole branch)".into());
            }
            return self.finish_dir(DirAction::Delete);
        }
        beep()
    }
}
