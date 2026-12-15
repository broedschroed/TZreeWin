// SPDX-License-Identifier: GPL-3.0-or-later

//! Compare (C) and Alt-Compare (Alt-C) of the Directory Window (manual
//! 2.2): the files of the current directory, or the logged files of its
//! branch, that match the chosen criteria against a second directory are
//! tagged. The comparison itself is [`crate::compare`].
//!
//! Sequence (Esc cancels at every step): `Compare X with:` (a directory
//! line as for Graft and Mirror, with a history of its own) - the options
//! menu - the request. The draft is a [`super::dirops::DirDraft`], so the
//! checks that the directory is still the one asked about are those of
//! the directory commands. The second directory is read when the options
//! menu is accepted, from the disk and without logging it.

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use super::fileops::{is_lossy, plural};
use super::prompt::{is, menu_char};
use super::{beep, redraw, App, Effect, OpRequest, PromptKind};
use crate::compare::{self, BinaryRule, ComparePlan, Criteria, Identical, SizeRule, Tolerance};
use crate::keys::{Key, KeyCode};
use crate::ops::OpReport;
use crate::view::{collect_files, FileRef, Sort, SortKey, WindowKind};

const NOTHING: &str = "Nothing to compare";

/// The state line of the options menu: the chosen criteria (the case
/// option is shown by the key line below it).
pub(super) fn options_label(c: &Criteria) -> String {
    let mut parts: Vec<&str> = Vec::new();
    parts.extend(c.identical.map(|i| match i {
        Identical::Name => "Identical name",
        Identical::NameSize => "Identical name+size",
        Identical::NameDate => "Identical name+date",
        Identical::NameSizeDate => "Identical name+size+date",
    }));
    for (on, text) in [(c.unique, "Unique"), (c.newer, "Newer"), (c.older, "Older")] {
        if on {
            parts.push(text);
        }
    }
    parts.extend(c.size.map(|s| match s {
        SizeRule::Smaller => "Size smaller",
        SizeRule::Larger => "Size larger",
        SizeRule::Differ => "Size differs",
    }));
    parts.extend(c.binary.map(|b| match b {
        BinaryRule::Same => "Binary same",
        BinaryRule::Different => "Binary different",
    }));
    if parts.is_empty() {
        return format!("{NOTHING}: choose the criteria");
    }
    parts.join("  ")
}

/// The result line of a comparison of `total` files.
pub(super) fn summary(report: &OpReport, total: usize) -> String {
    if let Some((p, e)) = report.failed.first() {
        return format!("Nothing tagged - {}: {e}", p.display());
    }
    if report.done + report.skipped < total {
        return "Compare aborted: no tag changed".into();
    }
    match report.done {
        0 => "No file matches".into(),
        n => format!("{} tagged", plural(n, "file")),
    }
}

fn next_identical(i: Option<Identical>) -> Option<Identical> {
    match i {
        None => Some(Identical::Name),
        Some(Identical::Name) => Some(Identical::NameSize),
        Some(Identical::NameSize) => Some(Identical::NameDate),
        Some(Identical::NameDate) => Some(Identical::NameSizeDate),
        Some(Identical::NameSizeDate) => None,
    }
}

fn next_size(s: Option<SizeRule>) -> Option<SizeRule> {
    match s {
        None => Some(SizeRule::Smaller),
        Some(SizeRule::Smaller) => Some(SizeRule::Larger),
        Some(SizeRule::Larger) => Some(SizeRule::Differ),
        Some(SizeRule::Differ) => None,
    }
}

fn next_binary(b: Option<BinaryRule>) -> Option<BinaryRule> {
    match b {
        None => Some(BinaryRule::Same),
        Some(BinaryRule::Same) => Some(BinaryRule::Different),
        Some(BinaryRule::Different) => None,
    }
}

impl App {
    /// The time tolerance of the comparisons (the front end sets it from
    /// its configuration).
    pub fn set_compare_tolerance(&mut self, tol: Tolerance) {
        self.compare_tol = tol;
    }

    pub fn compare_tolerance(&self) -> Tolerance {
        self.compare_tol
    }

    /// C (`branch` false) / Alt-C: opens `Compare X with:`.
    pub(super) fn compare_cmd(&mut self, branch: bool) -> Vec<Effect> {
        if !self.tree.is_logged(self.pane.dir) {
            self.set_message("The directory is not logged: nothing to compare");
            return beep();
        }
        let Some(mut draft) = self.dir_draft_now() else {
            return beep();
        };
        draft.compare = Some(branch);
        let (default, tabs) = self.dest_candidates_from(&self.histories.compare, true);
        draft.tabs = tabs;
        // Without a Split Screen and an earlier destination: a blank line
        // (the directory itself is no use).
        let text = if self.split.is_none() && self.histories.compare.recent().is_none() {
            String::new()
        } else {
            default.0
        };
        self.histories.compare.end_browse();
        let name = self.tree.dir_name(draft.dir).to_string_lossy().into_owned();
        let info = if branch {
            format!("branch {name}")
        } else {
            name
        };
        self.open_dir_prompt(draft, PromptKind::CompareDest, &text, info)
    }

