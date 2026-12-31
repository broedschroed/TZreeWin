// SPDX-License-Identifier: GPL-3.0-or-later

//! The directory commands of the Directory Window (manual 2.2, 2.4, 3.2):
//! Make, Rename, Delete, Prune, Graft and Mirror. Each ends in an [`OpRequest::Dir`] that the
//! front end runs like a file operation (see [`crate::dirops::run`]).
//!
//! The prompts only read the disk. A draft remembers which directory it was
//! opened for (id, name, device/inode, structure generation) and every
//! confirming step checks that it is still that one.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, PathBuf};

use super::fileops::{is_char, is_lossy, STALE_MSG};
use super::prompt::{history_key, is};
use super::{beep, redraw, App, Effect, OpRequest, PathMode, PromptKind};
use crate::dirops::{self, DirAction, DirOp, Ident};
use crate::keys::{Key, KeyCode};
use crate::ops::Conflict;
use crate::tree::DirId;

/// A directory command between its key and its request.
#[derive(Debug, Clone)]
pub(super) struct DirDraft {
    pub(super) dir: DirId,
    name: std::ffi::OsString,
    ident: Ident,
    generation: u64,
    /// Destination prompt (Graft, Mirror): Tab candidates and position,
    /// the accepted destination and the replace option.
    pub(super) tabs: Vec<(String, PathBuf)>,
    tab: Option<usize>,
    pub(super) dest: PathBuf,
    replace: Option<Conflict>,
    /// C / Alt-C (`Some(true)`: the branch).
    pub(super) compare: Option<bool>,
}

impl App {
    /// The open directory command is a Mirror (it has a replace option);
    /// `None` without one.
    pub(super) fn dir_draft_is_mirror(&self) -> Option<bool> {
        self.dir_draft.as_ref().map(|d| d.replace.is_some())
    }

    pub(super) fn dir_draft_generation(&self) -> Option<u64> {
        self.dir_draft.as_ref().map(|d| d.generation)
    }

    /// The paths the directory command being asked about refers to, and
    /// a generation update for a mount change that did not concern it.
    pub(super) fn dir_draft_paths(&self) -> Vec<PathBuf> {
        let Some(d) = self.dir_draft.as_ref() else {
            return Vec::new();
        };
        let mut out = vec![d.dest.clone()];
        if (d.dir.0 as usize) < self.tree.dir_count() {
            out.push(self.tree.path(d.dir));
        }
        out
    }

    pub(super) fn carry_dir_draft(&mut self, before: u64, now: u64) {
        if let Some(d) = self.dir_draft.as_mut().filter(|d| d.generation == before) {
            d.generation = now;
        }
    }

    pub(super) fn set_dir_draft_generation(&mut self, generation: u64) {
        if let Some(d) = self.dir_draft.as_mut() {
            d.generation = generation;
        }
    }

    /// A draft for the current directory; `None` with a message if it
    /// cannot be read.
    pub(super) fn dir_draft_now(&mut self) -> Option<DirDraft> {
        let dir = self.pane.dir;
        match dirops::ident_at(&self.tree.path(dir)) {
            Ok(ident) => Some(DirDraft {
                dir,
                name: self.tree.dir_name(dir).to_owned(),
                ident,
                generation: self.tree.structure_generation(),
                tabs: Vec::new(),
                tab: None,
                dest: PathBuf::new(),
                replace: None,
                compare: None,
            }),
            Err(e) => {
                self.set_message(format!("Cannot read this directory: {e}"));
                None
            }
        }
    }

