// SPDX-License-Identifier: GPL-3.0-or-later

//! Split Screen (manual 1.8): two sides, each with its own [`Pane`]
//! (directory, window, filter, cursor, scroll) and its own tags, over one
//! shared tree.
//!
//! The active side is always [`App::pane`], so every command works on it
//! unchanged. The inactive side is kept in [`Split`]: its pane, the inputs
//! its file list was built from and its tags as a [`TagSet`] (by name). The
//! tree's tag flags always belong to the active side; Tab saves them and
//! installs the other side's ([`App::exchange_sides`]).
//!
//! Settings common to both sides (1.8): logging (the tree), the histories,
//! and the sort order (the original's 'Same' default; the 'Diff' setting
//! is not implemented).
//!
//! The inactive side is frozen until Tab returns to it, except that a
//! structural tree change (file operation, relog) rebuilds its list at once
//! (file references are indices, a frozen list could show the wrong files),
//! and its directory falls back to the nearest existing ancestor.

use std::path::PathBuf;

use super::{redraw, App, Effect, ListKey, Pane};
use crate::keys::Window;
use crate::tags::TagSet;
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
    /// The inactive side's tags.
    other_tags: TagSet,
    /// Tagged files in `other.files` (counted when the list is frozen).
    other_listed_tagged: usize,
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
    /// only holds references valid in the current tree (except while busy).
    pub fn inactive_pane(&self) -> Option<&Pane> {
        self.split.as_ref().map(|s| &s.other)
    }

    /// True if `r` is tagged on the inactive side (false if the screen is
    /// not split or `r` is stale).
    pub fn inactive_tagged(&self, r: FileRef) -> bool {
        let Some(s) = self.split.as_ref() else {
            return false;
        };
        if self.is_busy() || r.dir.0 as usize >= self.tree.dir_count() {
            return false;
        }
        self.tree
            .files(r.dir)
            .get(r.idx)
            .is_some_and(|e| s.other_tags.contains(r.dir, &e.name))
    }

    /// Number of tagged files listed on the inactive side (0 if not split).
    pub fn inactive_listed_tagged(&self) -> usize {
        self.split.as_ref().map_or(0, |s| s.other_listed_tagged)
    }

    // -- commands ---------------------------------------------------------------

    /// F8: splits the display (the new right side starts as a copy of the
    /// current state, tags included; the highlight stays on the left), or
    /// unsplits it, keeping the active side; the other side's tags are lost.
    pub(super) fn toggle_split(&mut self) -> Vec<Effect> {
        if self.split.take().is_some() {
            self.refresh();
            return redraw();
        }
        let mut other = self.pane.clone();
        other.prompt = None;
        self.split = Some(Box::new(Split {
            other,
            other_list_key: self.list_key.clone(),
            other_tags: self.tree.tag_set(),
            other_listed_tagged: 0,
            active: Side::Left,
        }));
        self.recount_inactive();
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
        self.recount_inactive();
        redraw()
    }

    // -- helpers ----------------------------------------------------------------

    /// Swaps the active and the inactive pane, list key and tags (without
    /// changing which side is marked active).
    fn exchange_sides(&mut self, s: &mut Split) {
        let mine = self.tree.tag_set();
        self.tree.apply_tag_set(&s.other_tags);
        s.other_tags = mine;
        std::mem::swap(&mut self.pane, &mut s.other);
        std::mem::swap(&mut self.list_key, &mut s.other_list_key);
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
        while !self.tree.is_attached(d) {
            d = self.tree.parent(d).unwrap_or(root);
        }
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
        self.recount_inactive();
    }

    /// Recounts the tagged files of the inactive list.
    fn recount_inactive(&mut self) {
        let Some(mut s) = self.split.take() else {
            return;
        };
        s.other_listed_tagged = s
            .other
            .files
            .iter()
            .filter(|r| {
                (r.dir.0 as usize) < self.tree.dir_count()
                    && self
                        .tree
                        .files(r.dir)
                        .get(r.idx)
                        .is_some_and(|e| s.other_tags.contains(r.dir, &e.name))
            })
            .count();
        self.split = Some(s);
    }

    /// After a relog of `at`: the inactive side loses its tags in that
    /// branch too (relogging replaces the file lists; manual 1.8, tags stay
    /// separate "unless you unlog a directory with tagged files in it").
    pub(super) fn prune_inactive_tags(&mut self, at: DirId) {
        let Some(s) = self.split.as_mut() else {
            return;
        };
        let tree = &self.tree;
        let n = tree.dir_count();
        s.other_tags.retain_dirs(|d| {
            if d.0 as usize >= n {
                return false;
            }
            let mut cur = Some(d);
            while let Some(c) = cur {
                if c == at {
                    return false;
                }
                cur = tree.parent(c);
            }
            true
        });
    }

    /// After a job: the inactive list must be rebuilt, and tags of
    /// directories that no longer exist are dropped.
    pub(super) fn invalidate_inactive(&mut self) {
        let n = self.tree.dir_count();
        if let Some(s) = self.split.as_mut() {
            s.other_list_key = None;
            s.other_tags.retain_dirs(|d| (d.0 as usize) < n);
        }
    }

    /// The opposite side's directories for a Copy/Move destination
    /// (manual 1.8, 2.1.2): `(its current directory, the directory of its
    /// current file)`. The second is the default: in a Branch, Showall or
    /// Global File Window the directory containing the current file, else
    /// the current directory. `None` if the screen is not split.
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
