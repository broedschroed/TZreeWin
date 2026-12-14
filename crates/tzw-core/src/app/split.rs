// SPDX-License-Identifier: GPL-3.0-or-later

//! Split Screen (manual 1.8): two sides, each with its own [`Pane`]
//! (directory, window, filter, cursor, scroll) and its own tags, over one
//! shared tree.
//!
//! The active side is always [`App::pane`], so every command works on it
//! unchanged. The inactive side is kept in [`Split`]: its pane and the
//! inputs its file list was built from. Tags are per file entry with one
//! bit per side ([`crate::tree::FileEntry::tags`]); the tree's
//! [`Tree::tag_side`](crate::tree::Tree::tag_side) selects the active
//! side's bit, so Tab only flips that selector (O(1)) and a tag stays with
//! its entry through renames, while a deleted or moved entry takes both
//! bits with it.
//!
//! Settings common to both sides (1.8): logging (the tree), the histories,
//! and the sort order (the original's 'Same' default; the 'Diff' setting
//! is not implemented).
//!
//! The inactive side is frozen until Tab returns to it, except that a
//! structural tree change (file operation, relog) rebuilds its list at once
//! (file references are indices, a frozen list could show the wrong files),
//! and its directory falls back to the nearest existing ancestor.

use std::cell::Cell;
use std::path::PathBuf;

use super::{redraw, App, Effect, ListKey, Pane};
use crate::keys::Window;
use crate::tree::DirId;
use crate::view::{FileRef, WindowKind};

/// Which side of a Split Screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    fn other(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }
}

/// The inactive side of a Split Screen.
#[derive(Debug)]
pub(super) struct Split {
    other: Pane,
    /// Inputs `other.files` was built from (see [`App::refresh`]).
    other_list_key: Option<ListKey>,
    /// Tagged files in `other.files`, counted on first use after the list
    /// or the side changed.
    other_listed_tagged: Cell<Option<usize>>,
    /// The side holding the highlight bar.
    active: Side,
}

impl App {
    // -- getters ----------------------------------------------------------------

    /// True while the screen is split.
    pub fn is_split(&self) -> bool {
        self.split.is_some()
    }

    /// The side holding the highlight bar ([`App::pane`]); `Left` when the
    /// screen is not split.
    pub fn active_side(&self) -> Side {
        self.split.as_ref().map_or(Side::Left, |s| s.active)
    }

    /// The pane of the inactive side, if the screen is split. Its file list
    /// only holds references valid in the current tree (except while the tree
    /// is away on a job that does not show files).
    pub fn inactive_pane(&self) -> Option<&Pane> {
        self.split.as_ref().map(|s| &s.other)
    }

    /// True if `r` is tagged on the inactive side (false if the screen is
    /// not split or `r` is stale).
    pub fn inactive_tagged(&self, r: FileRef) -> bool {
        if self.split.is_none() || self.tree_is_away() || r.dir.0 as usize >= self.tree.dir_count()
        {
            return false;
        }
        let other = 1 - self.tree.tag_side();
        self.tree
            .files(r.dir)
            .get(r.idx)
            .is_some_and(|e| e.tagged_on(other))
    }

    /// Number of tagged files listed on the inactive side (0 if not split).
    /// Counted once per change of the inactive list (O(listed files)),
    /// then cached.
    pub fn inactive_listed_tagged(&self) -> usize {
        let Some(s) = self.split.as_ref() else {
            return 0;
        };
        if let Some(n) = s.other_listed_tagged.get() {
            return n;
        }
        let n = s
            .other
            .files
            .iter()
            .filter(|r| self.inactive_tagged(**r))
            .count();
        if !self.tree_is_away() {
            s.other_listed_tagged.set(Some(n));
        }
        n
    }

    // -- commands ---------------------------------------------------------------

    /// F8: splits the display (the new right side starts as a copy of the
    /// current state, tags included; the highlight stays on the left), or
    /// unsplits it, keeping the active side; the other side's tags are lost.
    pub(super) fn toggle_split(&mut self) -> Vec<Effect> {
        if self.split.take().is_some() {
            self.tree.clear_other_side_tags();
            self.refresh();
            return redraw();
        }
        let mut other = self.pane.clone();
        other.prompt = None;
        self.tree.copy_tags_to_other_side();
        self.split = Some(Box::new(Split {
            other,
            other_list_key: self.list_key.clone(),
            other_listed_tagged: Cell::new(None),
            active: Side::Left,
        }));
        redraw()
    }

    /// Tab in a Split Screen: the other side becomes active and is brought
    /// up to date.
    pub(super) fn switch_side(&mut self) -> Vec<Effect> {
        let Some(mut s) = self.split.take() else {
            return Vec::new();
        };
        self.exchange_sides(&mut s);
        s.active = s.active.other();
        self.split = Some(s);
        self.fix_pane_dir();
        self.refresh();
        redraw()
    }

    // -- helpers ----------------------------------------------------------------

    /// After a collapse: an inactive Directory Window whose directory is no
    /// longer shown moves up to the collapsed one. The next
    /// [`App::refresh`] rebuilds its list.
    pub(super) fn collapse_inactive(&mut self) {
        let Some(s) = self.split.as_mut() else {
            return;
        };
        if s.other.window != Window::Dir || s.other.dir.0 as usize >= self.tree.dir_count() {
            return;
        }
        let d = self.tree.nearest_shown(s.other.dir);
        if d != s.other.dir {
            s.other.dir = d;
            s.other.file_row = 0;
            s.other.scroll = 0;
            s.other.files.clear();
            s.other_list_key = None;
            s.other_listed_tagged.set(None);
        }
    }

