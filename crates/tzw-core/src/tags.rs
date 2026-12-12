// SPDX-License-Identifier: GPL-3.0-or-later

//! Tagging of files (manual section 2.10) and the Tags-Only decision (1.7.1).
//!
//! Tags live in [`FileEntry::tagged`]; relogging a directory replaces its
//! file list and therefore drops its tags. Wherever a [`Filter`] is taken,
//! [`Filter::matches`] is used: the path-length specs (F/R) are not relevant
//! to tagging in v1.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};

use crate::filter::Filter;
use crate::tree::{DirId, Tree};

/// A saved set of tags, by directory and file name (so it stays meaningful
/// when file indices shift). Used for the inactive side of a Split Screen,
/// which keeps its own tags (manual 1.8).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagSet {
    /// Tagged names per directory, sorted; directories without tags are
    /// absent.
    dirs: HashMap<DirId, Vec<OsString>>,
}

impl TagSet {
    /// True if file `name` of `dir` is in the set.
    pub fn contains(&self, dir: DirId, name: &OsStr) -> bool {
        self.dirs
            .get(&dir)
            .is_some_and(|v| v.binary_search_by(|n| n.as_os_str().cmp(name)).is_ok())
    }

    /// Keeps only the directories for which `keep` returns true.
    pub fn retain_dirs(&mut self, mut keep: impl FnMut(DirId) -> bool) {
        self.dirs.retain(|d, _| keep(*d));
    }

    /// Number of tagged names in the set.
    pub fn len(&self) -> usize {
        self.dirs.values().map(Vec::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.dirs.is_empty()
    }
}

/// Outcome of Ctrl-Enter / Ctrl-F4 in a File Window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagsOnly {
    /// Enter the Tags-Only mode showing only matching tagged files.
    Enter,
    /// Already in Tags-Only mode: reduce the list to the tagged files.
    ReduceToTagged,
    /// Leave the Tags-Only mode and show all matching files.
    Exit,
    /// Do nothing.
    NoAction,
}

impl Tree {
    /// The current tags of the whole tree as a [`TagSet`].
    pub fn tag_set(&self) -> TagSet {
        let mut dirs = HashMap::new();
        for i in 0..self.dir_count() as u32 {
            let mut names: Vec<OsString> = self
                .files(DirId(i))
                .iter()
                .filter(|e| e.tagged)
                .map(|e| e.name.clone())
                .collect();
            if !names.is_empty() {
                names.sort();
                dirs.insert(DirId(i), names);
            }
        }
        TagSet { dirs }
    }

    /// Replaces all tags of the tree by `set`: a file is tagged exactly if
    /// its directory and name are in the set. Entries for unknown
    /// directories or names are ignored. A pure tag change.
    pub fn apply_tag_set(&mut self, set: &TagSet) {
        for i in 0..self.dir_count() as u32 {
            let d = DirId(i);
            let names = set.dirs.get(&d);
            if names.is_none() && !self.files(d).iter().any(|e| e.tagged) {
                continue; // nothing to change, no generation bump
            }
            for e in self.tag_files_mut(d) {
                e.tagged = names
                    .is_some_and(|v| v.binary_search_by(|n| n.as_os_str().cmp(&e.name)).is_ok());
            }
        }
    }

    /// Sets or clears the tag of file `idx` (index into `files(dir)`). An
    /// out-of-range (stale) index is ignored.
    pub fn set_tag(&mut self, dir: DirId, idx: usize, tagged: bool) {
        if let Some(e) = self.tag_files_mut(dir).get_mut(idx) {
            e.tagged = tagged;
        }
    }

    /// Tags/untags all files of `dir` matching `f`; returns how many entries
    /// changed their tag state.
    pub fn tag_matching_in_dir(&mut self, dir: DirId, f: &Filter, tagged: bool) -> usize {
        let mut n = 0;
        for e in self.tag_files_mut(dir) {
            if e.tagged != tagged && f.matches(e) {
                e.tagged = tagged;
                n += 1;
            }
        }
        n
    }

    /// Like [`Tree::tag_matching_in_dir`] over every logged directory.
    pub fn tag_matching_all(&mut self, f: &Filter, tagged: bool) -> usize {
        (0..self.dir_count() as u32)
            .map(|i| self.tag_matching_in_dir(DirId(i), f, tagged))
            .sum()
    }

    /// Alt-Tag/Untag Up/Down: sets the tag of file `idx` and everything above
    /// (`up`) or below it, in the current order of `files(dir)` (sorting is
    /// not this module's concern). An out-of-range `idx` changes nothing. Returns the number of changed entries.
    pub fn tag_above_below(&mut self, dir: DirId, idx: usize, up: bool, tagged: bool) -> usize {
        let files = self.tag_files_mut(dir);
        if idx >= files.len() {
            return 0; // stale index: nothing to do
        }
        let range = if up { 0..idx + 1 } else { idx..files.len() };
        let mut n = 0;
        for e in &mut files[range] {
            if e.tagged != tagged {
                e.tagged = tagged;
                n += 1;
            }
        }
        n
    }

    /// Inverts the tags of all files of `dir` matching `f`; returns the
    /// number of inverted entries.
    pub fn invert_tags_in_dir(&mut self, dir: DirId, f: &Filter) -> usize {
        let mut n = 0;
        for e in self.tag_files_mut(dir) {
            if f.matches(e) {
                e.tagged = !e.tagged;
                n += 1;
            }
        }
        n
    }

    /// Like [`Tree::invert_tags_in_dir`] over every logged directory.
    pub fn invert_tags_all(&mut self, f: &Filter) -> usize {
        (0..self.dir_count() as u32)
            .map(|i| self.invert_tags_in_dir(DirId(i), f))
            .sum()
    }

    /// Number and total size in bytes of tagged files matching `f`, over all
    /// logged directories.
    pub fn tagged_count(&self, f: &Filter) -> (usize, u64) {
        let mut count = 0;
        let mut bytes = 0;
        for i in 0..self.dir_count() as u32 {
            for e in self.files(DirId(i)) {
                if e.tagged && f.matches(e) {
                    count += 1;
                    bytes += e.size;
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
