// SPDX-License-Identifier: GPL-3.0-or-later

//! The Compare filter (Alt-D, manual 1.7.2 under another key): the list of
//! a Branch, Showall or Global File Window is reduced to the files with a
//! repeated name, size or content and similar sets. In a Normal File
//! Window, which cannot hold a name twice, Alt-D is C of the Directory
//! Window for the current directory (see `compare.rs`).
//!
//! The filter only narrows [`super::Pane::files`] in place (a second
//! choice works on what is listed; All files lists everything again) and
//! may sort it for the time being: by name after Duplicate and Unique
//! names, by size after siZe and Content. [`CompareFilterState`] keeps the
//! sort from before. Any rebuild of the list (refresh, relog, another
//! window, another sort, Tags-Only) ends the filter and brings the sort
//! back (see `App::rebuild_list`). Tags are never changed.
//!
//! Names are compared as bytes. Everything but Content works on the
//! entries in memory at once; Content reads the files of equal size as a
//! job ([`OpRequest::CompareFilter`]) whose result is the list of files
//! that stay ([`crate::ops::OpReport::kept`]); Esc leaves the list as it
//! was. A file that cannot be read has no equal.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::SystemTime;

use super::fileops::plural;
use super::prompt::{is, menu_char};
use super::{beep, redraw, App, Effect, OpRequest, PromptKind};
use crate::compare::{
    ignore_time_difference, open_regular, read_block, same_content_in, Aborted, Buffers, BLOCK,
};
use crate::keys::{Key, KeyCode, Window};
use crate::ops::{OpProgress, OpReport, Phase};
use crate::tree::{CancelToken, DirId};
use crate::view::{sort_files, FileRef, Sort, SortKey, WindowKind};

/// The message of an empty result.
pub const NO_MATCH: &str = "No files match";

/// A choice of the Compare filter menu (All files aside).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterChoice {
    /// D: names that are listed more than once.
    Duplicate,
    /// Z: sizes that are listed more than once (within a tolerance).
    Size,
    /// C: contents that are listed more than once.
    Content,
    /// U: names that are listed once.
    Unique,
    /// I: the same name with the same date.
    IdenticalDates,
    /// N: the newest copies of each repeated name.
    Newest,
    /// O: the oldest copies of each repeated name.
    Oldest,
}

/// Which files count as partners of a name in a Global File Window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameScope {
    /// Drive and path do not count.
    All,
    /// A partner on another drive, at any path.
    AcrossDrives,
    /// A partner on another drive at the same path below its top.
    MatchingPaths,
}

/// The step after a menu choice (see [`PromptKind::CompareFilterOptions`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOption {
    /// List 0-byte files too? Y / N (for siZe or Content).
    ZeroBytes(FilterChoice),
    /// The size tolerance line of siZe (bytes, or with K or M).
    Tolerance { zero: bool },
    /// The scope of Duplicate or Unique names in a Global File Window.
    Scope(FilterChoice),
}

/// An active Compare filter of a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompareFilterState {
    /// The sort of the window before the filter; it comes back when the
    /// filter ends.
    pub saved_sort: Sort,
    /// The sort the filter left the list in.
    pub sort: Sort,
}

/// The Content choice for the worker (see [`run_content`]): the listed
/// files that share their size with another one, in list order, with
/// their paths and sizes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentPlan {
    pub files: Vec<(FileRef, PathBuf, u64)>,
}

/// What tells the tree a Content plan was made from: its structure
/// generation and number of directories (a fresh tree that replaced a lost
/// one may have the same generation by chance, hardly also the same
/// number of directories; the references are checked as well).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeStamp {
    generation: u64,
    dirs: usize,
}

const BY_NAME: Sort = Sort {
    key: SortKey::Name,
    ascending: true,
};
const BY_SIZE: Sort = Sort {
    key: SortKey::Size,
    ascending: true,
};

/// Reads a size tolerance: a number of bytes, optionally followed by `K`
/// (KiB) or `M` (MiB), either case; an empty line is 0.
pub fn parse_tolerance(text: &str) -> Option<u64> {
    let t = text.trim();
    if t.is_empty() {
        return Some(0);
    }
    let (num, unit) = match t.char_indices().last() {
        Some((i, 'k' | 'K')) => (&t[..i], 1024),
        Some((i, 'm' | 'M')) => (&t[..i], 1024 * 1024),
        _ => (t, 1),
    };
    let num = num.trim();
    if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    num.parse::<u64>().ok()?.checked_mul(unit)
}

/// Bytes read from the start of each file to sort out files of the same
/// size that differ early.
const HEAD: usize = 4096;

