// SPDX-License-Identifier: GPL-3.0-or-later

//! Copy, Move, Delete and Rename from the File Windows (manual 2.5 to 2.7,
//! 3.1.1 to 3.1.3, 3.3): the prompt sequences, the [`OpRequest`] they end
//! with, and the busy state while the front end runs the request on a
//! worker thread ([`App::take_tree_for_job`], [`App::finish_job`]).
//! While a command from a file window works on files, the App keeps a copy
//! of the tree so the list stays on the screen ([`App::job_shows_files`]);
//! only [`App::job_item`] changes that copy.
//!
//! Nothing here changes the disk. The prompts only read it (does the
//! destination exist, is there a file of the same name); the request is
//! executed by the caller with [`run_request`].
//!
//! Prompt sequences (Esc cancels at every step without side effects):
//! - C / M (one file): `as:` (new name) - `To:` - [Make new path?] - [File
//!   exists, replace? / Cannot copy into itself: Rename seq] - request.
//! - Ctrl-C / Ctrl-M: `as:` (mask) - `To:` - [Make new path?] - Automatically
//!   replace existing files? - request (layout [`DestLayout::Flat`]).
//! - Alt-C / Alt-M: `as:` - `To:` - [Make new path?] - [Source: Paths are
//!   full/current/relative] - Automatically replace? - request.
//! - D, Del / Ctrl-D, Ctrl-Del: confirmation Y/N - request.
//! - R / Ctrl-R: rename mask or `"old"new"O` - request.
//!
//! The plan is checked with [`ops::validate`] after the destination and
//! after the path mode; an error closes the prompt with a message and
//! keeps the tags.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::prompt::{history_key, is, menu_char, PathMode};
use super::{beep, redraw, App, Effect, Pane, PromptKind};
use crate::chmod::ChmodPlan;
use crate::compare::ComparePlan;
use crate::dirops::{DirAction, DirOp};
use crate::keys::{Key, KeyCode, OpScope, Window};
use crate::newdate::DatePlan;
use crate::ops::{self, Conflict, DestLayout, OpKind, OpPlan, OpProgress, OpReport, Phase};
use crate::refresh::RefreshPlan;
use crate::rename::{find_replace_ops, rename_numbered, try_apply_mask, valid_ops};
use crate::rename_template::{self, Ctx, Stamp};
use crate::search_tagged::SearchScope;
use crate::tree::{CancelToken, DirId, Tree};
use crate::view::{FileRef, WindowKind};
use crate::viewer::{Charset, SearchKind, SearchSpec};
use std::time::SystemTime;

/// The sizes F6 offers for the piece the search in tagged files reads.
const SEARCH_KB: [u16; 5] = [4, 8, 16, 32, 64];

/// How Rename computes the new names (manual 3.3.1, 3.3.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameSpec {
    /// A rename mask; a plain name is a mask without wildcards.
    Mask(String),
    /// `"find"replace"ops`.
    FindReplace {
        find: String,
        replace: String,
        ops: String,
    },
    /// Colon pairs or a `|` chain, as typed (see [`rename_template`]). It is
    /// turned into [`RenameSpec::Each`] before the files are renamed.
    Template(String),
    /// The new name of each item, in the order of the items.
    Each(Vec<OsString>),
}

impl RenameSpec {
    /// Parses the rename input line: `"old"new"O` (exactly three double
    /// quotes, the first one leading) is find-and-replace, anything else a
    /// rename mask. Errors are messages for the user.
    pub fn parse(text: &str) -> Result<RenameSpec, String> {
        if text.is_empty() {
            return Err("Empty name".into());
        }
        if rename_template::needed(text) {
            return match rename_template::apply(OsStr::new("x.y"), text, &Default::default()) {
                Ok(_) => Ok(RenameSpec::Template(text.into())),
                Err(_) => Err("Invalid mask".into()),
            };
        }
        if let Some(rest) = text.strip_prefix('"') {
            let parts: Vec<&str> = rest.split('"').collect();
            if parts.len() != 3 {
                return Err("Invalid find-and-replace string".into());
            }
            if !valid_ops(parts[2]) {
                return Err("Invalid find-and-replace operation codes".into());
            }
            return Ok(RenameSpec::FindReplace {
                find: parts[0].into(),
                replace: parts[1].into(),
                ops: parts[2].into(),
            });
        }
        match try_apply_mask(OsStr::new("x.y"), text) {
            Ok(_) => Ok(RenameSpec::Mask(text.into())),
            Err(_) => Err("Invalid mask".into()),
        }
    }

    /// The new name of the `i`th item, called `name`.
    fn name_of(&self, i: usize, name: &OsStr) -> OsString {
        match self {
            RenameSpec::Each(names) => names.get(i).cloned().unwrap_or_else(|| name.to_owned()),
            _ => self.apply(name),
        }
    }

    /// The new name for `name`.
    pub fn apply(&self, name: &OsStr) -> OsString {
        match self {
            RenameSpec::Mask(m) => try_apply_mask(name, m).unwrap_or_else(|_| name.to_owned()),
            RenameSpec::FindReplace { find, replace, ops } => {
                find_replace_ops(name, find, replace, ops)
            }
            // Both need the whole set of files (see `App::each_name`).
            RenameSpec::Template(_) | RenameSpec::Each(_) => name.to_owned(),
        }
    }
}

/// A file operation for the front end to run (see [`run_request`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpRequest {
    /// Copy, Move or Delete; validated against the tree it was made from.
    Files(OpPlan),
    /// Rename `items` in their directories.
    Rename {
        items: Vec<FileRef>,
        spec: RenameSpec,
    },
    /// Create the archive `out` from `sources` (`(file, name in the
    /// archive)`); `items` are the files' entries (untagged when done).
    Pack {
        items: Vec<FileRef>,
        sources: Vec<(PathBuf, PathBuf)>,
        out: PathBuf,
        format: tzw_archive::Format,
        overwrite: bool,
    },
    /// Make, rename or delete a directory (see [`crate::dirops`]).
    Dir(DirOp),
    /// Read directories again (F3, see [`crate::refresh`]).
    Refresh(RefreshPlan),
    /// Change permissions (see [`crate::chmod`]).
    Chmod(ChmodPlan),
    /// Set file and directory times (see [`crate::newdate`]).
    Date(DatePlan),
    /// Untag the files of `items` without the string (see
    /// [`crate::search_tagged`]).
    Search {
        items: Vec<FileRef>,
        spec: SearchSpec,
        scope: SearchScope,
    },
    /// Tag the files that match a second directory (see
    /// [`crate::compare::run`]).
    Compare(ComparePlan),
    /// The Content choice of the Compare filter: which files have an
    /// equal (see [`super::run_content`]); changes nothing.
    CompareFilter(super::ContentPlan),
    /// Extract members of the open archive (see `extract`); runs on the
    /// real tree.
    Extract(super::ExtractPlan),
}

