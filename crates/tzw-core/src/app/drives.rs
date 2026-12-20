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
use crate::volumes::{Address, UnmountError, Volume, VolumeKind};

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
            self.carry_date_draft(before, now);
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
        out.extend(self.date_draft_paths());
        let real: Vec<PathBuf> = (out.iter())
            .map(|p| self.tree.mounts().real_as_far_as_possible(p))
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

    /// L: the prompt for the directory or address to log, with the list of
    /// drives, volumes, shares and recent entries above it.
    pub(super) fn log_cmd(&mut self) -> Vec<Effect> {
        if self.is_busy() {
            return beep();
        }
        self.histories.log.end_browse();
        self.open(PromptKind::Log, "");
        self.log_list = Some(self.build_log_list());
        vec![Effect::ListVolumes, Effect::Redraw]
    }

    /// The L list, while the L prompt is open.
    pub fn log_list(&self) -> Option<&LogList> {
        let open = matches!(
            self.pane.prompt.as_ref().map(|p| p.kind),
            Some(PromptKind::Log)
        );
        self.log_list.as_ref().filter(|_| open)
    }

    /// The volumes and shares as the front end lists them now; an open L
    /// list shows them.
    pub fn set_volumes(&mut self, volumes: Vec<Volume>) {
        self.volumes = volumes;
        if self.log_list().is_some() {
            let old = self.log_list.take().unwrap_or_default();
            let mut new = self.build_log_list();
            // The same entry stays selected.
            new.selected = (old.selected)
                .and_then(|i| old.entries.get(i))
                .and_then(|e| new.entries.iter().position(|n| n.action == e.action));
            new.typed = old.typed;
            self.log_list = Some(new);
        }
    }

    /// For the start only: see [`Tree::accept_mounts`].
    pub fn accept_mounts(&mut self) {
        self.with_real_tree(|app| app.tree.accept_mounts());
    }

    /// The volumes and shares as last listed.
    pub fn volumes(&self) -> &[Volume] {
        &self.volumes
    }

    /// `path` as shown to people: a path on a network share as its
    /// address (`smb://server/share/dir`).
    pub fn shown_path(&self, path: &Path) -> String {
        (self.tree.mounts().address_of(path)).unwrap_or_else(|| path.display().to_string())
    }

    fn build_log_list(&self) -> LogList {
        let mut entries = Vec::new();
        let tops: Vec<PathBuf> = (self.tree.drives().iter())
            .map(|&t| self.tree.path(t))
            .collect();
        for (&t, path) in self.tree.drives().iter().zip(&tops) {
            entries.push(LogEntry {
                kind: LogEntryKind::Drive,
                label: self.shown_path(path),
                detail: "logged".into(),
                action: LogAction::Drive(t),
            });
        }
        let mounted = |v: &&Volume| v.path.as_ref().is_some_and(|p| !tops.contains(p));
        for v in (self.volumes.iter())
            .filter(|v| v.kind == VolumeKind::Device)
            .filter(mounted)
        {
            let path = v.path.clone().unwrap_or_default();
            entries.push(LogEntry {
                kind: LogEntryKind::Volume,
                label: v.name.clone(),
                detail: path.display().to_string(),
                action: LogAction::Path(path),
            });
        }
        for v in (self.volumes.iter()).filter(|v| v.kind == VolumeKind::Device && v.path.is_none())
        {
            entries.push(LogEntry {
                kind: LogEntryKind::Mountable,
                label: v.name.clone(),
                detail: "not mounted".into(),
                action: LogAction::Mount {
                    id: v.id.clone(),
                    name: v.name.clone(),
                },
            });
        }
        for v in (self.volumes.iter())
            .filter(|v| v.kind == VolumeKind::Share)
            .filter(mounted)
        {
            let path = v.path.clone().unwrap_or_default();
            let label = (v.address.clone())
                .or_else(|| self.tree.mounts().address_of(&path))
                .unwrap_or_else(|| v.name.clone());
            entries.push(LogEntry {
                kind: LogEntryKind::Share,
                label,
                detail: v.name.clone(),
                action: LogAction::Path(path),
            });
        }
        let shown: Vec<String> = (entries.iter())
            .flat_map(|e| [e.label.clone(), e.detail.clone()])
            .chain(tops.iter().map(|p| p.display().to_string()))
            .collect();
        let mut recent: Vec<String> = Vec::new();
        for h in self.histories.log.entries().iter().rev() {
            if recent.len() == RECENT || shown.contains(h) || recent.contains(h) {
                continue;
            }
            recent.push(h.clone());
        }
        // The newest next to the input line.
        for h in recent.into_iter().rev() {
            entries.push(LogEntry {
                kind: LogEntryKind::Recent,
                label: h.clone(),
                detail: "recent".into(),
                action: LogAction::Text(h),
            });
        }
        LogList {
            entries,
            selected: None,
            typed: String::new(),
        }
    }

    /// Up / Down in the L list: moves the selection; the line shows what
    /// is selected. Down from the last entry goes back to the line.
    fn log_select(&mut self, up: bool) -> Vec<Effect> {
        let line = self.line_text();
        let Some(list) = self.log_list.as_mut() else {
            return Vec::new();
        };
        let n = list.entries.len();
        if n == 0 {
            return beep();
        }
        if list.selected.is_none() {
            list.typed = line;
        }
        list.selected = match (list.selected, up) {
            (None, true) => Some(n - 1),
            (None, false) => return beep(),
            (Some(i), true) => Some(i.saturating_sub(1)),
            (Some(i), false) if i + 1 < n => Some(i + 1),
            (Some(_), false) => None,
        };
        let text = (list.selected)
            .and_then(|i| list.entries.get(i))
            .map(LogEntry::line_text)
            .unwrap_or_else(|| list.typed.clone());
        self.set_line(&text);
        redraw()
    }

    pub(super) fn log_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            return redraw();
        }
        if is(k, KeyCode::Enter) {
            let text = self.line_text();
            // The selection counts while the line shows it.
            let chosen = (self.log_list())
                .and_then(|l| l.selected.and_then(|i| l.entries.get(i)))
                .filter(|e| e.line_text() == text)
                .cloned();
            self.close_prompt();
            return match chosen {
                Some(e) => self.log_entry(e),
                None => self.log_text(&text),
            };
        }
        if is(k, KeyCode::Up) || is(k, KeyCode::Down) {
            return self.log_select(is(k, KeyCode::Up));
        }
        if let Some(entry) = history_key(&mut self.histories.log, k) {
            if let Some(e) = entry {
                self.set_line(&e);
            }
            return redraw();
        }
        if self.edit(k) {
            if let Some(l) = self.log_list.as_mut() {
                l.selected = None;
            }
            redraw()
        } else {
            Vec::new()
        }
    }

    /// Enter on an entry of the L list.
    fn log_entry(&mut self, e: LogEntry) -> Vec<Effect> {
        match e.action {
            LogAction::Drive(t) => {
                if !self.tree.drives().contains(&t) {
                    return beep();
                }
                let place = self.place_on(t);
                self.enter_drive(t, place);
                redraw()
            }
            LogAction::Path(path) => {
                // A share by its address, a disk by where it is (its name
                // would be read as a directory later).
                if e.kind == LogEntryKind::Share {
                    self.histories.log.push(&e.label);
                } else {
                    self.histories.log.push(&path.display().to_string());
                }
                let real = if self.tree.mounts().is_remote(&path) {
                    path
                } else {
                    std::fs::canonicalize(&path).unwrap_or(path)
                };
                self.log_path(&real)
            }
            LogAction::Mount { id, name } => {
                self.start_mount(crate::volumes::MountRequest::Volume { id, name })
            }
            LogAction::Text(t) => self.log_text(&t),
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
        if let Some(parsed) = Address::parse(text) {
            return match parsed {
                Ok(a) => self.log_address(a),
                Err(e) => {
                    self.set_message(e);
                    beep()
                }
            };
        }
        let path = self.log_target(text);
        if self.tree.mounts().is_remote(&path) {
            // Not looked at here: a dead server would hang the window. The
            // log in the background says if it cannot be read.
            self.histories.log.push(text);
            return self.log_path(&lexical(&path));
        }
        let real = match std::fs::canonicalize(&path) {
            Ok(r) if r.is_dir() => r,
            Ok(_) => {
                let shown = crate::volumes::mask_secret(text);
                self.set_message(format!("{shown} is not a directory"));
                return beep();
            }
            Err(e) => {
                // A mistyped address may hold a password.
                let shown = crate::volumes::mask_secret(text);
                self.set_message(format!("{shown} is not a directory: {e}"));
                return beep();
            }
        };
        self.histories.log.push(text);
        self.log_path(&real)
    }

    /// L with a network address: logs it if a mounted share holds it,
    /// else asks the front end to mount it. The history gets the address
    /// without its password.
    fn log_address(&mut self, a: Address) -> Vec<Effect> {
        let shown = a.shown();
        self.histories.log.push(&shown);
        if a.password().is_none() {
            if let Some(path) = self.mounted_address(&shown) {
                return self.log_path(&path);
            }
        }
        self.start_mount(crate::volumes::MountRequest::Address(a))
    }

    /// The local directory of `address` if a mounted share holds it.
    fn mounted_address(&self, address: &str) -> Option<PathBuf> {
        let shares =
            (self.volumes.iter()).filter_map(|v| Some((v.address.clone()?, v.path.clone()?)));
        let drives = (self.tree.drives().iter()).filter_map(|&t| {
            let p = self.tree.path(t);
            Some((self.tree.mounts().address_of(&p)?, p))
        });
        shares
            .chain(drives)
            .filter_map(|(addr, path)| {
                let rest = crate::volumes::address_within(address, &addr)?;
                Some((addr.len(), path.join(rest)))
            })
            .max_by_key(|(n, _)| *n)
            .map(|(_, p)| p)
    }

    fn start_mount(&mut self, req: crate::volumes::MountRequest) -> Vec<Effect> {
        if let Some(other) = &self.pending_mount {
            self.set_message(format!(
                "Still mounting {other}; wait or press Esc to cancel it"
            ));
            return beep();
        }
        let shown = req.shown();
        self.set_message(format!("Mounting {shown} ... (Esc cancels)"));
        self.pending_mount = Some(shown);
        vec![Effect::Mount(req), Effect::Redraw]
    }

    /// What is being mounted (shown form), until the result comes.
    pub fn mount_pending(&self) -> Option<&str> {
        self.pending_mount.as_deref()
    }

    /// The result of an [`Effect::Mount`]: the local directory of what was
    /// mounted (logged as a drive and gone to, unless something else is
    /// open now) or why not.
    pub fn mount_finished(&mut self, result: Result<PathBuf, String>) -> Vec<Effect> {
        let what = self.pending_mount.take().unwrap_or_default();
        let path = match result {
            Ok(p) => p,
            Err(e) => {
                self.set_message(format!("Cannot mount {what}: {e}"));
                return beep();
            }
        };
        let elsewhere = self.is_busy()
            || self.in_archive()
            || self.pane.prompt.is_some()
            || self.browse.is_some()
            || self.statistics.is_some()
            || self.viewer.is_some();
        if elsewhere {
            self.set_message(format!("Mounted {what}: L logs it"));
            return redraw();
        }
        let fx = self.log_path(&path);
        if self.message.is_none() {
            self.set_message(format!("Mounted {what}"));
        }
        fx
    }

    /// The result of an [`Effect::Unmount`].
    pub fn unmount_finished(&mut self, name: &str, result: Result<(), UnmountError>) {
        if self.in_archive() {
            return self.with_real_tree(|app| app.unmount_finished(name, result));
        }
        match result {
            Ok(()) => {
                self.mounts_now();
                self.set_message(format!("Unmounted {name}"));
            }
            Err(UnmountError::Busy) => self.set_message(format!(
                "Cannot unmount {name}: it is busy (a file or program still uses it)"
            )),
            Err(UnmountError::Other(e)) => self.set_message(format!("Cannot unmount {name}: {e}")),
        }
    }

    /// The front end saw volumes or shares come or go: reads the mount
    /// list again (see [`App::mounts_now`]); true if an open command was
    /// cancelled.
    pub fn mounts_changed_elsewhere(&mut self) -> bool {
        self.with_real_tree(|app| app.mounts_now())
    }

    /// Directories on network drives waiting to be read one level in the
    /// background ([`App::install_level`]); the front end takes them after
    /// every key.
    pub fn take_queued_logs(&mut self) -> Vec<DirId> {
        self.with_real_tree(|app| std::mem::take(&mut app.queued_logs))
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
        if self.tree.drive_for(&lexical(real)).is_some() {
            let shown = self.shown_path(real);
            self.set_message(format!("{shown} is not a directory"));
            return beep();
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
        // No directory may ever be called `..`.
        let real = &lexical(real);
        let (top, rel) = self.tree.drive_for(real)?;
        // On a network drive the levels on the way are not read (they
        // would be in the background, too late for the way down).
        let remote = self.tree.mounts().is_remote(real);
        let mut cur = top;
        for name in rel.iter() {
            if !self.tree.is_logged(cur) && !remote {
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
                // Listed, but not as a directory (a link on a share, which
                // is taken by its name only).
                None if (self.tree.files(cur).iter()).any(|f| f.name == name) => return None,
                // Made since its parent was read.
                None if self.tree.is_logged(cur) || remote => {
                    self.tree.add_unlogged_child(cur, name)
                }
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
    /// files, and on a removable or network drive whether to unmount it
    /// too. The last drive stays.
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
        let tags = match tagged {
            0 => String::new(),
            1 => " with 1 tagged file".into(),
            n => format!(" with {n} tagged files"),
        };
        let shown = self.shown_path(&self.tree.path(top));
        let target = self.unmount_target(top);
        if let Some((point, name)) = target.filter(|(p, _)| !self.other_drive_on(top, p)) {
            let info = format!("Release {shown}{tags} - unmount {name} too? (Y/N)");
            self.release_unmount = Some((top, point, name));
            self.open_info(PromptKind::ReleaseDrive { unmount: true }, "", info);
            return redraw();
        }
        if tagged == 0 {
            return self.release_drive_now(top);
        }
        let info = format!("Release {shown}{tags}? (Y/N)");
        self.open_info(PromptKind::ReleaseDrive { unmount: false }, "", info);
        redraw()
    }

    /// The mount point of the drive of `top` and its name, if it is one
    /// the user can unmount (a removable disk or a share).
    fn unmount_target(&self, top: DirId) -> Option<(PathBuf, String)> {
        let path = self.tree.path(top);
        let listed = (self.volumes.iter())
            .filter(|v| v.can_unmount)
            .filter_map(|v| {
                let p = v.path.as_ref()?;
                path.starts_with(p).then(|| {
                    let name = v.address.clone().unwrap_or_else(|| v.name.clone());
                    (p.clone(), name)
                })
            })
            .max_by_key(|(p, _)| p.as_os_str().len());
        listed.or_else(|| {
            // A share not listed yet.
            let m = self.tree.mounts();
            let point = m.innermost(&path)?.to_owned();
            let name = m.address_of(&point)?;
            Some((point, name))
        })
    }

    /// True if a drive other than that of `top` lies on the mount at
    /// `point`.
    fn other_drive_on(&self, top: DirId, point: &Path) -> bool {
        (self.tree.drives().iter()).any(|&t| t != top && self.tree.path(t).starts_with(point))
    }

    pub(super) fn release_drive_key(&mut self, k: Key, unmount: bool) -> Vec<Effect> {
        let top = self
            .tree
            .drive_of(self.pane.dir)
            .unwrap_or(self.tree.root());
        if !unmount {
            self.close_prompt();
            if menu_char(k) != Some('y') {
                return redraw();
            }
            return self.release_drive_now(top);
        }
        let answer = if is(k, KeyCode::Esc) {
            None
        } else {
            match menu_char(k) {
                Some('y') => Some(true),
                Some('n') => Some(false),
                _ => return beep(),
            }
        };
        self.close_prompt();
        let target = self.release_unmount.take();
        let Some(also) = answer else {
            return redraw();
        };
        let Some((t, point, name)) = target.filter(|(t, ..)| *t == top) else {
            return beep();
        };
        let mut fx = self.release_drive_now(t);
        if also && !fx.contains(&Effect::Beep) {
            let msg = self.message.take().unwrap_or_default();
            self.set_message(format!("{msg}; unmounting {name} ..."));
            fx.insert(0, Effect::Unmount { path: point, name });
        }
        fx
    }

    fn release_drive_now(&mut self, top: DirId) -> Vec<Effect> {
        let path = self.tree.path(top);
        let shown = self.shown_path(&path);
        let kept = (self.unmount_target(top))
            .filter(|(p, _)| self.other_drive_on(top, p))
            .map(|(_, name)| name);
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
        self.set_message(match kept {
            Some(name) => format!("Released {shown}; {name} stays mounted: another drive is on it"),
            None => format!("Released {shown}"),
        });
        redraw()
    }
}

/// How many recent entries of the L history the L list offers.
const RECENT: usize = 8;

/// What an entry of the L list is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogEntryKind {
    /// A logged drive: Enter goes there.
    Drive,
    /// A mounted disk or stick.
    Volume,
    /// A disk or stick that is not mounted: Enter mounts and logs it.
    Mountable,
    /// A mounted network share (also one mounted by another program).
    Share,
    /// An entry of the L history.
    Recent,
}

/// One entry of the L list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub kind: LogEntryKind,
    /// What it is called (path, address or name).
    pub label: String,
    /// Where or what it is (path, "not mounted", ...).
    pub detail: String,
    action: LogAction,
}

impl LogEntry {
    /// What the input line shows while the entry is selected.
    fn line_text(&self) -> String {
        match self.kind {
            LogEntryKind::Mountable => String::new(),
            LogEntryKind::Volume => self.detail.clone(),
            _ => self.label.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LogAction {
    Drive(DirId),
    Path(PathBuf),
    Mount { id: String, name: String },
    Text(String),
}

/// The L list: drives, volumes, shares and recent entries, top to bottom,
/// and the selected one (`None`: the input line).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogList {
    pub entries: Vec<LogEntry>,
    pub selected: Option<usize>,
    /// What was typed before the selection took over the line.
    typed: String,
}

/// `path` with `.` and `..` taken out by their names, without asking the
/// disk.
fn lexical(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}