thread_local! {
    /// Files opened by [`run_content`] on this thread (test hook).
    static OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Number of files [`run_content`] has opened on this thread so far (test
/// hook, not part of the stable API).
#[doc(hidden)]
pub fn content_opens() -> usize {
    OPENS.with(|c| c.get())
}

fn opened(n: usize) {
    OPENS.with(|c| c.set(c.get() + n));
}

/// A hash of the first [`HEAD`] bytes of a regular file (equal heads give
/// equal hashes; the byte compare later confirms equal content).
fn read_head(path: &std::path::Path, buf: &mut [u8]) -> std::io::Result<u64> {
    use std::hash::{DefaultHasher, Hasher};
    opened(1);
    let mut f = open_regular(path)?;
    let n = read_block(&mut f, &mut buf[..HEAD])?;
    let mut h = DefaultHasher::new();
    h.write(&buf[..n]);
    Ok(h.finish())
}

/// A hash of the whole content of a regular file, read in blocks with the
/// cancel token checked before each; `Ok(None)` if it cannot be read.
fn hash_content(
    path: &std::path::Path,
    buf: &mut [u8],
    cancel: &CancelToken,
) -> Result<Option<u64>, Aborted> {
    use std::hash::{DefaultHasher, Hasher};
    opened(1);
    let Ok(mut f) = open_regular(path) else {
        return Ok(None);
    };
    let mut h = DefaultHasher::new();
    loop {
        if cancel.is_cancelled() {
            return Err(Aborted);
        }
        match read_block(&mut f, buf) {
            Ok(0) => return Ok(Some(h.finish())),
            Ok(n) => h.write(&buf[..n]),
            Err(_) => return Ok(None),
        }
    }
}

/// Content: the files of the plan that have the content of at least one
/// other file of the plan (files of different sizes never do). The run
/// gives a result only when it is complete; cancelled, `kept` stays
/// `None` and the list is left as it was. A [`Phase::End`] event follows
/// each file looked at.
///
/// Files of the same size: in a group of three or more, the first
/// [`HEAD`] bytes of each file are read once and only files with equal
/// head hashes go on; of those, in a bucket of three or more, the whole content
/// is hashed once. Only files that are still together are compared byte
/// by byte, each with the first file of each class of equal content found
/// so far, so hash collisions do not count. A file that cannot be read
/// has no equal. The read buffers are allocated once per run.
pub fn run_content(
    plan: &ContentPlan,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    let mut report = OpReport::default();
    let total = plan.files.len();
    let mut groups: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (i, (_, _, size)) in plan.files.iter().enumerate() {
        groups.entry(*size).or_default().push(i);
    }
    let path = |i: usize| plan.files[i].1.as_path();
    let mut bufs = Buffers::default();
    let mut block = vec![0u8; BLOCK];
    let mut keep = vec![false; total];
    let mut done = 0;
    let mut step = |i: usize, done: &mut usize| {
        *done += 1;
        progress(OpProgress {
            done: *done,
            total,
            path: path(i).to_owned(),
            phase: Phase::End { untag: false },
        });
    };
    for members in groups.values() {
        let buckets: Vec<Vec<usize>> = if members.len() >= 3 {
            let mut by_head: HashMap<u64, Vec<usize>> = HashMap::new();
            for &i in members {
                if cancel.is_cancelled() {
                    return report;
                }
                // A file that cannot be read drops out.
                if let Ok(head) = read_head(path(i), &mut block) {
                    by_head.entry(head).or_default().push(i);
                }
                step(i, &mut done);
            }
            by_head.into_values().collect()
        } else {
            for &i in members {
                if cancel.is_cancelled() {
                    return report;
                }
                step(i, &mut done);
            }
            vec![members.clone()]
        };
        for bucket in buckets.into_iter().filter(|b| b.len() > 1) {
            let parts: Vec<Vec<usize>> = if bucket.len() >= 3 {
                let mut by_hash: HashMap<u64, Vec<usize>> = HashMap::new();
                for i in bucket {
                    match hash_content(path(i), &mut block, cancel) {
                        Ok(Some(h)) => by_hash.entry(h).or_default().push(i),
                        Ok(None) => {}
                        Err(Aborted) => return report,
                    }
                }
                by_hash.into_values().collect()
            } else {
                vec![bucket]
            };
            for part in parts.into_iter().filter(|p| p.len() > 1) {
                // Classes of equal content, each named by its first file.
                let mut classes: Vec<Vec<usize>> = Vec::new();
                for i in part {
                    if cancel.is_cancelled() {
                        return report;
                    }
                    let mut found = None;
                    for (c, class) in classes.iter().enumerate() {
                        opened(2);
                        match same_content_in(path(class[0]), path(i), cancel, &mut bufs) {
                            Ok(true) => {
                                found = Some(c);
                                break;
                            }
                            Ok(false) => {}
                            Err(Aborted) => return report,
                        }
                    }
                    match found {
                        Some(c) => classes[c].push(i),
                        None => classes.push(vec![i]),
                    }
                }
                for class in classes.iter().filter(|c| c.len() > 1) {
                    for &i in class {
                        keep[i] = true;
                    }
                }
            }
        }
    }
    if cancel.is_cancelled() {
        // Esc after the last file: the list stays all the same.
        return report;
    }
    let kept: Vec<FileRef> = (plan.files.iter().zip(&keep))
        .filter(|(_, k)| **k)
        .map(|((r, _, _), _)| *r)
        .collect();
    report.done = kept.len();
    report.skipped = total - kept.len();
    report.kept = Some(kept);
    report
}

impl App {
    /// Alt-D in a file window.
    pub(super) fn compare_filter_cmd(&mut self) -> Vec<Effect> {
        match self.pane.window {
            Window::File(WindowKind::Normal) => self.compare_cmd(false),
            Window::File(_) => {
                self.refresh();
                self.open_menu(PromptKind::CompareFilterMenu)
            }
            _ => beep(),
        }
    }

    /// The keys of the Compare filter menu.
    pub(super) fn compare_filter_menu_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            return redraw();
        }
        let global = self.pane.window == Window::File(WindowKind::Global);
        let choice = match menu_char(k) {
            Some('d') => FilterChoice::Duplicate,
            Some('u') => FilterChoice::Unique,
            Some('z') => FilterChoice::Size,
            Some('c') => FilterChoice::Content,
            Some('i') => FilterChoice::IdenticalDates,
            Some('n') => FilterChoice::Newest,
            Some('o') => FilterChoice::Oldest,
            Some('a') => {
                self.close_prompt();
                self.end_compare_filter();
                return redraw();
            }
            _ => return beep(),
        };
        let option = match choice {
            FilterChoice::Duplicate | FilterChoice::Unique if global => {
                Some(FilterOption::Scope(choice))
            }
            FilterChoice::Size | FilterChoice::Content => Some(FilterOption::ZeroBytes(choice)),
            _ => None,
        };
        if let Some(option) = option {
            return self.open_menu(PromptKind::CompareFilterOptions { option });
        }
        self.close_prompt();
        match choice {
            FilterChoice::Duplicate => self.filter_names(true, NameScope::All),
            FilterChoice::Unique => self.filter_names(false, NameScope::All),
            _ => self.filter_dates(choice),
        }
    }

    /// The keys of the step after a menu choice.
    pub(super) fn compare_filter_options_key(
        &mut self,
        k: Key,
        option: FilterOption,
    ) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            return redraw();
        }
        match option {
            FilterOption::ZeroBytes(choice) => {
                let zero = match menu_char(k) {
                    Some('y') => true,
                    Some('n') => false,
                    _ => return beep(),
                };
                if choice == FilterChoice::Content {
                    self.close_prompt();
                    return self.start_content(zero);
                }
                let option = FilterOption::Tolerance { zero };
                self.open(PromptKind::CompareFilterOptions { option }, "0");
                redraw()
            }
            FilterOption::Tolerance { zero } => {
                if !is(k, KeyCode::Enter) {
                    return if self.edit(k) { redraw() } else { Vec::new() };
                }
                let Some(tol) = parse_tolerance(&self.line_text()) else {
                    self.set_message("Not a size: a number of bytes, or with K or M (4K, 2M)");
                    return beep();
                };
                self.close_prompt();
                self.filter_sizes(zero, tol)
            }
            FilterOption::Scope(choice) => {
                let scope = match menu_char(k) {
                    Some('a') => NameScope::All,
                    Some('d') => NameScope::AcrossDrives,
                    Some('p') => NameScope::MatchingPaths,
                    _ => return beep(),
                };
                self.close_prompt();
                self.filter_names(choice == FilterChoice::Duplicate, scope)
            }
        }
    }

    /// All files: the filter ends, the whole list and the sort from before
    /// come back.
    pub(super) fn end_compare_filter(&mut self) {
        if let Some(st) = self.pane.compare_filter.take() {
            if self.pane.sort == st.sort {
                self.pane.sort = st.saved_sort;
            }
        }
        self.list_key = None;
        self.refresh();
    }

    /// The listed files that are valid in the tree (after bringing the
    /// list up to date).
    fn listed_now(&mut self) -> Vec<FileRef> {
        self.refresh();
        let tree = &self.tree;
        (self.pane.files.iter())
            .filter(|r| (r.dir.0 as usize) < tree.dir_count() && r.idx < tree.files(r.dir).len())
            .copied()
            .collect()
    }

    fn name_of(&self, r: FileRef) -> &OsString {
        &self.tree.files(r.dir)[r.idx].name
    }

    fn mtime_of(&self, r: FileRef) -> SystemTime {
        self.tree.files(r.dir)[r.idx].mtime
    }

    fn size_of(&self, r: FileRef) -> u64 {
        self.tree.files(r.dir)[r.idx].size
    }

    /// Duplicate (`repeated`) or Unique names.
    fn filter_names(&mut self, repeated: bool, scope: NameScope) -> Vec<Effect> {
        let files = self.listed_now();
        let mut tops: HashMap<DirId, (DirId, PathBuf)> = HashMap::new();
        let mut place = |app: &App, d: DirId| {
            tops.entry(d)
                .or_insert_with(|| {
                    let top = app.tree.top_of(d);
                    let rel = app.tree.path(d);
                    let rel = rel
                        .strip_prefix(app.tree.path(top))
                        .map(PathBuf::from)
                        .unwrap_or(rel);
                    (top, rel)
                })
                .clone()
        };
        // Per key: the files and the drives they are on.
        let mut groups: HashMap<(OsString, Option<PathBuf>), (usize, HashSet<DirId>)> =
            HashMap::new();
        let mut keys = Vec::with_capacity(files.len());
        for &r in &files {
            let (top, rel) = place(self, r.dir);
            let key = (
                self.name_of(r).clone(),
                (scope == NameScope::MatchingPaths).then_some(rel),
            );
            let g = groups.entry(key.clone()).or_default();
            g.0 += 1;
            g.1.insert(top);
            keys.push(key);
        }
        let keep: Vec<FileRef> = (files.iter().zip(&keys))
            .filter(|(_, key)| {
                let (n, drives) = &groups[*key];
                let partner = match scope {
                    NameScope::All => *n > 1,
                    _ => drives.len() > 1,
                };
                partner == repeated
            })
            .map(|(r, _)| *r)
            .collect();
        self.reduce(keep, Some(BY_NAME))
    }

    /// siZe: files with another file at most `tol` bytes bigger or smaller;
    /// 0-byte files only with `zero`.
    fn filter_sizes(&mut self, zero: bool, tol: u64) -> Vec<Effect> {
        let mut files: Vec<FileRef> = (self.listed_now().into_iter())
            .filter(|&r| zero || self.size_of(r) > 0)
            .collect();
        sort_files(&self.tree, &mut files, BY_SIZE);
        let sizes: Vec<u64> = files.iter().map(|&r| self.size_of(r)).collect();
        let near = |i: usize, j: usize| sizes[i].abs_diff(sizes[j]) <= tol;
        let keep: Vec<FileRef> = (0..files.len())
            .filter(|&i| (i > 0 && near(i, i - 1)) || (i + 1 < files.len() && near(i, i + 1)))
            .map(|i| files[i])
            .collect();
        self.reduce(keep, Some(BY_SIZE))
    }

    /// Identical dates, Newest and Oldest dates: by name, with the time
    /// tolerance of the comparisons.
    fn filter_dates(&mut self, choice: FilterChoice) -> Vec<Effect> {
        let files = self.listed_now();
        let tol = self.compare_tol;
        let mut groups: HashMap<&OsString, Vec<SystemTime>> = HashMap::new();
        for &r in &files {
            groups
                .entry(self.name_of(r))
                .or_default()
                .push(self.mtime_of(r));
        }
        let keep: Vec<FileRef> = (files.iter().copied())
            .filter(|&r| {
                let times = &groups[self.name_of(r)];
                let t = self.mtime_of(r);
                if times.len() < 2 {
                    return false;
                }
                let same = |u: SystemTime| ignore_time_difference(t, u, tol);
                match choice {
                    // Another copy (the file itself is one of the times).
                    FilterChoice::IdenticalDates => times.iter().filter(|&&u| same(u)).count() > 1,
                    FilterChoice::Newest => times.iter().max().is_some_and(|&m| same(m)),
                    _ => times.iter().min().is_some_and(|&m| same(m)),
                }
            })
            .collect();
        self.reduce(keep, None)
    }

    /// Content: the regular files of a size listed more than once go to
    /// the job; with none, the result (empty) is there at once. FIFOs,
    /// devices and sockets are left out: opening one can have effects.
    fn start_content(&mut self, zero: bool) -> Vec<Effect> {
        let files: Vec<FileRef> = (self.listed_now().into_iter())
            .filter(|&r| self.tree.files(r.dir)[r.idx].mode & 0o170000 == 0o100000)
            .filter(|&r| zero || self.size_of(r) > 0)
            .collect();
        let mut count: HashMap<u64, usize> = HashMap::new();
        for &r in &files {
            *count.entry(self.size_of(r)).or_default() += 1;
        }
        let candidates: Vec<(FileRef, PathBuf, u64)> = (files.into_iter())
            .filter(|&r| count[&self.size_of(r)] > 1)
            .map(|r| {
                let path = self.tree.path(r.dir).join(self.name_of(r));
                (r, path, self.size_of(r))
            })
            .collect();
        if candidates.is_empty() {
            return self.reduce(Vec::new(), Some(BY_SIZE));
        }
        vec![
            Effect::StartOp(OpRequest::CompareFilter(ContentPlan { files: candidates })),
            Effect::Redraw,
        ]
    }

    /// The result of a Content job (see `finish_job`): the list is reduced
    /// if the job is complete and the tree has the structure the plan was
    /// made from; the message line.
    pub(super) fn finish_content(&mut self, report: &OpReport, stamp: TreeStamp) -> String {
        if let Some((p, e)) = report.failed.first() {
            return format!("List unchanged - {}: {e}", p.display());
        }
        match &report.kept {
            Some(kept) if stamp == self.tree_stamp() && self.refs_valid(kept) => {
                self.reduce(kept.clone(), Some(BY_SIZE));
                self.message.take().unwrap_or_default()
            }
            Some(_) => "The tree changed meanwhile: list unchanged".into(),
            None => "Compare filter aborted: list unchanged".into(),
        }
    }

    pub(super) fn tree_stamp(&self) -> TreeStamp {
        TreeStamp {
            generation: self.tree.structure_generation(),
            dirs: self.tree.dir_count(),
        }
    }

    /// All references point to an entry of an attached directory.
    pub(super) fn refs_valid(&self, refs: &[FileRef]) -> bool {
        refs.iter().all(|r| {
            (r.dir.0 as usize) < self.tree.dir_count()
                && self.tree.is_attached(r.dir)
                && r.idx < self.tree.files(r.dir).len()
        })
    }

    /// After a Delete from a filtered list (see `finish_job`, after the
    /// refresh that ended the filter): the files of `names` that are still
    /// listed stay, in the filter's sort, with the filter active again.
    pub(super) fn restore_compare_filter(
        &mut self,
        st: CompareFilterState,
        names: &[(DirId, OsString)],
    ) {
        if !matches!(self.pane.window, Window::File(k) if k != WindowKind::Normal) {
            return;
        }
        let wanted: HashSet<(DirId, &OsString)> = names.iter().map(|(d, n)| (*d, n)).collect();
        let tree = &self.tree;
        let mut files: Vec<FileRef> = (self.pane.files.iter().copied())
            .filter(|r| {
                tree.files(r.dir)
                    .get(r.idx)
                    .is_some_and(|f| wanted.contains(&(r.dir, &f.name)))
            })
            .collect();
        sort_files(&self.tree, &mut files, st.sort);
        self.pane.files = files;
        self.pane.sort = st.sort;
        self.pane.compare_filter = Some(st);
        if let Some(k) = self.list_key.as_mut() {
            k.sort = st.sort;
        }
    }

    /// Makes `keep` the list, sorted by `sort` if given (else in list
    /// order), with the filter marked as active. The highlight stays on its
    /// file if that is listed, else it goes to the first row.
    fn reduce(&mut self, mut keep: Vec<FileRef>, sort: Option<Sort>) -> Vec<Effect> {
        let cur = self.current_file();
        let now = self.pane.sort;
        let st = self.pane.compare_filter.get_or_insert(CompareFilterState {
            saved_sort: now,
            sort: now,
        });
        if let Some(s) = sort {
            st.sort = s;
            self.pane.sort = s;
            sort_files(&self.tree, &mut keep, s);
        }
        self.pane.file_row = cur
            .and_then(|c| keep.iter().position(|&r| r == c))
            .unwrap_or(0);
        self.pane.files = keep;
        // The list stands for the sort it is in now.
        if let Some(k) = self.list_key.as_mut() {
            k.sort = self.pane.sort;
        }
        self.pane.scroll = self.pane.scroll.min(self.pane.file_row);
        self.ensure_visible();
        let n = self.pane.files.len();
        if n == 0 {
            self.set_message(NO_MATCH);
        } else {
            self.set_message(format!("{} listed", plural(n, "file")));
        }
        redraw()
    }
}