    /// Enter in `Compare X with:`: the directory must exist and be
    /// readable; then the options menu.
    pub(super) fn accept_compare_dest(&mut self) -> Vec<Effect> {
        let text = self.line_text();
        if text.trim().is_empty() {
            return beep();
        }
        let dest = self.dest_for_text(&text);
        self.histories.compare.push(&text);
        if is_lossy(&text, &dest) {
            self.raw_dests.insert(text, dest.clone());
        }
        let d = match self.fresh_dir() {
            Ok(d) => d,
            Err(fx) => return fx,
        };
        match fs::metadata(&dest) {
            Err(e) => return self.fail_dir(format!("{}: {e}", dest.display())),
            Ok(m) if !m.is_dir() => {
                return self.fail_dir(format!("{} is not a directory", dest.display()))
            }
            Ok(_) => {}
        }
        if let Err(e) = fs::read_dir(&dest) {
            return self.fail_dir(format!("{}: {e}", dest.display()));
        }
        let branch = d.compare == Some(true);
        if let Some(draft) = self.dir_draft.as_mut() {
            draft.dest = dest;
        }
        let criteria = self.compare_criteria[usize::from(branch)];
        self.open(PromptKind::CompareOptions { criteria }, "");
        redraw()
    }

    /// The keys of the options menu.
    pub(super) fn compare_options_key(&mut self, k: Key, c: Criteria) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            return self.cancel_dir();
        }
        if is(k, KeyCode::Enter) {
            if c.is_empty() {
                self.set_message(NOTHING);
                return beep();
            }
            return self.start_compare(c);
        }
        let mut c = c;
        if is(k, KeyCode::F(12)) {
            c = Criteria::default();
        } else {
            match menu_char(k) {
                Some('i') => c.identical = next_identical(c.identical),
                Some('u') => c.unique = !c.unique,
                Some('n') => c.newer = !c.newer,
                Some('o') => c.older = !c.older,
                Some('s') => c.size = next_size(c.size),
                Some('b') => c.binary = next_binary(c.binary),
                Some('c') => c.case_sensitive = !c.case_sensitive,
                _ => return beep(),
            }
        }
        if let Some(p) = self.pane.prompt.as_mut() {
            p.kind = PromptKind::CompareOptions { criteria: c };
        }
        redraw()
    }

    /// The files of the first side: the regular files of the directory
    /// (or of the logged branch) that the window lists, named by their
    /// path below it.
    fn compare_first(&self, dir: crate::tree::DirId, branch: bool) -> Vec<(FileRef, PathBuf)> {
        let kind = if branch {
            WindowKind::Branch
        } else {
            WindowKind::Normal
        };
        let sort = Sort {
            key: SortKey::Name,
            ascending: true,
        };
        let refs = collect_files(&self.tree, kind, dir, &self.pane.filter, false, sort);
        let base = self.tree.path(dir);
        let mut out = Vec::with_capacity(refs.len());
        for r in refs {
            let e = &self.tree.files(r.dir)[r.idx];
            if e.mode & 0o170000 != 0o100000 {
                continue;
            }
            let rel = if r.dir == dir {
                PathBuf::new()
            } else {
                let p = self.tree.path(r.dir);
                p.strip_prefix(&base).map(PathBuf::from).unwrap_or(p)
            };
            out.push((r, rel.join(&e.name)));
        }
        out
    }

    /// Enter in the options menu: reads the second directory and starts.
    fn start_compare(&mut self, criteria: Criteria) -> Vec<Effect> {
        let d = match self.fresh_dir() {
            Ok(d) => d,
            Err(fx) => return fx,
        };
        let branch = d.compare == Some(true);
        self.compare_criteria[usize::from(branch)] = criteria;
        let second = match compare::read_side(&d.dest, branch) {
            Ok(s) => s,
            Err(e) => return self.fail_dir(format!("{}: {e}", d.dest.display())),
        };
        let first = self.compare_first(d.dir, branch);
        if first.is_empty() {
            return self.fail_dir("No files to compare".into());
        }
        debug_assert!(second
            .windows(2)
            .all(|w| w[0].name.as_bytes() <= w[1].name.as_bytes()));
        self.cancel_dir();
        vec![
            Effect::StartOp(OpRequest::Compare(ComparePlan {
                first,
                second,
                criteria,
                tol: self.compare_tol,
            })),
            Effect::Redraw,
        ]
    }
}
