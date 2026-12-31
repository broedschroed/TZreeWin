// SPDX-License-Identifier: GPL-3.0-or-later

//! Tagging of files (manual section 2.10) and the Tags-Only decision (1.7.1).
//!
//! Tags live in [`crate::tree::FileEntry::tags`], one bit per Split Screen side; the
//! functions here use the side in effect ([`Tree::tag_side`]). Relogging a directory replaces its
//! file list and therefore drops its tags. Wherever a [`Filter`] is taken,
//! [`Filter::matches`] is used: the path-length specs (F/R) are not relevant
//! to tagging in v1.

use crate::filter::Filter;
use crate::hidden::is_hidden_name;
use crate::tree::{side_bit, DirId, Tree};

/// Outcome of Ctrl-Enter / Ctrl-F4 in a File Window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagsOnly {
    /// Switch to Tags-Only mode: list just the tagged files that match.
    Enter,
    /// Already in Tags-Only mode: reduce the list to the tagged files.
    ReduceToTagged,
    /// Leave the Tags-Only mode and show all matching files.
    Exit,
    /// Do nothing.
    NoAction,
}

impl Tree {
    /// Split Screen (manual 1.8): sets the tag bit of the side NOT in
    /// effect to the tag in effect on every entry (when the display is
    /// split, the new side starts with the current tags). O(files), once
    /// per split; no generation change.
    pub fn copy_tags_to_other_side(&mut self) {
        let (cur, other) = (side_bit(self.tag_side()), side_bit(1 - self.tag_side()));
        for d in self.attached_dirs() {
            for e in self.other_tag_files_mut(d) {
                e.tags = if e.tags & cur != 0 {
                    e.tags | other
                } else {
                    e.tags & !other
                };
            }
        }
    }

    /// Clears the tag bit of the side NOT in effect on every entry
    /// (unsplitting loses the tags only the other side had, 1.8). O(files);
    /// no generation change.
    pub fn clear_other_side_tags(&mut self) {
        let other = side_bit(1 - self.tag_side());
        for d in self.attached_dirs() {
            for e in self.other_tag_files_mut(d) {
                e.tags &= !other;
            }
        }
    }

    /// Sets or clears the tag of file `idx` (index into `files(dir)`). An
    /// out-of-range (stale) index is ignored.
    pub fn set_tag(&mut self, dir: DirId, idx: usize, tagged: bool) {
        let side = self.tag_side();
        if let Some(e) = self.tag_files_mut(dir).get_mut(idx) {
            e.set_tagged_on(side, tagged);
        }
    }

    /// Tags/untags all files of `dir` matching `f`; returns how many entries
    /// changed their tag state.
    pub fn tag_matching_in_dir(&mut self, dir: DirId, f: &Filter, tagged: bool) -> usize {
        let side = self.tag_side();
        let all = self.show_hidden();
        let mut n = 0;
        for e in self.tag_files_mut(dir) {
            if (all || !is_hidden_name(&e.name)) && e.tagged_on(side) != tagged && f.matches(e) {
                e.set_tagged_on(side, tagged);
                n += 1;
            }
        }
        n
    }

    /// Like [`Tree::tag_matching_in_dir`] over every logged directory.
    pub fn tag_matching_all(&mut self, f: &Filter, tagged: bool) -> usize {
        self.visible_dirs()
            .into_iter()
            .map(|d| self.tag_matching_in_dir(d, f, tagged))
            .sum()
    }

    /// Alt-Tag/Untag Up/Down: sets the tag of file `idx` and everything above
    /// (`up`) or below it, in the current order of `files(dir)` (sorting is
    /// not this module's concern). An out-of-range `idx` changes nothing. Returns the number of changed entries.
    pub fn tag_above_below(&mut self, dir: DirId, idx: usize, up: bool, tagged: bool) -> usize {
        let side = self.tag_side();
        let all = self.show_hidden();
        let files = self.tag_files_mut(dir);
        if idx >= files.len() {
            return 0; // stale index: nothing to do
        }
        let range = if up { 0..idx + 1 } else { idx..files.len() };
        let mut n = 0;
        for e in &mut files[range] {
            if (all || !is_hidden_name(&e.name)) && e.tagged_on(side) != tagged {
                e.set_tagged_on(side, tagged);
                n += 1;
            }
        }
        n
    }

    /// Inverts the tags of all files of `dir` matching `f`; returns the
    /// number of inverted entries.
    pub fn invert_tags_in_dir(&mut self, dir: DirId, f: &Filter) -> usize {
        let side = self.tag_side();
        let all = self.show_hidden();
        let mut n = 0;
        for e in self.tag_files_mut(dir) {
            if (all || !is_hidden_name(&e.name)) && f.matches(e) {
                e.set_tagged_on(side, !e.tagged_on(side));
                n += 1;
            }
        }
        n
    }

    /// Like [`Tree::invert_tags_in_dir`] over every logged directory.
    pub fn invert_tags_all(&mut self, f: &Filter) -> usize {
        self.visible_dirs()
            .into_iter()
            .map(|d| self.invert_tags_in_dir(d, f))
            .sum()
    }

    /// Like [`Tree::tag_matching_in_dir`] over `dir` and everything below
    /// it (collapsed directories included).
    pub fn tag_matching_branch(&mut self, dir: DirId, f: &Filter, tagged: bool) -> usize {
        self.visible_dirs_of(dir)
            .into_iter()
            .map(|d| self.tag_matching_in_dir(d, f, tagged))
            .sum()
    }

    /// Like [`Tree::invert_tags_in_dir`] over `dir` and everything below it.
    pub fn invert_tags_branch(&mut self, dir: DirId, f: &Filter) -> usize {
        self.visible_dirs_of(dir)
            .into_iter()
            .map(|d| self.invert_tags_in_dir(d, f))
            .sum()
    }

    /// Number and total size in bytes of tagged files matching `f`, over all
    /// logged directories.
    pub fn tagged_count(&self, f: &Filter) -> (usize, u64) {
        let mut count = 0;
        let mut bytes = 0u64;
        for d in self.visible_dirs() {
            for e in self.files(d) {
                if self.shows_file(e) && self.is_tagged(e) && f.matches(e) {
                    count += 1;
                    bytes = bytes.saturating_add(e.size);
                }
            }
        }
        (count, bytes)
    }

    /// Decision for Ctrl-Enter in a File Window (manual 1.7.1). `shown` is the
    /// number of displayed (filter-matching) files, `tagged_shown` how many of
    /// them are tagged.
    ///
    /// Not in Tags-Only mode: some but not all tagged -> `Enter`, else
    /// `NoAction`. In Tags-Only mode: some but not all tagged ->
    /// `ReduceToTagged`; all or none tagged -> `Exit`. (The manual's message
    /// "No tagged files match the filter" is the caller's concern.)
    pub fn tags_only_decision(
        shown: usize,
        tagged_shown: usize,
        currently_tags_only: bool,
    ) -> TagsOnly {
        let some_not_all = tagged_shown > 0 && tagged_shown < shown;
        match (currently_tags_only, some_not_all) {
            (false, true) => TagsOnly::Enter,
            (false, false) => TagsOnly::NoAction,
            (true, true) => TagsOnly::ReduceToTagged,
            (true, false) => TagsOnly::Exit,
        }
    }
}