impl OpRequest {
    /// Past tense for the result message ("copied").
    pub fn verb(&self) -> &'static str {
        match self {
            OpRequest::Files(p) => match p.kind {
                OpKind::Copy => "copied",
                OpKind::Move => "moved",
                OpKind::Delete => "deleted",
            },
            OpRequest::Rename { .. } => "renamed",
            OpRequest::Pack { .. } => "archived",
            OpRequest::Extract(_) => "extracted",
            OpRequest::Refresh(_) => "refreshed",
            OpRequest::Chmod(_) => "changed",
            OpRequest::Date(_) => "dated",
            OpRequest::Search { .. } => "searched",
            OpRequest::Compare(_) => "compared",
            OpRequest::CompareFilter(_) => "filtered",
            OpRequest::Dir(op) => match op.action {
                DirAction::Make(_) => "created",
                DirAction::Rename(_) => "renamed",
                DirAction::Delete | DirAction::Prune { .. } => "deleted",
                DirAction::Graft { .. } => "moved",
                DirAction::Mirror { .. } => "copied",
            },
        }
    }

    /// Present participle for the progress message ("Copying").
    pub fn activity(&self) -> &'static str {
        match self {
            OpRequest::Files(p) => match p.kind {
                OpKind::Copy => "Copying",
                OpKind::Move => "Moving",
                OpKind::Delete => "Deleting",
            },
            OpRequest::Rename { .. } => "Renaming",
            OpRequest::Pack { .. } => "Archiving",
            OpRequest::Extract(_) => "Extracting",
            OpRequest::Refresh(_) => "Refreshing",
            OpRequest::Chmod(_) => "Changing",
            OpRequest::Date(_) => "Setting dates",
            OpRequest::Search { .. } => "Searching",
            OpRequest::Compare(_) | OpRequest::CompareFilter(_) => "Comparing",
            OpRequest::Dir(op) => match op.action {
                DirAction::Make(_) => "Creating",
                DirAction::Rename(_) => "Renaming",
                DirAction::Delete => "Deleting",
                DirAction::Prune { .. } => "Pruning",
                DirAction::Graft { .. } => "Grafting",
                DirAction::Mirror { .. } => "Mirroring",
            },
        }
    }

    /// False for the commands that only read (Refresh, Compare, Search) and
    /// for the private copy of an archive member for V and O (into
    /// TZreeWin's own directory, nothing of the user's is written): every
    /// other one is refused while the mount list cannot be read.
    pub fn writes(&self) -> bool {
        match self {
            OpRequest::Refresh(_)
            | OpRequest::Compare(_)
            | OpRequest::CompareFilter(_)
            | OpRequest::Search { .. } => false,
            OpRequest::Extract(p) => p.purpose == super::ExtractPurpose::Copy,
            _ => true,
        }
    }

    /// The paths the request reads or writes: the directories of its files
    /// and its destination.
    pub fn paths(&self, tree: &Tree) -> Vec<PathBuf> {
        let dir_of =
            |r: &FileRef| ((r.dir.0 as usize) < tree.dir_count()).then(|| tree.path(r.dir));
        let mut out: Vec<PathBuf> = Vec::new();
        match self {
            OpRequest::Files(p) => {
                out.extend(p.items.iter().filter_map(dir_of));
                if p.kind != OpKind::Delete {
                    out.push(p.dest.clone());
                }
            }
            OpRequest::Rename { items, .. } | OpRequest::Search { items, .. } => {
                out.extend(items.iter().filter_map(dir_of))
            }
            OpRequest::Pack {
                items,
                sources,
                out: archive,
                ..
            } => {
                out.extend(items.iter().filter_map(dir_of));
                out.extend(sources.iter().map(|(f, _)| f.clone()));
                out.push(archive.clone());
            }
            OpRequest::Dir(op) => {
                if (op.dir.0 as usize) < tree.dir_count() {
                    out.push(tree.path(op.dir));
                }
                if let DirAction::Graft { dest, .. } | DirAction::Mirror { dest, .. } = &op.action {
                    out.push(dest.clone());
                }
            }
            OpRequest::Refresh(_) => {}
            OpRequest::Extract(plan) => {
                out.push(plan.archive.clone());
                out.push(plan.dest.clone());
            }
            OpRequest::CompareFilter(plan) => {
                out.extend(plan.files.iter().map(|(r, _, _)| r).filter_map(dir_of))
            }
            OpRequest::Compare(plan) => {
                out.extend(plan.first.iter().map(|(r, _)| r).filter_map(dir_of));
                out.push(plan.second_dir.clone());
            }
            OpRequest::Chmod(ChmodPlan { targets, .. })
            | OpRequest::Date(DatePlan { targets, .. }) => out.extend(
                targets
                    .iter()
                    .filter(|t| (t.dir.0 as usize) < tree.dir_count())
                    .map(|t| tree.path(t.dir)),
            ),
        }
        out.sort();
        out.dedup();
        out
    }

    /// Number of files in the request (1 for a directory operation, whose
    /// files are not counted in advance).
    pub fn len(&self) -> usize {
        match self {
            OpRequest::Files(p) => p.items.len(),
            OpRequest::Rename { items, .. } | OpRequest::Search { items, .. } => items.len(),
            OpRequest::Pack { items, .. } => items.len(),
            OpRequest::Dir(_) | OpRequest::Refresh(_) => 1,
            OpRequest::Chmod(plan) => plan.targets.len(),
            OpRequest::Date(plan) => plan.targets.len(),
            OpRequest::Compare(plan) => plan.first.len(),
            OpRequest::CompareFilter(plan) => plan.files.len(),
            OpRequest::Extract(plan) => plan.files.unwrap_or(1),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Number of files to be handled; `None` if it is not known in advance
    /// (directory operations, refresh).
    pub fn total(&self) -> Option<usize> {
        match self {
            OpRequest::Dir(_) | OpRequest::Refresh(_) => None,
            OpRequest::Extract(plan) => plan.files,
            _ => Some(self.len()),
        }
    }
}

/// Executes a request on `tree` (with [`ops::run`] or [`rename_numbered`]).
/// `progress` is called before and after each file
/// ([`Phase`](crate::ops::Phase)); directory operations and Refresh report
/// each entry handled.
pub fn run_request(
    tree: &mut Tree,
    req: &OpRequest,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    // Mounts may have come, gone or been swapped since the command was
    // given: nothing is written where what was read may be another
    // filesystem now.
    if !matches!(req, OpRequest::Refresh(_)) {
        let paths = req.paths(tree);
        let refusal = if req.writes() {
            tree.reload_mounts_for(&paths)
        } else {
            tree.reload_mounts_for_reading(&paths)
        };
        if let Some(why) = refusal {
            let mut report = OpReport {
                refused: true,
                ..OpReport::default()
            };
            let first = paths.into_iter().next().unwrap_or_default();
            report.failed.push((first, std::io::Error::other(why)));
            return report;
        }
    }
    match req {
        OpRequest::Files(plan) => ops::run(tree, plan, cancel, progress),
        OpRequest::Rename { items, spec } => {
            let env = ops::OpEnv::default();
            let name = |i, n: &OsStr| spec.name_of(i, n);
            rename_numbered(tree, items, name, cancel, &env, progress)
        }
        OpRequest::Pack { .. } => super::archive::run_archive(tree, req, cancel, progress),
        OpRequest::Dir(op) => crate::dirops::run(tree, op, cancel, progress),
        OpRequest::Refresh(plan) => crate::refresh::run(tree, plan, cancel, progress),
        OpRequest::Chmod(plan) => crate::chmod::run(tree, plan, cancel, progress),
        OpRequest::Date(plan) => crate::newdate::run(tree, plan, cancel, progress),
        OpRequest::Compare(plan) => crate::compare::run(tree, plan, cancel, progress),
        OpRequest::CompareFilter(plan) => super::run_content(plan, cancel, progress),
        OpRequest::Extract(plan) => super::extract::run_extract(tree, plan, cancel, progress),
        OpRequest::Search { items, spec, scope } => {
            crate::search_tagged::run(tree, items, spec, *scope, cancel, progress)
        }
    }
}

/// The result line: `3 copied, 1 skipped, 2 failed, 1 conflict`, prefixed
/// with `Aborted: ` and with `, N not done` (files of `total` not reached)
/// if cancelled, followed by the first error (or the first
/// existing target if there was no error).
pub fn op_summary(verb: &str, report: &OpReport, total: Option<usize>, cancelled: bool) -> String {
    let mut s = String::new();
    if cancelled {
        s.push_str("Aborted: ");
    }
    s.push_str(&format!("{} {verb}", report.done));
    if report.skipped > 0 {
        s.push_str(&format!(", {} skipped", report.skipped));
        if !report.skip_reasons.is_empty() {
            let why: Vec<String> = report
                .skip_reasons
                .iter()
                .map(|(r, n)| format!("{n} {r}"))
                .collect();
            s.push_str(&format!(" ({})", why.join(", ")));
        }
    }
    if !report.failed.is_empty() {
        s.push_str(&format!(", {} failed", report.failed.len()));
    }
    let c = report.conflicts.len();
    if c > 0 {
        s.push_str(&format!(", {c} conflict{}", if c == 1 { "" } else { "s" }));
    }
    if let Some(total) = total.filter(|_| cancelled) {
        let handled = report.done + report.skipped + report.failed.len() + c;
        let left = total.saturating_sub(handled);
        if left > 0 {
            s.push_str(&format!(", {left} not done"));
        }
    }
    if let Some((p, e)) = report.failed.first() {
        s.push_str(&format!(" - {}: {e}", p.display()));
    } else if let Some((_, dest)) = report.conflicts.first() {
        s.push_str(&format!(" - exists: {}", dest.display()));
    }
    s
}

/// A Copy/Move/Delete/Rename command between its first key and the
/// request.
#[derive(Debug, Clone)]
pub(super) struct OpDraft {
    pub(super) kind: Option<OpKind>,
    pub(super) scope: OpScope,
    pub(super) items: Vec<FileRef>,
    pub(super) dest: PathBuf,
    pub(super) layout: DestLayout,
    /// Destination prompt: Tab candidates (displayed text, raw path) and
    /// the current position.
    pub(super) tabs: Vec<(String, PathBuf)>,
    pub(super) tab: Option<usize>,
    /// Label of the prompt (Rename shows errors in front of it).
    pub(super) label: String,
    /// Copy/Move "as:": the name each item gets in the destination (see
    /// [`OpPlan::target_names`]); empty: names unchanged.
    pub(super) target_names: Vec<OsString>,
    /// [`Tree::structure_generation`] when the items were taken: any
    /// structural change (a relog) makes the file references stale.
    pub(super) generation: u64,
    /// `(dir, name)` of every item when it was taken, checked again before
    /// the request (belt and braces with `generation`).
    pub(super) names: Vec<(DirId, OsString)>,
    /// Set for the archive commands (F5 / Alt-F5 family).
    pub(super) archive: Option<super::archive::ArchiveDraft>,
}

/// What the per-file questions are for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskThen {
    Delete,
    Rename(RenameSpec),
}

/// The open per-file questions: `texts[i]` asks about `items[i]`.
#[derive(Debug, Clone)]
pub(super) struct AskEach {
    pub(super) items: Vec<FileRef>,
    pub(super) texts: Vec<String>,
    /// The question that is open.
    pub(super) at: usize,
    /// Indices into `items` that were answered with yes.
    pub(super) approved: Vec<usize>,
    /// Approved or not, files whose list entry changed meanwhile.
    pub(super) skipped: usize,
    pub(super) then: AskThen,
    /// Highlighted row and scroll position before the questions: the
    /// highlight follows the question and goes back at the end.
    pub(super) view: (usize, usize),
    /// Where each file stands in `items`.
    pub(super) index: HashMap<FileRef, usize>,
}

/// What an answered question made of a file (see [`App::ask_mark`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskMark {
    /// Answered yes: the command will act on it.
    Approved,
    /// Answered no (or skipped): it stays as it is.
    Declined,
}

/// Start of the F4 state in the tagged-delete prompt.
pub const ASK_EACH_LABEL: &str = "  F4 ask each: ";

/// State of the App while a request runs on a worker.
#[derive(Debug)]
pub(super) struct JobState {
    /// Files the questions skipped because their entry changed.
    skipped: usize,
    verb: &'static str,
    /// The string of a search in tagged files, for its result line.
    searched: Option<String>,
    /// See [`App::job_shows_files`].
    shows_files: bool,
    /// The files [`App::job_item`] can find, with their rows (empty unless
    /// `shows_files`).
    items: HashMap<PathBuf, (FileRef, usize)>,
    /// The sides that may be closed if the job empties their lists: file
    /// windows with files when a job on files started.
    had_files: bool,
    other_had_files: bool,
    /// The scroll position when the job started.
    scroll: usize,
    /// [`Tree::tag_side`] when the job started (restored on a fresh tree).
    tag_side: usize,
    /// Restored on a fresh tree like `tag_side`.
    show_hidden: bool,
    /// Names the highlighted file may have afterwards, in order.
    highlight: Vec<(DirId, OsString)>,
    row: usize,
    /// Directory operations: where the highlight goes, first that is
    /// still in the tree (the directory, its next and previous sibling,
    /// its parent).
    dirs: Vec<DirId>,
    status: String,
    /// The highlighted file of the inactive side of a Split Screen.
    other: Option<(DirId, OsString)>,
    /// [`OpRequest::total`] (for "N not done" after an abort).
    total: Option<usize>,
    /// The Content job of the Compare filter: the stamp of the tree its
    /// plan was made from.
    filter: Option<super::comparefilter::TreeStamp>,
    /// A Delete from a list reduced by the Compare filter: the filter and
    /// the listed files, which stay listed while they exist.
    kept_filter: Option<(super::CompareFilterState, Vec<(DirId, OsString)>)>,
    /// A job started inside an archive: it got the real tree (parked),
    /// the archive's tree stays on the screen.
    archive: Option<ArchiveJob>,
}