    /// Refuses `action` on the current directory where a mount point
    /// forbids it (the mount list read again first).
    fn mount_ok(&mut self, action: &DirAction) -> bool {
        self.mounts_now();
        match dirops::mount_refusal(&self.tree, self.pane.dir, action) {
            Some(why) => {
                self.set_message(why);
                false
            }
            None => true,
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

    pub(super) fn open_dir_prompt(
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
        if !self.mount_ok(&DirAction::Rename(Default::default())) || !self.not_root("renamed") {
            return beep();
        }
        let Some(draft) = self.dir_draft_now() else {
            return beep();
        };
        let name = self.name_text();
        self.histories.rename.end_browse();
        let info = format!("Rename directory {name} as:");
        let utf8 = self.tree.dir_name(self.pane.dir).to_str().is_some();
        let fx = self.open_dir_prompt(draft, PromptKind::DirRename, &name, info);
        self.case_edit = Some(crate::casing::CaseEdit::new(&name, utf8));
        self.select_line();
        fx
    }

    pub(super) fn dir_delete_cmd(&mut self) -> Vec<Effect> {
        if !self.mount_ok(&DirAction::Delete) || !self.not_root("deleted") {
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
        if !self.mount_ok(&DirAction::Prune { home: None }) || !self.not_root("pruned") {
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

    pub(super) fn graft_cmd(&mut self) -> Vec<Effect> {
        let graft = DirAction::Graft {
            dest: PathBuf::new(),
            home: None,
        };
        if !self.mount_ok(&graft) || !self.not_root("moved") {
            return beep();
        }
        let Some(draft) = self.dir_draft_now() else {
            return beep();
        };
        if let Some(why) = dirops::protected(&self.tree.path(draft.dir), self.home.as_deref()) {
            self.set_message(format!("Cannot graft {why}"));
            return beep();
        }
        self.open_dest_prompt(draft, PromptKind::GraftDest)
    }

    pub(super) fn mirror_cmd(&mut self) -> Vec<Effect> {
        let mirror = DirAction::Mirror {
            dest: PathBuf::new(),
            below: Vec::new(),
            replace: Conflict::Newer,
        };
        if !self.mount_ok(&mirror) {
            return beep();
        }
        let Some(mut draft) = self.dir_draft_now() else {
            return beep();
        };
        if !self.tree.is_logged(draft.dir) {
            self.set_message("The directory is not logged: nothing to mirror");
            return beep();
        }
        let replace = Conflict::Newer;
        draft.replace = Some(replace);
        let unlogged = !dirops::branch_logged(&self.tree, draft.dir);
        self.open_dest_prompt(draft, PromptKind::MirrorDest { replace, unlogged })
    }

    fn open_dest_prompt(&mut self, mut draft: DirDraft, kind: PromptKind) -> Vec<Effect> {
        let (default, tabs) = self.dest_candidates(true);
        draft.tabs = tabs;
        self.histories.dest.end_browse();
        let name = self.name_text();
        self.open_dir_prompt(draft, kind, &default.0, name)
    }

    /// The `To:` line of Graft and Mirror: as for Copy, and F4 for the
    /// replace option of Mirror.
    pub(super) fn dir_dest_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            return self.cancel_dir();
        }
        let compare = matches!(
            self.pane.prompt.as_ref().map(|p| p.kind),
            Some(PromptKind::CompareDest)
        );
        if is(k, KeyCode::Enter) {
            return if compare {
                self.accept_compare_dest()
            } else {
                self.accept_dir_dest()
            };
        }
        if is(k, KeyCode::F(4)) {
            return self.cycle_replace();
        }
        if k.code == KeyCode::Tab && !k.mods.ctrl && !k.mods.alt {
            let Some(d) = self.dir_draft.as_mut() else {
                return beep();
            };
            let n = d.tabs.len();
            if n == 0 {
                return beep();
            }
            let i = match (d.tab, k.mods.shift) {
                (None, false) => 0,
                (None, true) => n - 1,
                (Some(i), false) => (i + 1) % n,
                (Some(i), true) => (i + n - 1) % n,
            };
            d.tab = Some(i);
            let t = d.tabs[i].0.clone();
            self.set_line(&t);
            return redraw();
        }
        let history = if compare {
            &mut self.histories.compare
        } else {
            &mut self.histories.dest
        };
        if let Some(entry) = history_key(history, k) {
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

    /// F4: Older, Diff, Always, neVer.
    fn cycle_replace(&mut self) -> Vec<Effect> {
        let Some(p) = self.pane.prompt.as_mut() else {
            return Vec::new();
        };
        let PromptKind::MirrorDest { replace, unlogged } = p.kind else {
            return Vec::new();
        };
        let replace = match replace {
            Conflict::Newer => Conflict::Diff,
            Conflict::Diff => Conflict::Overwrite,
            Conflict::Overwrite => Conflict::Skip,
            _ => Conflict::Newer,
        };
        p.kind = PromptKind::MirrorDest { replace, unlogged };
        if let Some(d) = self.dir_draft.as_mut() {
            d.replace = Some(replace);
        }
        redraw()
    }

    fn accept_dir_dest(&mut self) -> Vec<Effect> {
        let text = self.line_text();
        if text.trim().is_empty() {
            return beep();
        }
        let dest = self.dest_for_text(&text);
        self.histories.dest.push(&text);
        if is_lossy(&text, &dest) {
            self.raw_dests.insert(text, dest.clone());
        }
        let d = match self.fresh_dir() {
            Ok(d) => d,
            Err(fx) => return fx,
        };
        if let Err(e) = dirops::check_new_levels(&dest) {
            return self.fail_dir(format!("{}: {e}", dest.display()));
        }
        let src = self.tree.path(d.dir);
        match dirops::is_inside(&src, &dest) {
            Ok(false) => {}
            Ok(true) => {
                return self.fail_dir(format!("{} is inside the branch itself", dest.display()))
            }
            Err(e) => return self.fail_dir(format!("{}: {e}", dest.display())),
        }
        let meta = fs::metadata(&dest);
        if meta.as_ref().is_ok_and(|m| !m.is_dir()) {
            return self.fail_dir(format!("{} is not a directory", dest.display()));
        }
        if d.replace.is_none() {
            // Graft.
            let parent = src.parent().and_then(|p| fs::metadata(p).ok());
            let same = |a: &fs::Metadata| {
                parent
                    .as_ref()
                    .is_some_and(|p| (a.dev(), a.ino()) == (p.dev(), p.ino()))
            };
            if meta.as_ref().is_ok_and(same) {
                return self.fail_dir("The branch is already there".into());
            }
            if fs::symlink_metadata(dest.join(&d.name)).is_ok() {
                return self.fail_dir(format!("{} already exists", dest.join(&d.name).display()));
            }
        }
        if let Some(draft) = self.dir_draft.as_mut() {
            draft.dest = dest.clone();
        }
        if meta.is_err() {
            let info = dest.display().to_string();
            self.open_info(PromptKind::MakePath, "", info);
            return redraw();
        }
        self.after_dir_dest()
    }

    /// After `To:` (and "Make new path?").
    pub(super) fn after_dir_dest(&mut self) -> Vec<Effect> {
        let d = match self.fresh_dir() {
            Ok(d) => d,
            Err(fx) => return fx,
        };
        if d.replace.is_none() {
            let home = self.home.clone();
            return self.finish_dir(DirAction::Graft { dest: d.dest, home });
        }
        if self.tree.path(d.dir).parent().is_none() {
            return self.finish_mirror(PathMode::Relative);
        }
        self.open(
            PromptKind::SourcePaths {
                mode: PathMode::Current,
            },
            "",
        );
        redraw()
    }

    /// Ends the Mirror with the chosen source path mode (3.1.3).
    pub(super) fn finish_mirror(&mut self, mode: PathMode) -> Vec<Effect> {
        let d = match self.fresh_dir() {
            Ok(d) => d,
            Err(fx) => return fx,
        };
        let src = self.tree.path(d.dir);
        let below = match mode {
            PathMode::Relative => Vec::new(),
            PathMode::Current => src.file_name().map(OsStr::to_owned).into_iter().collect(),
            PathMode::Full => src
                .components()
                .filter_map(|c| match c {
                    Component::Normal(n) => Some(n.to_owned()),
                    _ => None,
                })
                .collect(),
        };
        let Some(replace) = d.replace else {
            return self.cancel_dir();
        };
        self.finish_dir(DirAction::Mirror {
            dest: d.dest,
            below,
            replace,
        })
    }

    pub(super) fn cancel_dir(&mut self) -> Vec<Effect> {
        self.close_prompt();
        self.dir_draft = None;
        redraw()
    }

    pub(super) fn fail_dir(&mut self, msg: String) -> Vec<Effect> {
        self.cancel_dir();
        self.set_message(msg);
        beep()
    }

    /// The draft, if its directory is still the one it was made for.
    pub(super) fn fresh_dir(&mut self) -> Result<DirDraft, Vec<Effect>> {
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
        // A mount may have come since the question: then the question
        // was about what may be another filesystem now, and it goes.
        if self.mounts_now() {
            return beep();
        }
        if let Some(d) = self.dir_draft.as_ref().map(|d| d.dir) {
            if (d.0 as usize) < self.tree.dir_count() {
                if let Some(why) = dirops::mount_refusal(&self.tree, d, &action) {
                    return self.fail_dir(why);
                }
            }
        }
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
        if let Some(fx) = self.case_key(k) {
            return fx;
        }
        if let Some(fx) = self.selection_key(k) {
            return fx;
        }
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
                self.select_line();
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