    /// [`App::fit_pane`] for the inactive side.
    pub(super) fn fit_inactive(&mut self) {
        if let Some(mut s) = self.split.take() {
            if !self.is_busy() {
                self.fit_pane(&mut s.other);
            }
            self.split = Some(s);
        }
    }

    /// Directory and name of the highlighted file of the inactive side, to
    /// find it again after its directory was read anew.
    pub(super) fn inactive_current(&self) -> Option<(DirId, std::ffi::OsString)> {
        let p = &self.split.as_ref()?.other;
        if !matches!(p.window, Window::File(_)) {
            return None;
        }
        let r = p.files.get(p.file_row)?;
        if r.dir.0 as usize >= self.tree.dir_count() {
            return None;
        }
        let f = self.tree.files(r.dir).get(r.idx)?;
        Some((r.dir, f.name.clone()))
    }

    /// Highlights that file again on the inactive side, if it is listed.
    pub(super) fn restore_inactive_current(&mut self, dir: DirId, name: &std::ffi::OsStr) {
        let Some(s) = self.split.as_mut() else {
            return;
        };
        let tree = &self.tree;
        let found = s.other.files.iter().position(|r| {
            r.dir == dir && tree.files(r.dir).get(r.idx).is_some_and(|f| f.name == name)
        });
        if let Some(i) = found {
            s.other.file_row = i;
        }
    }

    /// The window and current directory of the inactive side.
    pub(super) fn inactive_scope(&self) -> Option<(Window, DirId)> {
        let p = &self.split.as_ref()?.other;
        Some((p.window, p.dir))
    }

    /// Swaps the active and the inactive pane and list key and selects the
    /// other tag bit (without changing which side is marked active). O(1).
    fn exchange_sides(&mut self, s: &mut Split) {
        let side = self.tree.tag_side();
        self.tree.set_tag_side(1 - side);
        std::mem::swap(&mut self.pane, &mut s.other);
        std::mem::swap(&mut self.list_key, &mut s.other_list_key);
        s.other_listed_tagged.set(None);
        // Each side may show another drive.
        self.sync_drive();
    }

    /// Moves the active pane's directory to the nearest existing ancestor
    /// (to the root if it is out of range, e.g. after a fresh tree).
    pub(super) fn fix_pane_dir(&mut self) {
        let root = self.tree.root();
        let mut d = self.pane.dir;
        if d.0 as usize >= self.tree.dir_count() {
            d = root;
            self.pane.files.clear();
            self.list_key = None;
        }
        d = self.tree.nearest_visible(d);
        if d != self.pane.dir {
            self.pane.dir = d;
            self.pane.file_row = 0;
            self.pane.scroll = 0;
            self.clear_list();
        }
    }

    /// Rebuilds the inactive side's list if the tree structure changed since
    /// it was built (see the module docs). Part of [`App::refresh`].
    pub(super) fn refresh_inactive_if_stale(&mut self) {
        let gen = self.tree.structure_generation();
        let stale = self.split.as_ref().is_some_and(|s| {
            s.other_list_key
                .as_ref()
                .is_none_or(|k| k.structure_generation != gen)
        });
        if !stale || self.is_busy() {
            return;
        }
        let Some(mut s) = self.split.take() else {
            return;
        };
        let tag_gen = self.tree.tag_generation();
        self.exchange_sides(&mut s);
        self.fix_pane_dir();
        self.refresh_active();
        self.exchange_sides(&mut s);
        // The two swaps are no tag change of the active side: keep its
        // Tags-Only list as it is (1.7.1).
        if let Some(k) = self.list_key.as_mut() {
            if k.tag_generation == Some(tag_gen) {
                k.tag_generation = Some(self.tree.tag_generation());
            }
        }
        self.split = Some(s);
    }

    /// `leave_empty_windows` for the inactive side; the next
    /// [`App::refresh`] rebuilds its list.
    pub(super) fn leave_empty_inactive(&mut self) {
        if self
            .split
            .as_mut()
            .is_some_and(|s| s.other.leave_if_empty())
        {
            self.invalidate_inactive();
        }
    }

    /// After a job: the inactive list must be rebuilt.
    pub(super) fn invalidate_inactive(&mut self) {
        if let Some(s) = self.split.as_mut() {
            s.other_list_key = None;
            s.other_listed_tagged.set(None);
        }
    }

    /// The opposite side's directories for a Copy/Move destination
    /// (manual 1.8, 2.1.2): `(its current directory, the directory of its
    /// current file)`. The second is the default: where that side lists
    /// files of several directories (Branch, Showall, Global), the folder
    /// of its highlighted file, otherwise its current directory. `None` if the screen is not split.
    pub(super) fn opposite_dirs(&self) -> Option<(PathBuf, PathBuf)> {
        let s = self.split.as_ref()?;
        let p = &s.other;
        let tree = &self.tree;
        let ok = |d: DirId| (d.0 as usize) < tree.dir_count() && tree.is_attached(d);
        let cur = if ok(p.dir) { p.dir } else { tree.root() };
        let containing = match p.window {
            Window::File(k) if k != WindowKind::Normal => p
                .files
                .get(p.file_row)
                .filter(|r| ok(r.dir) && r.idx < tree.files(r.dir).len())
                .map_or(cur, |r| r.dir),
            _ => cur,
        };
        Some((tree.path(cur), tree.path(containing)))
    }

    /// Sort order is common to both sides (the 'Same' setting, 1.8): the
    /// inactive side takes it over when it is next refreshed.
    pub(super) fn share_sort(&mut self) {
        let sort = self.pane.sort;
        if let Some(s) = self.split.as_mut() {
            s.other.sort = sort;
        }
    }
}