/// What a job started inside an archive keeps for its end.
#[derive(Debug)]
struct ArchiveJob {
    purpose: super::ExtractPurpose,
    /// The private copy V or O extract into.
    copy: Option<super::extract::MemberCopy>,
}

/// Events the front end may want to report besides the message line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// [`App::install_log`] cancelled an open Copy/Move/Delete/Rename
    /// prompt (its file references could be stale).
    OpCancelledByRelog,
}

/// True if `text` is exactly the (lossy) display form of the absolute
/// path `raw` and does not parse back to `raw` (a non-UTF-8 path): the
/// only case where the raw path is remembered for the text. Relative texts
/// and texts that round-trip are never lossy.
pub(super) fn is_lossy(text: &str, raw: &std::path::Path) -> bool {
    raw.is_absolute() && raw.display().to_string() == text && std::path::Path::new(text) != raw
}

pub const STALE_MSG: &str = "Directory list changed - operation cancelled";

pub(super) fn is_char(k: Key, c: char) -> bool {
    menu_char(k) == Some(c)
}

impl App {
    // -- busy state -----------------------------------------------------------

    /// True while the tree is out on a job ([`App::take_tree_for_job`]).
    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    /// Progress text of the running job, if any.
    pub fn busy_status(&self) -> Option<&str> {
        self.job.as_ref().map(|j| j.status.as_str())
    }

    /// Sets the progress text of the running job.
    pub fn set_busy_status(&mut self, status: impl Into<String>) {
        if let Some(j) = self.job.as_mut() {
            j.status = status.into();
        }
    }

    /// True while a job runs that was started in a file window and works on
    /// files (not a directory command or a Refresh): the App then holds a
    /// copy of the tree and the windows are drawn as usual.
    pub fn job_shows_files(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.shows_files)
    }

    /// True while the App's tree is the empty placeholder of a job.
    pub(super) fn tree_is_away(&self) -> bool {
        self.is_busy() && !self.job_shows_files()
    }

    /// The running job is about to handle the file at `path`, or has: the
    /// highlight goes to it, then loses its tag (on the current side) if the
    /// operation took it. Only the copy of the tree changes; paths not in
    /// the list are ignored.
    pub fn job_item(&mut self, path: &Path, phase: Phase) {
        let Some(job) = self.job.as_ref().filter(|j| j.shows_files) else {
            return;
        };
        let Some(&(r, row)) = job.items.get(path) else {
            return;
        };
        match phase {
            Phase::Start => {
                self.pane.file_row = row;
                self.ensure_visible();
            }
            Phase::End { untag: true } => {
                let side = self.tree.tag_side();
                let file = self.tree.files(r.dir).get(r.idx);
                if file.is_some_and(|f| f.tagged_on(side)) {
                    self.tree.tag_files_mut(r.dir)[r.idx].set_tagged_on(side, false);
                }
            }
            Phase::End { untag: false } | Phase::Flushing => {}
        }
    }

    /// The files of the list by path, with their rows.
    fn listed_paths(&self) -> HashMap<PathBuf, (FileRef, usize)> {
        let mut dirs: HashMap<DirId, PathBuf> = HashMap::new();
        let mut out = HashMap::with_capacity(self.pane.files.len());
        for (row, &r) in self.pane.files.iter().enumerate() {
            let Some(f) = self.tree.files(r.dir).get(r.idx) else {
                continue;
            };
            let dir = dirs.entry(r.dir).or_insert_with(|| self.tree.path(r.dir));
            out.insert(dir.join(&f.name), (r, row));
        }
        out
    }

    /// Moves the tree out of the App for a worker running `req`. The App is
    /// busy until [`App::finish_job`]: keys other than Quit are refused,
    /// lists are not refreshed and nothing but [`App::job_item`] changes the
    /// tree it keeps. That is a copy of the tree if
    /// [`App::job_shows_files`], else an empty placeholder with the same
    /// root, which renderers must not read (they draw a busy screen) and
    /// whose statistics are empty.
    pub fn take_tree_for_job(&mut self, req: &OpRequest) -> Tree {
        self.close_browse();
        let mut highlight = Vec::new();
        if let Some(r) = self.current_file() {
            let name = self.tree.files(r.dir)[r.idx].name.clone();
            if let OpRequest::Rename { items, spec } = req {
                if let Some(i) = items.iter().position(|x| *x == r) {
                    highlight.push((r.dir, spec.name_of(i, &name)));
                }
            }
            highlight.push((r.dir, name));
        }
        let dirs = match req {
            OpRequest::Dir(op) => [
                Some(op.dir),
                self.sibling_of(op.dir, true),
                self.sibling_of(op.dir, false),
                self.tree.parent(op.dir),
            ]
            .into_iter()
            .flatten()
            .collect(),
            _ => Vec::new(),
        };
        let status = match req {
            OpRequest::Dir(op) => format!(
                "{} {} ... (Esc aborts)",
                req.activity(),
                op.name.to_string_lossy()
            ),
            OpRequest::Refresh(_) => "Refreshing ... (Esc aborts)".into(),
            OpRequest::Extract(plan) => match plan.files {
                Some(n) => format!("Extracting {} ... (Esc aborts)", plural(n, "file")),
                None => "Extracting ... (Esc aborts)".into(),
            },
            _ => format!("{} {} files ... (Esc aborts)", req.activity(), req.len()),
        };
        self.pane.prompt = None;
        self.op_draft = None;
        self.ask = None;
        self.dir_draft = None;
        self.attr_draft = None;
        self.date_draft = None;
        let file_action = !matches!(req, OpRequest::Dir(_) | OpRequest::Refresh(_));
        let in_files = |p: &Pane| matches!(p.window, Window::File(_));
        let shows_files = file_action && in_files(&self.pane);
        let filter = match req {
            OpRequest::CompareFilter(_) => Some(self.tree_stamp()),
            _ => None,
        };
        // The Compare filter survives a Delete (only that).
        let kept_filter = match (req, self.pane.compare_filter) {
            (OpRequest::Files(p), Some(st)) if p.kind == OpKind::Delete => {
                let names = (self.pane.files.iter())
                    .filter_map(|r| {
                        let f = self.tree.files(r.dir).get(r.idx)?;
                        Some((r.dir, f.name.clone()))
                    })
                    .collect();
                Some((st, names))
            }
            _ => None,
        };
        // The filter's job leaves the lists as they are.
        let had_files =
            |p: &Pane| file_action && filter.is_none() && in_files(p) && !p.files.is_empty();
        // Inside an archive the job gets the real tree; the archive's tree
        // stays (only `job_item` changes it).
        let in_archive = self.in_archive();
        let real = if in_archive {
            self.take_real_tree()
        } else {
            None
        };
        let (tag_side, show_hidden) = match real.as_ref() {
            Some(t) => (t.tag_side(), t.show_hidden()),
            None => (self.tree.tag_side(), self.tree.show_hidden()),
        };
        let archive = in_archive.then(|| ArchiveJob {
            purpose: match req {
                OpRequest::Extract(plan) => plan.purpose,
                _ => super::ExtractPurpose::Copy,
            },
            copy: self.take_pending_copy(),
        });
        if shows_files {
            self.message = None;
        }
        let kept = if in_archive {
            None
        } else if shows_files {
            Some(self.tree.clone())
        } else {
            Some(Tree::new(self.tree.path(self.tree.root())))
        };
        self.job = Some(JobState {
            skipped: std::mem::take(&mut self.ask_skipped),
            shows_files,
            items: if shows_files {
                self.listed_paths()
            } else {
                HashMap::new()
            },
            had_files: had_files(&self.pane),
            other_had_files: self.inactive_pane().is_some_and(had_files),
            scroll: self.pane.scroll,
            dirs,
            verb: req.verb(),
            searched: match req {
                OpRequest::Search { spec, .. } => Some(spec.text.clone()),
                _ => None,
            },
            tag_side,
            show_hidden,
            highlight,
            row: self.pane.file_row,
            total: req.total(),
            filter,
            kept_filter,
            status,
            other: self.inactive_current(),
            archive,
        });
        match (kept, real) {
            (Some(kept), _) => std::mem::replace(&mut self.tree, kept),
            (None, Some(real)) => real,
            // An archive without its parked tree cannot be: an empty one.
            (None, None) => Tree::new(self.tree.path(self.tree.root())),
        }
    }

    /// Puts the tree back after a job, refreshes the lists and shows the
    /// result ([`op_summary`]). The highlight stays on the file it was on
    /// before the job (its new name after a Rename) or, if that is gone, on
    /// the same row. Tags are as the operation left them: failed, skipped,
    /// conflicting and unprocessed files stay tagged. A file window whose
    /// list the job (not a directory command or Refresh) left empty closes.
    pub fn finish_job(&mut self, tree: Tree, report: &OpReport, cancelled: bool) {
        if self.job.as_ref().is_some_and(|j| j.archive.is_some()) {
            return self.finish_archive_job(tree, report, cancelled);
        }
        let job = self.job.take();
        self.tree = tree;
        if let Some(j) = job.as_ref() {
            self.tree.set_tag_side(j.tag_side);
            self.tree.set_show_hidden(j.show_hidden);
        }
        // The Content job of the Compare filter changes nothing: the lists
        // stay as they are (a rebuild would end the filter).
        // A lost tree (replaced by a fresh one) differs in its stamp or
        // leaves references out of range.
        let unchanged = job
            .as_ref()
            .and_then(|j| j.filter)
            .is_some_and(|stamp| stamp == self.tree_stamp() && self.refs_valid(&self.pane.files));
        if !unchanged {
            self.list_key = None;
            self.invalidate_inactive();
        }
        *self.stats_cache.borrow_mut() = None;
        let mut d = self.pane.dir;
        // After a directory operation the highlight stays on the directory
        // while it exists (Make leaves it where it was).
        if let Some(c) = job.as_ref().and_then(|j| {
            j.dirs
                .iter()
                .copied()
                .find(|c| (c.0 as usize) < self.tree.dir_count() && self.tree.is_attached(*c))
        }) {
            d = c;
        }
        if d.0 as usize >= self.tree.dir_count() {
            // A fresh tree (the job's tree was lost): only the root exists.
            d = self.tree.root();
            self.pane.files.clear();
            self.pane.file_row = 0;
            self.pane.scroll = 0;
        }
        let shown = self.tree.nearest_visible(d);
        if shown != d && self.pane.window != Window::Dir {
            // The directory of the file window is hidden now.
            self.pane.window = Window::Dir;
            self.pane.tags_only = false;
            self.pane.file_row = 0;
            self.pane.scroll = 0;
        }
        self.pane.dir = shown;
        self.refresh();
        let Some(job) = job else {
            return;
        };
        if let Some((dir, name)) = &job.other {
            self.restore_inactive_current(*dir, name);
        }
        if let Some((st, names)) = &job.kept_filter {
            self.restore_compare_filter(*st, names);
        }
        let found = job.highlight.iter().find_map(|(dir, name)| {
            self.pane.files.iter().position(|r| {
                r.dir == *dir
                    && self
                        .tree
                        .files(r.dir)
                        .get(r.idx)
                        .is_some_and(|f| f.name == *name)
            })
        });
        let len = self.pane.files.len();
        self.pane.file_row = found.unwrap_or_else(|| job.row.min(len.saturating_sub(1)));
        if job.shows_files && matches!(self.pane.window, Window::File(_)) {
            self.pane.scroll = job.scroll;
        }
        self.ensure_visible();
        let message = if let Some(generation) = job.filter {
            self.finish_content(report, generation)
        } else if job.verb == "refreshed" {
            crate::refresh::summary(report, cancelled)
        } else if job.verb == "compared" {
            super::compare::summary(report, job.total.unwrap_or(0))
        } else if let Some(text) = &job.searched {
            let total = job.total.unwrap_or(0);
            crate::search_tagged::summary(text, report, total, cancelled)
        } else {
            op_summary(job.verb, report, job.total, cancelled)
        };
        let message = match job.skipped {
            0 => message,
            n => format!("{message}. {} skipped: changed", plural(n, "file")),
        };
        // The job read the mounts again, and so does this, for a change
        // while it ran; what changed was dropped there.
        self.tree.reload_mounts();
        self.message = None;
        self.after_mount_change();
        match self.message.take() {
            Some(m) if !m.is_empty() => self.set_message(format!("{message}. {m}")),
            _ => self.set_message(message),
        }
        self.leave_empty_windows(job.had_files, job.other_had_files);
    }

    /// [`App::finish_job`] for a job started inside an archive: the real
    /// tree goes back to its place (mounts read again as after every
    /// job), the archive's window stays with the tags the job took, and
    /// V or O go on with their copy.
    fn finish_archive_job(&mut self, mut tree: Tree, report: &OpReport, cancelled: bool) {
        let Some(mut job) = self.job.take() else {
            return;
        };
        let Some(aj) = job.archive.take() else {
            return;
        };
        tree.set_tag_side(job.tag_side);
        tree.set_show_hidden(job.show_hidden);
        let note = self.with_real_tree(|app| {
            app.tree = tree;
            app.list_key = None;
            app.invalidate_inactive();
            if app.pane.dir.0 as usize >= app.tree.dir_count() {
                // A fresh tree (the job's tree was lost): only the root.
                app.pane.dir = app.tree.root();
                app.pane.window = Window::Dir;
                app.pane.files.clear();
                app.pane.file_row = 0;
                app.pane.scroll = 0;
            }
            app.pane.dir = app.tree.nearest_visible(app.pane.dir);
            app.refresh();
            app.tree.reload_mounts();
            app.message = None;
            app.after_mount_change();
            app.message.take()
        });
        *self.stats_cache.borrow_mut() = None;
        self.refresh();
        let found = job.highlight.iter().find_map(|(dir, name)| {
            self.pane.files.iter().position(|r| {
                r.dir == *dir
                    && (self.tree.files(r.dir).get(r.idx)).is_some_and(|f| f.name == *name)
            })
        });
        let len = self.pane.files.len();
        self.pane.file_row = found.unwrap_or_else(|| job.row.min(len.saturating_sub(1)));
        if job.shows_files && matches!(self.pane.window, Window::File(_)) {
            self.pane.scroll = job.scroll;
        }
        self.ensure_visible();
        let mut message = op_summary(job.verb, report, job.total, cancelled);
        if let Some(m) = note.filter(|m| !m.is_empty()) {
            message = format!("{message}. {m}");
        }
        self.after_extract(aj.purpose, aj.copy, report, cancelled, message);
        self.leave_empty_windows(job.had_files, false);
    }

    /// Keys while busy: Quit (with its confirmation) only.
    pub(super) fn busy_key(&mut self, k: Key) -> Vec<Effect> {
        if self.pane.prompt.is_some() {
            return self.prompt_key(k);
        }
        if self.keymap.lookup(&self.pane.window, k) == Some(crate::keys::Command::Quit) {
            return self.open_menu(PromptKind::QuitConfirm);
        }
        self.set_message("File operation in progress (Esc aborts)");
        beep()
    }

    // -- starting a command ---------------------------------------------------

    /// The files of a command: the highlighted file, or the tagged files
    /// listed in the window (i.e. matching the filter). `None` (with a
    /// message for the tagged case) if there are none.
    pub(super) fn op_items(&mut self, tagged: bool) -> Option<Vec<FileRef>> {
        if !tagged {
            return self.current_file().map(|r| vec![r]);
        }
        let items: Vec<FileRef> = self
            .pane
            .files
            .iter()
            .filter(|r| {
                self.tree
                    .files(r.dir)
                    .get(r.idx)
                    .is_some_and(|f| self.tree.is_tagged(f))
            })
            .copied()
            .collect();
        if items.is_empty() {
            self.set_message("No tagged files");
            return None;
        }
        Some(items)
    }

    pub(super) fn file_name(&self, r: FileRef) -> String {
        self.tree.files(r.dir)[r.idx]
            .name
            .to_string_lossy()
            .into_owned()
    }

    pub(super) fn file_path(&self, r: FileRef) -> PathBuf {
        self.tree
            .path(r.dir)
            .join(&self.tree.files(r.dir)[r.idx].name)
    }

    fn what(&self, items: &[FileRef], scope: OpScope) -> String {
        match scope {
            OpScope::One => self.file_name(items[0]),
            OpScope::Tagged => plural(items.len(), "tagged file"),
            OpScope::TaggedPaths => format!("{} with paths", plural(items.len(), "tagged file")),
        }
    }

    pub(super) fn new_draft(
        &self,
        kind: Option<OpKind>,
        scope: OpScope,
        items: Vec<FileRef>,
        label: String,
    ) -> OpDraft {
        let names = items
            .iter()
            .map(|r| (r.dir, self.tree.files(r.dir)[r.idx].name.clone()))
            .collect();
        OpDraft {
            kind,
            scope,
            items,
            dest: PathBuf::new(),
            layout: DestLayout::Flat,
            tabs: Vec::new(),
            tab: None,
            label,
            target_names: Vec::new(),
            generation: self.tree.structure_generation(),
            names,
            archive: None,
        }
    }

    pub(super) fn op_draft_generation(&self) -> Option<u64> {
        self.op_draft.as_ref().map(|d| d.generation)
    }

    /// After the Browse Window read directories: commands that were up to
    /// date before still are.
    pub(super) fn keep_drafts_fresh(&mut self, op: bool, dir: bool, generation: u64) {
        if let Some(d) = self.op_draft.as_mut().filter(|_| op) {
            d.generation = generation;
        }
        if dir {
            self.set_dir_draft_generation(generation);
        }
    }

    /// (a) The tree structure is unchanged since the draft was made.
    fn draft_generation_ok(&self, d: &OpDraft) -> bool {
        d.generation == self.tree.structure_generation()
    }

    /// (b) Every reference still names the same file.
    fn draft_names_ok(&self, d: &OpDraft) -> bool {
        d.items.len() == d.names.len()
            && d.items
                .iter()
                .zip(&d.names)
                .all(|(r, n)| self.entry_fresh(*r, n))
    }

    /// `r` still names the file `(dir, name)` it named when taken.
    fn entry_fresh(&self, r: FileRef, (dir, name): &(DirId, OsString)) -> bool {
        r.dir == *dir
            && (r.dir.0 as usize) < self.tree.dir_count()
            && self.tree.is_attached(r.dir)
            && (self.tree.files(r.dir).get(r.idx))
                .is_some_and(|f| f.name == *name && f.mode & 0o170000 != 0o040000)
    }

    /// Refuses a draft whose file references went stale (a relog finished
    /// while the prompt was open): cancels it with a message.
    pub(super) fn check_fresh(&mut self) -> Result<(), Vec<Effect>> {
        let fresh = self
            .op_draft
            .as_ref()
            .is_some_and(|d| self.draft_generation_ok(d) && self.draft_names_ok(d));
        if fresh {
            Ok(())
        } else {
            Err(self.fail_op(STALE_MSG.into()))
        }
    }

    /// Called when a relog was installed: an open file operation prompt is
    /// cancelled (its file references may be stale).
    /// The paths an open file command refers to: its files' directories
    /// and, for the archive commands, sources and archives.
    pub(super) fn op_draft_paths(&self) -> Vec<PathBuf> {
        let Some(d) = self.op_draft.as_ref() else {
            return Vec::new();
        };
        let mut out: Vec<PathBuf> = (d.items.iter())
            .filter(|r| (r.dir.0 as usize) < self.tree.dir_count())
            .map(|r| self.tree.path(r.dir))
            .collect();
        match &d.archive {
            Some(super::archive::ArchiveDraft::Pack {
                sources, raw_dir, ..
            }) => {
                out.extend(sources.iter().map(|(f, _)| f.clone()));
                out.push(raw_dir.clone());
            }
            // Members of the archive's tree, not of the disk.
            Some(super::archive::ArchiveDraft::Extract { .. }) => {}
            None => {}
        }
        out
    }

    pub(super) fn carry_op_draft(&mut self, before: u64, now: u64) {
        if let Some(d) = self.op_draft.as_mut().filter(|d| d.generation == before) {
            d.generation = now;
        }
    }

    pub(super) fn cancel_stale_draft(&mut self) {
        let drafts = [
            self.op_draft.is_some(),
            self.dir_draft.is_some(),
            self.attr_draft.is_some(),
            self.date_draft.is_some(),
        ];
        if drafts.contains(&true) {
            // The command goes, and the Browse Window opened from it.
            self.close_browse();
        }
        self.drop_ask();
        let file = self.op_draft.take().is_some();
        let attr = self.attr_draft.take().is_some();
        let date = self.date_draft.take().is_some();
        if self.dir_draft.take().is_some() || file || attr || date {
            self.close_prompt();
            self.set_message(STALE_MSG);
            self.notice = Some(Notice::OpCancelledByRelog);
        }
    }

    /// Takes the pending [`Notice`], if any (for the front end, e.g. to
    /// keep the reason visible next to a log result).
    pub fn take_notice(&mut self) -> Option<Notice> {
        self.notice.take()
    }

    /// Raw path for a destination text. Only a *lossy* text (the display
    /// form of an absolute path that does not parse back to that path,
    /// e.g. a non-UTF-8 directory) is mapped back to its raw path, from a
    /// prefill/Tab candidate or a remembered destination with exactly that
    /// text. Every other text, in particular every relative one, is
    /// resolved now, against the current directory ([`App::resolve_dest`]).
    pub(super) fn dest_for_text(&self, text: &str) -> PathBuf {
        let tabs = [
            self.op_draft.as_ref().map(|d| &d.tabs),
            self.dir_draft.as_ref().map(|d| &d.tabs),
        ];
        for tabs in tabs.into_iter().flatten() {
            if let Some((_, raw)) = tabs.iter().find(|(t, raw)| t == text && is_lossy(t, raw)) {
                return raw.clone();
            }
        }
        if let Some(raw) = self.raw_dests.get(text) {
            return raw.clone();
        }
        self.resolve_dest(text)
    }

    /// C / M and their Ctrl and Alt forms: opens the `as:` prompt (an
    /// optional new name or mask); the `To:` prompt follows.
    pub(super) fn copy_move(&mut self, kind: OpKind, scope: OpScope) -> Vec<Effect> {
        let Some(items) = self.op_items(scope != OpScope::One) else {
            return beep();
        };
        let verb = if kind == OpKind::Copy { "Copy" } else { "Move" };
        let (label, text) = if scope == OpScope::One {
            let name = self.file_name(items[0]);
            (format!("{verb} {name} as:"), name)
        } else {
            (
                format!("{verb} {} as:", self.what(&items, scope)),
                "*.*".to_owned(),
            )
        };
        // Tab changes the case of a single name only.
        let case_edit = (scope == OpScope::One).then(|| {
            let r = items[0];
            let utf8 = self.tree.files(r.dir)[r.idx].name.to_str().is_some();
            crate::casing::CaseEdit::new(&text, utf8)
        });
        self.histories.copy_as.end_browse();
        let draft = self.new_draft(Some(kind), scope, items, label.clone());
        self.op_draft = Some(draft);
        self.open_info(PromptKind::OpAs, &text, label);
        if let Some(p) = self.pane.prompt.as_mut() {
            p.selected = true;
        }
        self.case_edit = case_edit;
        redraw()
    }

    /// The `as:` prompt of Copy/Move: Enter takes the names and opens the
    /// `To:` prompt, Esc cancels the command, Tab changes the case of a
    /// single name, F3/Up/Down recall earlier entries.
    pub(super) fn opas_key(&mut self, k: Key) -> Vec<Effect> {
        if let Some(fx) = self.case_key(k) {
            return fx;
        }
        // The prefill is selected: a printable key replaces it, Backspace
        // and Delete clear it, any other editing key just ends the
        // selection. Enter, Esc, Tab and the history keys keep it.
        if self.prompt_selected() {
            let plain = !k.mods.ctrl && !k.mods.alt;
            match k.code {
                KeyCode::Char(_) if plain => {
                    self.set_line("");
                    self.set_selected(false);
                }
                KeyCode::Backspace | KeyCode::Delete if plain => {
                    self.set_line("");
                    self.set_selected(false);
                    return redraw();
                }
                KeyCode::Esc | KeyCode::Enter | KeyCode::Up | KeyCode::Down | KeyCode::F(3) => {}
                _ => self.set_selected(false),
            }
        }
        if is(k, KeyCode::Esc) {
            return self.cancel_op();
        }
        if is(k, KeyCode::Enter) {
            let text = self.line_text();
            if let Err(fx) = self.check_fresh() {
                return fx;
            }
            let Some(d) = self.op_draft.as_ref() else {
                return self.cancel_op();
            };
            let names: Vec<OsString> = d
                .items
                .iter()
                .map(|r| self.tree.files(r.dir)[r.idx].name.clone())
                .collect();
            // The prefill of a single file is the (lossy) display name:
            // confirming it as it is means "unchanged", never a mask (a
            // non-UTF-8 name would be renamed to its U+FFFD spelling).
            let unchanged = text.is_empty()
                || text == "*.*"
                || (d.scope == OpScope::One && self.file_name(d.items[0]) == text);
            // As in Rename: a single name with a colon is typed as it is
            // (not read as a mask) unless it holds mask characters.
            let colon_name = d.scope == OpScope::One
                && names[0].to_string_lossy().contains(':')
                && !text.contains(['*', '?', '/', '<', '>', '"', '|']);
            let targets: Result<Vec<OsString>, _> = if unchanged {
                Ok(names.clone())
            } else if colon_name {
                Ok(vec![OsString::from(&text)])
            } else {
                names.iter().map(|n| try_apply_mask(n, &text)).collect()
            };
            let targets = match targets {
                Ok(t) => t,
                Err(_) => {
                    let label = d.label.clone();
                    if let Some(p) = self.pane.prompt.as_mut() {
                        p.info = format!("Error: Invalid mask.  {label}");
                    }
                    return beep();
                }
            };
            self.histories.copy_as.push(&text);
            if let Some(d) = self.op_draft.as_mut() {
                d.target_names = if targets == names {
                    Vec::new()
                } else {
                    targets
                };
            }
            return self.open_op_dest_prompt();
        }
        if let Some(entry) = history_key(&mut self.histories.copy_as, k) {
            if let Some(e) = entry {
                self.set_line(&e);
                self.set_selected(true);
            }
            return redraw();
        }
        if self.edit(k) {
            redraw()
        } else {
            Vec::new()
        }
    }

    fn set_selected(&mut self, on: bool) {
        if let Some(p) = self.pane.prompt.as_mut() {
            p.selected = on;
        }
    }

    /// The `To:` prompt of Copy/Move, after the `as:` prompt.
    fn open_op_dest_prompt(&mut self) -> Vec<Effect> {
        let Some(d) = self.op_draft.as_ref() else {
            return self.cancel_op();
        };
        let verb = if d.kind == Some(OpKind::Copy) {
            "Copy"
        } else {
            "Move"
        };
        let label = format!("{verb} {} to:", self.what(&d.items, d.scope));
        let (default, tabs) = self.dest_candidates(true);
        self.histories.dest.end_browse();
        if let Some(d) = self.op_draft.as_mut() {
            d.label = label.clone();
            d.tabs = tabs;
            d.tab = None;
        }
        self.open_info(PromptKind::OpDest, &default.0, label);
        self.case_edit = None;
        redraw()
    }

    /// Default and Tab candidates `(displayed text, raw path)` of a
    /// destination directory prompt.
    pub(super) fn dest_candidates(
        &self,
        prefer_previous: bool,
    ) -> ((String, PathBuf), Vec<(String, PathBuf)>) {
        self.dest_candidates_from(&self.histories.dest, prefer_previous)
    }

    /// [`App::dest_candidates`] with the previous destination from
    /// `history`.
    pub(super) fn dest_candidates_from(
        &self,
        history: &crate::input::History,
        prefer_previous: bool,
    ) -> ((String, PathBuf), Vec<(String, PathBuf)>) {
        let raw_entry = |p: PathBuf| (p.display().to_string(), p);
        let current = raw_entry(self.tree.path(self.pane.dir));
        let previous = history
            .recent()
            .map(|t| (t.to_owned(), self.dest_for_text(t)));
        // Manual 1.8 / 2.1.2: in a Split Screen always the opposite side's
        // directory (of its current file in a Branch, Showall or Global
        // window); otherwise the previous destination, else (ruling) the
        // current directory instead of a blank line.
        let opposite = self.opposite_dirs();
        let default = match &opposite {
            Some((_, containing)) => raw_entry(containing.clone()),
            None if prefer_previous => previous.clone().unwrap_or_else(|| current.clone()),
            None => current.clone(),
        };
        // Tab cycle (2.1.2): current directory, previous target, the
        // opposite side's current directory, directory of the current file,
        // back to the default.
        let mut tabs = vec![current];
        for t in [
            previous,
            opposite.map(|(cur, _)| raw_entry(cur)),
            self.current_file()
                .map(|r| raw_entry(self.tree.path(r.dir))),
            Some(default.clone()),
        ]
        .into_iter()
        .flatten()
        {
            if !tabs.iter().any(|(text, _)| *text == t.0) {
                tabs.push(t);
            }
        }
        (default, tabs)
    }

    /// D, Del / Ctrl-D, Ctrl-Del: opens the confirmation.
    pub(super) fn delete_cmd(&mut self, tagged: bool) -> Vec<Effect> {
        let Some(items) = self.op_items(tagged) else {
            return beep();
        };
        let label = if tagged {
            let bytes: u64 = items
                .iter()
                .map(|r| self.tree.files(r.dir)[r.idx].size)
                .sum();
            format!(
                "Delete {} ({bytes} bytes)?  This cannot be undone. (Y/N){}",
                plural(items.len(), "tagged file"),
                self.ask_each_label()
            )
        } else {
            format!(
                "Delete {}?  This cannot be undone. (Y/N)",
                self.file_path(items[0]).display()
            )
        };
        let scope = if tagged {
            OpScope::Tagged
        } else {
            OpScope::One
        };
        self.op_draft = Some(self.new_draft(Some(OpKind::Delete), scope, items, label.clone()));
        self.open_info(PromptKind::DeleteConfirm, "", label);
        redraw()
    }

    /// R / Ctrl-R: opens the rename input, prefilled with the name of the
    /// file for a single Rename.
    pub(super) fn rename_cmd(&mut self, tagged: bool) -> Vec<Effect> {
        let Some(items) = self.op_items(tagged) else {
            return beep();
        };
        let (label, text) = if tagged {
            (
                format!("Rename {} as:", plural(items.len(), "tagged file")),
                String::new(),
            )
        } else {
            let name = self.file_name(items[0]);
            (format!("Rename {name} as:"), name)
        };
        self.histories.rename.end_browse();
        self.rename_preview = false;
        let scope = if tagged {
            OpScope::Tagged
        } else {
            OpScope::One
        };
        self.op_draft = Some(self.new_draft(None, scope, items, label.clone()));
        self.open_info(PromptKind::Rename, &text, label);
        // Tab changes the case of a single name only.
        self.case_edit = None;
        if !tagged {
            let utf8 = self
                .op_draft
                .as_ref()
                .and_then(|d| d.items.first())
                .is_some_and(|r| self.tree.files(r.dir)[r.idx].name.to_str().is_some());
            self.case_edit = Some(crate::casing::CaseEdit::new(&text, utf8));
        }
        redraw()
    }

    /// Ctrl-S: opens the prompt of the search in tagged files. Kind and
    /// case are those of the last search here or in the viewer.
    pub(super) fn search_tagged_cmd(&mut self) -> Vec<Effect> {
        let Some(items) = self.op_items(true) else {
            return beep();
        };
        let (kind, case_insensitive, charset) = self
            .viewer_search
            .as_ref()
            .map_or((SearchKind::Text, true, Charset::Utf8), |s| {
                (s.kind, s.case_insensitive, s.charset)
            });
        self.histories.view_search.end_browse();
        let draft = self.new_draft(None, OpScope::Tagged, items, String::new());
        self.op_draft = Some(draft);
        self.open(
            PromptKind::TaggedSearch {
                kind,
                case_insensitive,
                charset,
                scope: SearchScope::All,
                kb: SEARCH_KB[0],
            },
            "",
        );
        redraw()
    }

    pub(super) fn tagged_search_key(&mut self, k: Key) -> Vec<Effect> {
        let Some(PromptKind::TaggedSearch {
            mut charset,
            mut kind,
            mut case_insensitive,
            mut scope,
            mut kb,
        }) = self.pane.prompt.as_ref().map(|p| p.kind)
        else {
            return Vec::new();
        };
        if is(k, KeyCode::Esc) {
            return self.cancel_op();
        }
        if is(k, KeyCode::Enter) {
            let text = self.line_text();
            let spec = match SearchSpec::parse_in(&text, kind, case_insensitive, charset) {
                Ok(s) => s,
                Err(e) => {
                    if let Some(p) = self.pane.prompt.as_mut() {
                        p.info = e;
                    }
                    return beep();
                }
            };
            self.histories.view_search.push(&text);
            if let Err(fx) = self.check_fresh() {
                return fx;
            }
            let Some(d) = self.op_draft.take() else {
                return self.cancel_op();
            };
            self.close_prompt();
            self.set_viewer_search(&spec);
            return vec![Effect::StartOp(OpRequest::Search {
                items: d.items,
                spec,
                scope,
            })];
        }
        if is(k, KeyCode::F(2)) {
            case_insensitive = !case_insensitive;
        } else if is(k, KeyCode::F(4)) {
            kind = kind.next();
        } else if is(k, KeyCode::F(7)) {
            if kind != SearchKind::Text {
                return beep();
            }
            charset = charset.next();
        } else if is(k, KeyCode::F(5)) {
            scope = match scope {
                SearchScope::All => SearchScope::First(kb),
                SearchScope::First(_) => SearchScope::Last(kb),
                SearchScope::Last(_) => SearchScope::All,
            };
        } else if is(k, KeyCode::F(6)) {
            let i = SEARCH_KB.iter().position(|&s| s == kb).unwrap_or(0);
            kb = SEARCH_KB[(i + 1) % SEARCH_KB.len()];
            scope = match scope {
                SearchScope::All => return beep(),
                SearchScope::First(_) => SearchScope::First(kb),
                SearchScope::Last(_) => SearchScope::Last(kb),
            };
        } else if let Some(entry) = history_key(&mut self.histories.view_search, k) {
            if let Some(e) = entry {
                self.set_line(&e);
            }
            return redraw();
        } else if !self.edit(k) {
            return Vec::new();
        }
        if let Some(p) = self.pane.prompt.as_mut() {
            p.kind = PromptKind::TaggedSearch {
                charset,
                kind,
                case_insensitive,
                scope,
                kb,
            };
            p.info.clear();
        }
        redraw()
    }

    // -- prompt steps -----------------------------------------------------------

    pub(super) fn cancel_op(&mut self) -> Vec<Effect> {
        self.close_prompt();
        self.op_draft = None;
        self.drop_ask();
        self.ask_skipped = 0;
        redraw()
    }

    /// Ends the command with an error message; nothing was changed.
    pub(super) fn fail_op(&mut self, msg: String) -> Vec<Effect> {
        self.close_prompt();
        self.op_draft = None;
        self.drop_ask();
        self.set_message(msg);
        beep()
    }

    fn draft_plan(&self, conflict: Conflict) -> Option<OpPlan> {
        let d = self.op_draft.as_ref()?;
        Some(OpPlan {
            kind: d.kind?,
            items: d.items.clone(),
            dest: d.dest.clone(),
            layout: d.layout,
            conflict,
            target_names: d.target_names.clone(),
        })
    }

    /// Validates the draft; on error ends the command with a message.
    fn check_draft(&mut self) -> Result<(), Vec<Effect>> {
        self.check_fresh()?;
        if self.op_draft.as_ref().is_some_and(|d| d.archive.is_some()) {
            return Ok(());
        }
        let Some(plan) = self.draft_plan(Conflict::Ask) else {
            return Err(self.cancel_op());
        };
        // At `To:` of an Alt command the path mode is not chosen yet (the
        // layout is still Flat): equal names in different directories are
        // fine for Full and Relative. The check is made again with the
        // real layout.
        let layout_open = plan.layout == DestLayout::Flat
            && self
                .op_draft
                .as_ref()
                .is_some_and(|d| d.scope == OpScope::TaggedPaths)
            && self.pane.prompt.as_ref().map(|p| p.kind) == Some(PromptKind::OpDest);
        match ops::validate(&self.tree, &plan) {
            Ok(()) => Ok(()),
            Err(ops::OpError::DuplicateTarget(_)) if layout_open => Ok(()),
            Err(e) => {
                let verb = match plan.kind {
                    OpKind::Copy => "copy",
                    OpKind::Move => "move",
                    OpKind::Delete => "delete",
                };
                Err(self.fail_op(format!("Cannot {verb}: {e}")))
            }
        }
    }

    /// Final step: the request.
    fn finish_op(&mut self, conflict: Conflict) -> Vec<Effect> {
        if self.extract_draft_open() {
            return self.finish_extract(conflict);
        }
        if let Err(fx) = self.check_draft() {
            return fx;
        }
        let Some(plan) = self.draft_plan(conflict) else {
            return self.cancel_op();
        };
        self.close_prompt();
        self.op_draft = None;
        vec![Effect::StartOp(OpRequest::Files(plan))]
    }

    /// Absolute destination for the typed text: `~` is the home directory,
    /// relative paths are relative to the current directory.
    pub(super) fn resolve_dest(&self, text: &str) -> PathBuf {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let p = match (text, home) {
            ("~", Some(h)) => h,
            (t, Some(h)) if t.starts_with("~/") => h.join(&t[2..]),
            (t, _) => PathBuf::from(t),
        };
        if p.is_absolute() {
            p
        } else if self.in_archive() {
            // The archive's directory: the archive's own paths are not on
            // the disk.
            self.archive_dir().join(p)
        } else {
            self.tree.path(self.pane.dir).join(p)
        }
    }

    /// True while the prompts of an extraction from the archive are open.
    pub(super) fn extract_draft_open(&self) -> bool {
        matches!(
            self.op_draft.as_ref().and_then(|d| d.archive.as_ref()),
            Some(super::archive::ArchiveDraft::Extract { .. })
        )
    }

    pub(super) fn dest_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            return self.cancel_op();
        }
        if is(k, KeyCode::Enter) {
            // Ruling: the text is used exactly as typed (no trimming; names
            // may start or end with spaces); only an all-blank line is
            // refused.
            let text = self.line_text();
            if text.trim().is_empty() {
                return beep();
            }
            let dest = self.dest_for_text(&text);
            self.histories.dest.push(&text);
            // Only lossy texts are remembered (so the lookup in
            // `dest_for_text` never sees a relative text).
            if is_lossy(&text, &dest) {
                self.raw_dests.insert(text.clone(), dest.clone());
            }
            if let Some(d) = self.op_draft.as_mut() {
                d.dest = dest.clone();
            }
            if let Err(fx) = self.check_draft() {
                return fx;
            }
            if fs::symlink_metadata(&dest).is_err() {
                let info = dest.display().to_string();
                self.open_info(PromptKind::MakePath, "", info);
                return redraw();
            }
            return self.after_dest(true);
        }
        let tab = match k.code {
            KeyCode::Tab if !k.mods.ctrl && !k.mods.alt => Some(!k.mods.shift),
            _ => None,
        };
        if let Some(forward) = tab {
            let Some(d) = self.op_draft.as_mut() else {
                return beep();
            };
            let n = d.tabs.len();
            if n == 0 {
                return beep();
            }
            let i = match (d.tab, forward) {
                (None, true) => 0,
                (None, false) => n - 1,
                (Some(i), true) => (i + 1) % n,
                (Some(i), false) => (i + n - 1) % n,
            };
            d.tab = Some(i);
            let t = d.tabs[i].0.clone();
            self.set_line(&t);
            return redraw();
        }
        if let Some(entry) = history_key(&mut self.histories.dest, k) {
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

    /// After `To:` (and Make new path?). `existed`: the destination
    /// directory existed before.
    fn after_dest(&mut self, existed: bool) -> Vec<Effect> {
        let Some(d) = self.op_draft.as_ref() else {
            return self.cancel_op();
        };
        if matches!(
            d.archive,
            Some(super::archive::ArchiveDraft::Extract { .. })
        ) {
            return self.after_extract_dest(existed);
        }
        match d.scope {
            OpScope::One => self.single_target_check(existed),
            OpScope::Tagged => {
                self.open(PromptKind::ReplaceMenu, "");
                redraw()
            }
            OpScope::TaggedPaths => {
                // Manual 3.1.3: full paths from Showall/Global or the root.
                let full_only = matches!(
                    self.pane.window,
                    Window::File(WindowKind::Showall | WindowKind::Global)
                ) || self.tree.path(self.pane.dir).parent().is_none();
                if full_only {
                    if let Some(d) = self.op_draft.as_mut() {
                        d.layout = DestLayout::KeepFull;
                    }
                    if let Err(fx) = self.check_draft() {
                        return fx;
                    }
                    self.open(PromptKind::ReplaceMenu, "");
                } else {
                    self.open(
                        PromptKind::SourcePaths {
                            mode: PathMode::Full,
                        },
                        "",
                    );
                }
                redraw()
            }
        }
    }

    /// Single-file Copy/Move: an existing file of the same name in the
    /// destination asks to replace it (3.1.1); the file itself offers Rename
    /// Seq for Copy and is refused for Move.
    fn single_target_check(&mut self, existed: bool) -> Vec<Effect> {
        if let Err(fx) = self.check_fresh() {
            return fx;
        }
        let Some(d) = self.op_draft.as_ref() else {
            return self.cancel_op();
        };
        let (kind, r) = (d.kind, d.items[0]);
        let src = self.file_path(r);
        let target = d.dest.join(match d.target_names.first() {
            Some(n) => n,
            None => &self.tree.files(r.dir)[r.idx].name,
        });
        let target_meta = if existed {
            fs::symlink_metadata(&target).ok()
        } else {
            None
        };
        let Some(tm) = target_meta else {
            return self.finish_op(Conflict::Ask);
        };
        let same =
            fs::symlink_metadata(&src).is_ok_and(|sm| sm.dev() == tm.dev() && sm.ino() == tm.ino());
        // The name that is meant is the target's.
        let name = target_display_name(&target);
        if same {
            if kind == Some(OpKind::Copy) {
                self.open_info(PromptKind::IntoItself, "", name);
                return redraw();
            }
            return self.fail_op(format!("Cannot move {name} into itself"));
        }
        let info = target.display().to_string();
        self.open_info(PromptKind::FileExists, "", info);
        redraw()
    }

    pub(super) fn make_path_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) || is_char(k, 'n') {
            return if self.dir_draft.is_some() {
                self.cancel_dir()
            } else {
                self.cancel_op()
            };
        }
        if is_char(k, 'y') {
            return if self.dir_draft.is_some() {
                self.after_dir_dest()
            } else {
                self.after_dest(false)
            };
        }
        beep()
    }

    pub(super) fn source_paths_key(&mut self, k: Key, mode: PathMode) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            if self.dir_draft.is_some() {
                return self.cancel_dir();
            }
            return self.cancel_op();
        }
        let chosen = if is(k, KeyCode::Enter) {
            mode
        } else {
            match menu_char(k) {
                Some('p') => {
                    if let Some(p) = self.pane.prompt.as_mut() {
                        p.kind = PromptKind::SourcePaths { mode: mode.next() };
                    }
                    return redraw();
                }
                Some('f') => PathMode::Full,
                Some('c') => PathMode::Current,
                Some('r') => PathMode::Relative,
                _ => return beep(),
            }
        };
        if self.dir_draft.is_some() {
            return self.finish_mirror(chosen);
        }
        let base = self.pane.dir;
        if let Some(d) = self.op_draft.as_mut() {
            d.layout = match chosen {
                PathMode::Full => DestLayout::KeepFull,
                PathMode::Current => DestLayout::KeepCurrent(base),
                PathMode::Relative => DestLayout::KeepRelative(base),
            };
        }
        if let Err(fx) = self.check_draft() {
            return fx;
        }
        self.open(PromptKind::ReplaceMenu, "");
        redraw()
    }

    pub(super) fn replace_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            return self.cancel_op();
        }
        let conflict = if is(k, KeyCode::Enter) {
            Conflict::Ask
        } else {
            match menu_char(k) {
                Some('n') => Conflict::Ask,
                Some('y') => Conflict::Overwrite,
                Some('d') => Conflict::Diff,
                Some('o') => Conflict::Newer,
                Some('v') => Conflict::Skip,
                Some('r') => Conflict::Rename,
                _ => return beep(),
            }
        };
        self.finish_op(conflict)
    }

    pub(super) fn file_exists_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) || is_char(k, 'n') {
            return self.cancel_op();
        }
        if is_char(k, 'y') {
            return self.finish_op(Conflict::Overwrite);
        }
        beep()
    }

    pub(super) fn itself_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) || is_char(k, 'n') {
            return self.cancel_op();
        }
        if is_char(k, 'r') {
            return self.finish_op(Conflict::Rename);
        }
        beep()
    }

    pub(super) fn delete_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) || is_char(k, 'n') {
            return self.cancel_op();
        }
        let tagged = self
            .op_draft
            .as_ref()
            .is_some_and(|d| d.scope != OpScope::One);
        if tagged && is(k, KeyCode::F(4)) {
            self.ask_each = !self.ask_each;
            let suffix = self.ask_each_label();
            if let Some(p) = self.pane.prompt.as_mut() {
                let end = p.info.rfind(ASK_EACH_LABEL).unwrap_or(p.info.len());
                p.info.truncate(end);
                p.info.push_str(&suffix);
            }
            return redraw();
        }
        if is_char(k, 'y') {
            if tagged && self.ask_each {
                if let Err(fx) = self.check_fresh() {
                    return fx;
                }
                let Some(items) = self.op_draft.as_ref().map(|d| d.items.clone()) else {
                    return self.cancel_op();
                };
                let texts = (items.iter())
                    .map(|r| format!("Delete {}?", self.file_path(*r).display()))
                    .collect();
                return self.start_ask_each(items, texts, AskThen::Delete);
            }
            return self.finish_op(Conflict::Ask);
        }
        beep()
    }

    /// The end of the tagged-delete prompt: the state of F4.
    fn ask_each_label(&self) -> String {
        format!(
            "{ASK_EACH_LABEL}{}",
            if self.ask_each { "on" } else { "off" }
        )
    }

    /// Opens the first of the questions `texts` (one per item of `items`)
    /// of the open command. Nothing runs until they are answered.
    pub(super) fn start_ask_each(
        &mut self,
        items: Vec<FileRef>,
        texts: Vec<String>,
        then: AskThen,
    ) -> Vec<Effect> {
        if items.is_empty() || items.len() != texts.len() {
            return self.cancel_op();
        }
        // A note left by questions whose job never started.
        self.ask_skipped = 0;
        let first = texts[0].clone();
        let index = items.iter().enumerate().map(|(i, &r)| (r, i)).collect();
        self.ask = Some(AskEach {
            index,
            items,
            texts,
            at: 0,
            approved: Vec::new(),
            skipped: 0,
            then,
            view: (self.pane.file_row, self.pane.scroll),
        });
        self.highlight_asked(0);
        self.open_info(PromptKind::AskEach, "", first);
        redraw()
    }

    /// While questions are open: what the answers so far made of `r`;
    /// `None` for a file not yet asked about or not part of the questions.
    pub fn ask_mark(&self, r: FileRef) -> Option<AskMark> {
        let ask = self.ask.as_ref()?;
        let i = *ask.index.get(&r)?;
        if i >= ask.at {
            return None;
        }
        Some(if ask.approved.binary_search(&i).is_ok() {
            AskMark::Approved
        } else {
            AskMark::Declined
        })
    }

    /// The highlight goes to the file question `i` is about.
    fn highlight_asked(&mut self, i: usize) {
        let Some(r) = self.ask.as_ref().and_then(|a| a.items.get(i).copied()) else {
            return;
        };
        if let Some(row) = self.pane.files.iter().position(|&f| f == r) {
            self.pane.file_row = row;
            self.ensure_visible();
        }
    }

    /// Puts the highlight back where it was before the questions.
    pub(super) fn restore_asked_view(&mut self, view: (usize, usize)) {
        let last = self.pane.files.len().saturating_sub(1);
        self.pane.file_row = view.0.min(last);
        self.pane.scroll = view.1;
        self.ensure_visible();
    }

    /// The questions end without a request: the highlight goes back.
    pub(super) fn drop_ask(&mut self) {
        if let Some(ask) = self.ask.take() {
            self.restore_asked_view(ask.view);
        }
    }

    /// Y, N, A or Esc at a question.
    pub(super) fn ask_each_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            return self.cancel_op();
        }
        let Some(c) = menu_char(k).filter(|c| matches!(c, 'y' | 'n' | 'a')) else {
            return beep();
        };
        let Some(mut ask) = self.ask.take() else {
            return self.cancel_op();
        };
        // A relog made the references stale: the whole command goes.
        if !self
            .op_draft
            .as_ref()
            .is_some_and(|d| self.draft_generation_ok(d))
        {
            self.restore_asked_view(ask.view);
            return self.fail_op(STALE_MSG.into());
        }
        let fresh = |app: &App, i: usize| {
            app.op_draft.as_ref().is_some_and(|d| {
                debug_assert_eq!(d.items[i], ask.items[i]);
                app.entry_fresh(d.items[i], &d.names[i])
            })
        };
        let last = if c == 'a' {
            ask.items.len() - 1
        } else {
            ask.at
        };
        for i in ask.at..=last {
            if c == 'n' {
                break;
            }
            if fresh(self, i) {
                ask.approved.push(i);
            } else {
                ask.skipped += 1;
            }
        }
        ask.at = last + 1;
        if ask.at < ask.items.len() {
            let text = ask.texts[ask.at].clone();
            if let Some(p) = self.pane.prompt.as_mut() {
                p.info = text;
            }
            let at = ask.at;
            self.ask = Some(ask);
            self.highlight_asked(at);
            return redraw();
        }
        self.restore_asked_view(ask.view);
        self.finish_ask_each(ask)
    }

    /// The last answer: the request is made of the approved items.
    fn finish_ask_each(&mut self, ask: AskEach) -> Vec<Effect> {
        let AskEach {
            items,
            approved,
            skipped,
            then,
            ..
        } = ask;
        let note = match skipped {
            0 => String::new(),
            n => format!(" ({} skipped: changed)", plural(n, "file")),
        };
        if approved.is_empty() {
            let _ = self.cancel_op();
            let what = match then {
                AskThen::Delete => "deleted",
                AskThen::Rename(_) => "renamed",
            };
            self.set_message(format!("Nothing {what}{note}"));
            return redraw();
        }
        let chosen: Vec<FileRef> = approved.iter().map(|&i| items[i]).collect();
        let fx = match then {
            AskThen::Delete => {
                if let Some(d) = self.op_draft.as_mut() {
                    let mut keep = vec![false; d.items.len()];
                    for &i in &approved {
                        keep[i] = true;
                    }
                    let mut k = keep.iter();
                    d.items.retain(|_| *k.next().unwrap());
                    let mut k = keep.iter();
                    d.names.retain(|_| *k.next().unwrap());
                }
                self.finish_op(Conflict::Ask)
            }
            AskThen::Rename(spec) => {
                // An answer given earlier may name another file by now.
                let fresh = self.op_draft.as_ref().is_some_and(|d| {
                    self.draft_generation_ok(d)
                        && approved
                            .iter()
                            .all(|&i| self.entry_fresh(d.items[i], &d.names[i]))
                });
                if !fresh {
                    return self.fail_op(STALE_MSG.into());
                }
                self.close_prompt();
                self.op_draft = None;
                let spec = match spec {
                    RenameSpec::Each(all) => RenameSpec::Each(
                        approved
                            .iter()
                            .filter_map(|&i| all.get(i).cloned())
                            .collect(),
                    ),
                    s => s,
                };
                vec![Effect::StartOp(OpRequest::Rename {
                    items: chosen,
                    spec,
                })]
            }
        };
        // Shown after the job (it clears the message line).
        if fx.iter().any(|e| matches!(e, Effect::StartOp(_))) {
            self.ask_skipped = skipped;
        }
        fx
    }

    /// F4 preview: asks `old -> new` for each file whose name changes. The
    /// draft goes back, narrowed to those files, for the freshness checks.
    fn start_rename_preview(&mut self, mut d: OpDraft, spec: RenameSpec) -> Vec<Effect> {
        let mut keep = vec![false; d.items.len()];
        let mut names = Vec::new();
        let mut texts = Vec::new();
        for (i, r) in d.items.iter().enumerate() {
            let old = &self.tree.files(r.dir)[r.idx].name;
            let new = spec.name_of(i, old);
            if new != *old {
                texts.push(format!(
                    "{} \u{2192} {}",
                    old.to_string_lossy(),
                    new.to_string_lossy()
                ));
                names.push(new);
                keep[i] = true;
            }
        }
        if names.is_empty() {
            self.close_prompt();
            self.set_message("Name unchanged");
            return redraw();
        }
        let mut k = keep.iter();
        d.items.retain(|_| *k.next().unwrap());
        let mut k = keep.iter();
        d.names.retain(|_| *k.next().unwrap());
        let items = d.items.clone();
        self.op_draft = Some(d);
        self.case_edit = None;
        self.start_ask_each(items, texts, AskThen::Rename(RenameSpec::Each(names)))
    }

    /// The new names a rename template gives `items` (in their order). The
    /// items exist: checked before.
    fn each_name(&self, template: &str, items: &[FileRef]) -> Vec<OsString> {
        let now = Stamp::local(SystemTime::now());
        let shown = |d: DirId| self.tree.dir_name(d).to_string_lossy().into_owned();
        // The other side of a Split Screen, else the current directory.
        let other = match self.opposite_dirs() {
            Some((dir, _)) => dir
                .file_name()
                .map_or_else(|| "/".to_owned(), |n| n.to_string_lossy().into_owned()),
            None => shown(self.pane.dir),
        };
        (items.iter().enumerate())
            .map(|(index, r)| {
                let e = &self.tree.files(r.dir)[r.idx];
                let meta = std::fs::symlink_metadata(self.tree.path(r.dir).join(&e.name)).ok();
                let time = |t: Option<std::io::Result<SystemTime>>| {
                    Stamp::local(t.and_then(Result::ok).unwrap_or(e.mtime))
                };
                let ctx = Ctx {
                    index,
                    count: items.len(),
                    now,
                    accessed: time(meta.as_ref().map(std::fs::Metadata::accessed)),
                    modified: Stamp::local(e.mtime),
                    // Not every file system knows it: then the last write.
                    created: time(meta.as_ref().map(std::fs::Metadata::created)),
                    dir_name: shown(r.dir),
                    other_dir_name: other.clone(),
                };
                rename_template::apply(&e.name, template, &ctx).unwrap_or_else(|_| e.name.clone())
            })
            .collect()
    }

    pub(super) fn rename_key(&mut self, k: Key) -> Vec<Effect> {
        if let Some(fx) = self.case_key(k) {
            return fx;
        }
        if is(k, KeyCode::F(4)) {
            self.rename_preview = !self.rename_preview;
            let label = self
                .op_draft
                .as_ref()
                .map(|d| d.label.clone())
                .unwrap_or_default();
            if let Some(p) = self.pane.prompt.as_mut() {
                p.info = if self.rename_preview {
                    format!("{label}  Preview")
                } else {
                    label
                };
            }
            return redraw();
        }
        if is(k, KeyCode::Esc) {
            return self.cancel_op();
        }
        if is(k, KeyCode::Enter) {
            let text = self.line_text();
            // The prefill is the (lossy) display name: confirming it as it
            // is means "unchanged", never a mask (a non-UTF-8 name would be
            // renamed to its U+FFFD spelling, `*`/`?` would be wildcards).
            let unchanged = self.op_draft.as_ref().is_some_and(|d| {
                d.scope == OpScope::One
                    && d.items.first().is_some_and(|r| {
                        r.idx < self.tree.files(r.dir).len() && self.file_name(*r) == text
                    })
            });
            if unchanged {
                self.histories.rename.push(&text);
                self.close_prompt();
                self.op_draft = None;
                self.set_message("Name unchanged");
                return redraw();
            }
            // A name that has colons is typed as it is: they must not be
            // read as the start of a number or a date.
            let colon_name = self.op_draft.as_ref().is_some_and(|d| {
                d.scope == OpScope::One
                    && d.items.first().is_some_and(|r| {
                        r.idx < self.tree.files(r.dir).len() && self.file_name(*r).contains(':')
                    })
            }) && !text.contains(['*', '?', '/', '<', '>', '"', '|']);
            let parsed = if colon_name {
                Ok(RenameSpec::Each(vec![text.clone().into()]))
            } else {
                RenameSpec::parse(&text)
            };
            let spec = match parsed {
                Ok(s) => s,
                Err(e) => {
                    let label = self
                        .op_draft
                        .as_ref()
                        .map(|d| d.label.clone())
                        .unwrap_or_default();
                    if let Some(p) = self.pane.prompt.as_mut() {
                        p.info = format!("Error: {e}.  {label}");
                    }
                    return beep();
                }
            };
            self.histories.rename.push(&text);
            if let Err(fx) = self.check_fresh() {
                return fx;
            }
            let Some(d) = self.op_draft.take() else {
                return self.cancel_op();
            };
            self.close_prompt();
            let spec = match spec {
                RenameSpec::Template(t) => RenameSpec::Each(self.each_name(&t, &d.items)),
                s => s,
            };
            if d.scope == OpScope::One {
                let r = d.items[0];
                let name = &self.tree.files(r.dir)[r.idx].name;
                if spec.name_of(0, name) == *name {
                    self.set_message("Name unchanged");
                    return redraw();
                }
            }
            if self.rename_preview {
                return self.start_rename_preview(d, spec);
            }
            return vec![Effect::StartOp(OpRequest::Rename {
                items: d.items,
                spec,
            })];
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
}

fn target_display_name(target: &Path) -> String {
    target
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

pub(super) fn plural(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}
