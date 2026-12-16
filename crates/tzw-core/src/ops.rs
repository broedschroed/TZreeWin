// SPDX-License-Identifier: GPL-3.0-or-later

//! File operations over tagged files: Copy, Move and Delete (manual 3.1).
//!
//! A caller builds an [`OpPlan`] (the tagged files, the destination, how
//! the directory structure is reproduced and what to do with existing
//! destination files), checks it with [`validate`] and executes it with
//! [`run`]. All prompts of the original ("Make new path?", "Automatically
//! replace existing files?") are the caller's job; `run` never asks.
//!
//! Safety rules:
//! - Nothing is overwritten unless the [`Conflict`] policy says so. Every
//!   copy is written to a temporary file in the destination directory
//!   first and takes its final name only when it is complete (see
//!   `copy_one`): with replacement by `rename` over the old file, so a
//!   failed copy never destroys it; without replacement by
//!   `renameat2(RENAME_NOREPLACE)`, so a file that appeared in the
//!   meantime is never clobbered. An interrupted copy never leaves a
//!   partial file under the real name.
//! - A source is never copied or moved onto itself (same device and inode,
//!   which also catches symlinked destination paths and hard links; a
//!   symlink source is also compared with the file it points to):
//!   "Cannot copy/move file into itself" (manual 3.1.1). Only Copy with
//!   [`Conflict::Rename`] makes a numbered copy then.
//! - One run never replaces a file it wrote itself (two sources with the
//!   same name into one directory), nor a source of the same run that is
//!   not done yet (still to come, or failed/skipped earlier): the file that
//!   would replace it becomes a conflict.
//! - Move with replacement uses `rename`; without replacement it uses
//!   `renameat2(RENAME_NOREPLACE)` (atomic, keeps inode and owner), only
//!   where that is unsupported `link` + `unlink`; both never replace a
//!   target that appeared in the meantime. Across filesystems (`EXDEV`) or
//!   without hard link support it copies (as above) and deletes the source
//!   only after the copy fully succeeded, the copied size matches the
//!   source and the destination file system was flushed to the disk
//!   (`syncfs`, once per file system for a batch of files, see
//!   [`run_with`]); a failed flush keeps the source. Plain Copy does not
//!   flush.
//! - Only regular files and symlinks are copied; FIFOs, devices and sockets
//!   are refused before anything is opened (a same-filesystem Move of them
//!   is allowed). The source is opened once without following symlinks or
//!   blocking and must still be the planned regular file (device and
//!   inode); the contents are copied from that descriptor.
//! - Cancel is checked between files and between 8 MiB chunks of a file; a
//!   file interrupted by it is removed again and keeps its tag.
//! - [`OpKind::Delete`] removes files permanently (v1 has no trash).
//! - Files that succeed lose their tag; skipped, conflicting and failed
//!   files keep it. A problem with one file never aborts the others.
//!
//! Copies keep the modification and access times (best effort) and the
//! permission bits `0o777` (never setuid/setgid). Symlinks are copied as
//! symlinks.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, FileTimes, Metadata, OpenOptions};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use crate::fsutil::noreplace_unsupported;
use crate::tree::{CancelToken, DirId, FileEntry, Tree};
use crate::view::FileRef;

/// First number used by [`Conflict::Rename`] ("Rename Seq", manual 3.1.1
/// and 3.1.2: the copy gets a free name with a counter in brackets added
/// before the extension).
///
/// Pattern: `<stem>(<n>)<ext>` where `<ext>` is the part from the last `.`
/// on (a leading dot does not start an extension), `n` counts up from this
/// constant until the name is free: `a.txt`, `a(2).txt`, `a(3).txt`.
pub const RENAME_SEQ_FIRST: u32 = 2;

/// Upper bound for the Rename Seq search.
const RENAME_SEQ_LIMIT: u32 = 100_000;

/// The Rename Seq name number `n` for `name` (see [`RENAME_SEQ_FIRST`]).
pub fn rename_seq(name: &OsStr, n: u32) -> OsString {
    let b = name.as_bytes();
    let split = match b.iter().rposition(|&c| c == b'.') {
        Some(i) if i > 0 => i,
        _ => b.len(),
    };
    let mut out = b[..split].to_vec();
    out.extend_from_slice(format!("({n})").as_bytes());
    out.extend_from_slice(&b[split..]);
    OsString::from_vec(out)
}

/// What to do when the destination file already exists (manual 3.1.2,
/// "Automatically replace existing files?").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    /// "No": prompt for each file. [`run`] does not prompt; it leaves the
    /// file alone (tagged) and lists it in [`OpReport::conflicts`] so the
    /// caller can ask and run those files again with a concrete policy.
    Ask,
    /// "Yes": replace existing files.
    Overwrite,
    /// "neVer": never replace; the file is skipped.
    Skip,
    /// "Older": replace only destination files older than the source;
    /// same timestamp or newer are skipped.
    Newer,
    /// "Diff": replace files with a different size or timestamp.
    Diff,
    /// "Rename Seq": copy/move under the next free numbered name.
    Rename,
}

/// The operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpKind {
    Copy,
    Move,
    /// Permanent deletion (no trash in v1). `dest` and `layout` are ignored.
    Delete,
}

/// How source directories are reproduced below the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestLayout {
    /// All files into the destination directory itself (Ctrl-Copy/Move,
    /// manual 3.1.2).
    Flat,
    /// Alt-Copy/Move "Relative" (manual 3.1.3): only the subdirectory path
    /// below the given (current) directory is duplicated. `base/sub/x.txt`
    /// goes to `dest/sub/x.txt`.
    KeepRelative(DirId),
    /// Alt-Copy/Move "Current": the current directory's name plus the
    /// subdirectory path is duplicated: `dest/base/sub/x.txt`.
    KeepCurrent(DirId),
    /// Alt-Copy/Move "Full": the full path of each file is duplicated below
    /// the destination: `dest/home/user/x.txt`.
    KeepFull,
}

/// A planned operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpPlan {
    pub kind: OpKind,
    /// The files, usually the tagged files of the file window.
    pub items: Vec<FileRef>,
    /// Destination directory (created by [`run`] if missing; the caller
    /// asks "Make new path?" first).
    pub dest: PathBuf,
    pub layout: DestLayout,
    pub conflict: Conflict,
}

/// Progress of a running operation.
///
/// A file event is a [`Phase::Start`] or [`Phase::End`] whose `path` is one
/// of the listed source files of the request: Copy, Move, Delete, Rename,
/// attributes, Pack, extraction and the search in tagged files send one
/// `Start` and, later, one `End` for each file they handle (Pack ends them
/// all once the archive is in place). Any other `End` only reports progress and has no `Start`: the
/// members of an extracted archive (`path` is `archive/member`) and the
/// entries of directory operations and Refresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpProgress {
    /// Files handled so far (done, skipped, conflicting or failed).
    pub done: usize,
    pub total: usize,
    /// The source file (extraction: the archive), or what a progress-only
    /// event names.
    pub path: PathBuf,
    pub phase: Phase,
}

/// Where in the work on [`OpProgress::path`] an operation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The file is about to be handled.
    Start,
    /// It has been handled. May also come without a `Start`, see
    /// [`OpProgress`].
    End {
        /// The operation took its tag (or the file) away; false for failed,
        /// skipped and conflicting files and where tags are kept.
        untag: bool,
    },
}

/// Outcome of [`run`].
#[derive(Debug, Default)]
pub struct OpReport {
    /// Files copied, moved or deleted.
    pub done: usize,
    /// Files left alone because of the [`Conflict`] policy.
    pub skipped: usize,
    /// Source path and error of every file that failed.
    pub failed: Vec<(PathBuf, io::Error)>,
    /// `(source, existing destination)` pairs left alone under
    /// [`Conflict::Ask`].
    pub conflicts: Vec<(PathBuf, PathBuf)>,
    /// Why files were skipped, `(reason, count)` in first-seen order
    /// (only where the operation knows reasons, e.g. archives).
    pub skip_reasons: Vec<(String, usize)>,
    /// The request was refused as a whole, before any file was handled;
    /// the reason is the one entry of `failed`.
    pub refused: bool,
    /// The Compare filter's Content: the files that stay listed, given
    /// only by a complete run.
    pub kept: Option<Vec<crate::view::FileRef>>,
}

impl OpReport {
    /// Counts skip reasons; text after a `:` (a name) is not part of the
    /// reason.
    pub fn note_skips<'a>(&mut self, reasons: impl IntoIterator<Item = &'a str>) {
        for why in reasons {
            let why = why.split(':').next().unwrap_or(why).trim();
            match self.skip_reasons.iter_mut().find(|(r, _)| r == why) {
                Some((_, n)) => *n += 1,
                None => self.skip_reasons.push((why.to_string(), 1)),
            }
        }
    }
}

/// Why a plan cannot run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpError {
    /// A structure-preserving copy/move into the source branch itself.
    DestInsideSource,
    /// The destination exists but is not a directory.
    DestNotDir,
    /// A file reference does not exist in the tree (stale).
    BadItem(FileRef),
    /// With `KeepRelative`/`KeepCurrent`, a file is not below the base
    /// directory (or the base does not exist).
    OutsideBase(PathBuf),
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpError::DestInsideSource => write!(f, "destination is inside the source"),
            OpError::DestNotDir => write!(f, "destination is not a directory"),
            OpError::BadItem(r) => write!(f, "no such file entry {r:?}"),
            OpError::OutsideBase(p) => {
                write!(f, "{} is not below the current directory", p.display())
            }
        }
    }
}

impl std::error::Error for OpError {}

/// Filesystem primitives used by [`run_with`], replaceable in tests.
#[derive(Debug, Clone, Copy)]
pub struct OpEnv {
    /// Renames a file (`std::fs::rename`). Errors with `EXDEV` make Move
    /// fall back to copy and delete.
    pub rename: fn(&Path, &Path) -> io::Result<()>,
    /// Copies the contents of the opened source `from` into the already
    /// created, empty file `to` (`std::io::copy` in chunks, which uses
    /// `copy_file_range` where it can). Stops with an `Interrupted` error
    /// between chunks once `cancel` is set.
    pub copy_file: fn(&File, &File, &CancelToken) -> io::Result<u64>,
    /// Creates a hard link (`std::fs::hard_link`). Used by Move without
    /// replacement because it never replaces an existing target.
    pub hard_link: fn(&Path, &Path) -> io::Result<()>,
    /// Renames without ever replacing the target (`renameat2` with
    /// `RENAME_NOREPLACE`): fails with `AlreadyExists` if it exists.
    pub rename_noreplace: fn(&Path, &Path) -> io::Result<()>,
    /// Writes the file system that holds the directory `dir` to the disk
    /// (`syncfs` on it): file data, inodes and directory entries. Called
    /// before a source is removed whose data was copied (Move to another
    /// file system, the copy fallback of Rename); an error keeps the
    /// source.
    pub flush: fn(&Path) -> io::Result<()>,
}

/// `syncfs` on the file system of `dir`. Unlike `fsync` on a directory it
/// works on every file system (one without a sync operation has nothing
/// to write and succeeds) and, since Linux 5.8, reports write-back errors
/// of the whole file system, which counts as a failure here.
fn real_flush(dir: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let d = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(dir)?;
    crate::dirops::sys::syncfs(d.as_raw_fd())
}

/// The error of a source kept because its copy could not be flushed.
pub(crate) fn not_flushed(e: &io::Error) -> io::Error {
    io::Error::new(
        e.kind(),
        format!("source kept: the copy could not be written to the disk ({e})"),
    )
}

fn real_hard_link(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)
}

fn real_rename(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

fn real_copy(from: &File, to: &File, cancel: &CancelToken) -> io::Result<u64> {
    use std::io::Read;
    const CHUNK: u64 = 8 << 20;
    let mut to = to;
    let mut total = 0;
    loop {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let n = io::copy(&mut from.take(CHUNK), &mut to)?;
        if n == 0 {
            return Ok(total);
        }
        total += n;
    }
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "cancelled")
}

impl Default for OpEnv {
    fn default() -> Self {
        OpEnv {
            rename: real_rename,
            copy_file: real_copy,
            hard_link: real_hard_link,
            rename_noreplace: crate::fsutil::rename_noreplace,
            flush: real_flush,
        }
    }
}

/// Checks a plan before running it. Changes nothing.
///
/// A flat copy into a subdirectory of a source directory is fine (the item
/// list is fixed); structure-preserving layouts reject a destination equal
/// to or inside the source branch (the base directory, or each file's
/// directory for `KeepFull`).
pub fn validate(tree: &Tree, plan: &OpPlan) -> Result<(), OpError> {
    for r in &plan.items {
        if r.dir.0 as usize >= tree.dir_count() || r.idx >= tree.files(r.dir).len() {
            return Err(OpError::BadItem(*r));
        }
    }
    if plan.kind == OpKind::Delete {
        return Ok(());
    }
    match fs::metadata(&plan.dest) {
        Ok(m) if !m.is_dir() => return Err(OpError::DestNotDir),
        Ok(_) => {}
        // A dangling symlink or similar: cannot become a directory.
        Err(_) if fs::symlink_metadata(&plan.dest).is_ok() => return Err(OpError::DestNotDir),
        Err(_) => {}
    }
    let dest = resolve(&plan.dest);
    match plan.layout {
        DestLayout::Flat => {}
        DestLayout::KeepRelative(base) | DestLayout::KeepCurrent(base) => {
            if base.0 as usize >= tree.dir_count() {
                return Err(OpError::OutsideBase(PathBuf::new()));
            }
            for r in &plan.items {
                if rel_below(tree, r.dir, base).is_none() {
                    let f = &tree.files(r.dir)[r.idx];
                    return Err(OpError::OutsideBase(tree.path(r.dir).join(&f.name)));
                }
            }
            if dest.starts_with(resolve(&tree.path(base))) {
                return Err(OpError::DestInsideSource);
            }
        }
        DestLayout::KeepFull => {
            for r in &plan.items {
                if dest.starts_with(resolve(&tree.path(r.dir))) {
                    return Err(OpError::DestInsideSource);
                }
            }
        }
    }
    Ok(())
}

/// Runs a plan with the real filesystem. See [`run_with`].
pub fn run(
    tree: &mut Tree,
    plan: &OpPlan,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    run_with(tree, plan, cancel, progress, &OpEnv::default())
}

/// Runs a plan file by file in `items` order.
///
/// The plan is validated first; if that fails nothing is done and the
/// error is reported in `failed` under the destination path. `cancel` is
/// checked before each file: files already handled stay handled, the rest
/// keep their tags. `progress` is called before and after each file
/// ([`Phase`]). When the run
/// ends (also when cancelled) the tree reflects every handled file, applied
/// in one pass per directory: moved/deleted entries are removed, copied
/// sources are untagged, and destination entries are added or replaced
/// when the destination directory (or its nearest existing ancestor, for
/// newly created directories) is part of the tree.
///
/// A Move that had to copy (another file system, no hard links) removes
/// the source only after its copy is on the disk: the copied files wait,
/// and every [`FLUSH_FILES`] files or [`FLUSH_BYTES`] bytes, and at the
/// end of the run (also when cancelled), each destination file system is
/// flushed once ([`OpEnv::flush`]) before their sources are removed. A
/// failed flush fails all waiting files of that file system: the sources
/// stay (tagged), the copies too. Their [`Phase::End`] comes after the
/// flush.
pub fn run_with(
    tree: &mut Tree,
    plan: &OpPlan,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
    env: &OpEnv,
) -> OpReport {
    if let Err(e) = validate(tree, plan) {
        let mut report = OpReport::default();
        report.failed.push((
            plan.dest.clone(),
            io::Error::new(io::ErrorKind::InvalidInput, e),
        ));
        return report;
    }
    let items = snapshot(tree, plan);
    let ids: Vec<Option<FileId>> = items
        .iter()
        .map(|it| {
            fs::symlink_metadata(&it.src)
                .ok()
                .map(|m| (m.dev(), m.ino()))
        })
        .collect();
    let mut pending: Pending = HashMap::new();
    for id in ids.iter().flatten() {
        *pending.entry(*id).or_default() += 1;
    }
    let mut st = RunState {
        kind: plan.kind,
        total: items.len(),
        report: OpReport::default(),
        written: HashSet::new(),
        pending,
        open: items.iter().map(|it| (it.dir, it.name.clone())).collect(),
        batch: Batch::default(),
        waiting: Vec::new(),
        waiting_bytes: 0,
        items,
        ids,
    };
    // Files handled so far, as reported in `OpProgress::done`.
    let mut reached = 0;
    for i in 0..st.items.len() {
        if cancel.is_cancelled() {
            break;
        }
        st.event(progress, i, i, Phase::Start);
        let it = &st.items[i];
        let outcome = match plan.kind {
            OpKind::Delete => match delete_one(&it.src) {
                Ok(()) => Outcome::Done(None),
                Err(e) => Outcome::Failed(e, None),
            },
            OpKind::Copy | OpKind::Move => transfer(
                env,
                plan.kind,
                plan.conflict,
                &it.src,
                &it.dest_dir,
                &it.name,
                &Protected {
                    written: &st.written,
                    pending: &st.pending,
                },
                cancel,
            ),
        };
        match outcome {
            // Interrupted by the user: nothing was written, the file
            // keeps its tag and counts nowhere.
            Outcome::Cancelled => {
                st.event(progress, i, i, Phase::End { untag: false });
                break;
            }
            Outcome::Copied(dest) => {
                reached = i + 1;
                st.wait(tree, i, dest);
                if st.waiting.len() >= FLUSH_FILES || st.waiting_bytes >= FLUSH_BYTES {
                    st.flush(tree, env, progress, reached);
                }
            }
            outcome => {
                reached = i + 1;
                let untag = st.settle(tree, i, outcome);
                st.event(progress, i, reached, Phase::End { untag });
            }
        }
    }
    st.flush(tree, env, progress, reached);
    st.batch.apply(tree);
    st.report
}

/// The most copied files of a Move that wait for one flush.
pub const FLUSH_FILES: usize = 1000;

/// The most bytes of copied files of a Move that wait for one flush.
pub const FLUSH_BYTES: u64 = 256 << 20;

/// A Move by copy whose source waits for the flush.
struct Waiting {
    /// Index into the items.
    item: usize,
    /// The complete copy.
    dest: PathBuf,
    /// Device of the copy's directory: one flush per file system.
    dev: u64,
}

/// The state of one [`run_with`].
struct RunState {
    kind: OpKind,
    total: usize,
    items: Vec<Item>,
    /// Device and inode of each item before the run.
    ids: Vec<Option<FileId>>,
    report: OpReport,
    /// Targets written by this run: never replaced again by the same run.
    written: HashSet<PathBuf>,
    /// (dev, inode) of sources not done yet, with a count for hard links
    /// tagged under several names: never replaced by another file of the
    /// run, because that would destroy them before they are processed.
    pending: Pending,
    /// Sources not (yet) done: their tree entries keep their tag even if
    /// an earlier target replaced the entry.
    open: HashSet<(DirId, OsString)>,
    /// File list changes, applied once per directory after the loop.
    batch: Batch,
    /// Moves by copy whose sources are removed after the next flush.
    waiting: Vec<Waiting>,
    waiting_bytes: u64,
}

impl RunState {
    fn event(&self, progress: &mut dyn FnMut(OpProgress), item: usize, done: usize, phase: Phase) {
        progress(OpProgress {
            done,
            total: self.total,
            path: self.items[item].src.clone(),
            phase,
        })
    }

    /// Lets the source of a complete copy wait for the flush. The copy
    /// counts as written at once; the source stays pending.
    fn wait(&mut self, tree: &mut Tree, item: usize, dest: PathBuf) {
        self.written.insert(dest.clone());
        let dir = dest.parent().unwrap_or(Path::new("."));
        match fs::metadata(dir) {
            Ok(m) => {
                self.waiting_bytes += fs::symlink_metadata(&dest).map_or(0, |m| m.len());
                self.waiting.push(Waiting {
                    item,
                    dest,
                    dev: m.dev(),
                });
            }
            Err(e) => {
                // Cannot tell which file system to flush: keep the source.
                let e = not_flushed(&e);
                self.settle(tree, item, Outcome::Failed(e, Some(dest)));
            }
        }
    }

    /// Flushes each file system of the waiting copies once, then removes
    /// their sources; on a failed flush the sources stay. Sends the
    /// waiting files' [`Phase::End`] with `done`.
    fn flush(
        &mut self,
        tree: &mut Tree,
        env: &OpEnv,
        progress: &mut dyn FnMut(OpProgress),
        done: usize,
    ) {
        let waiting = std::mem::take(&mut self.waiting);
        self.waiting_bytes = 0;
        let mut flushed: HashMap<u64, io::Result<()>> = HashMap::new();
        for w in &waiting {
            flushed
                .entry(w.dev)
                .or_insert_with(|| (env.flush)(w.dest.parent().unwrap_or(Path::new("."))));
        }
        for w in waiting {
            let outcome = match &flushed[&w.dev] {
                Err(e) => Outcome::Failed(not_flushed(e), Some(w.dest)),
                Ok(()) => match fs::remove_file(&self.items[w.item].src) {
                    Ok(()) => Outcome::Done(Some(w.dest)),
                    Err(e) => Outcome::Failed(e, Some(w.dest)),
                },
            };
            let untag = self.settle(tree, w.item, outcome);
            self.event(progress, w.item, done, Phase::End { untag });
        }
    }

    /// Records the outcome of item `i` in the report and the tree batch;
    /// true if the file lost its tag.
    fn settle(&mut self, tree: &mut Tree, i: usize, outcome: Outcome) -> bool {
        let it = &self.items[i];
        match outcome {
            Outcome::Done(dest) => {
                self.report.done += 1;
                self.open.remove(&(it.dir, it.name.clone()));
                if let Some(id) = self.ids[i] {
                    if let Some(n) = self.pending.get_mut(&id) {
                        *n -= 1;
                        if *n == 0 {
                            self.pending.remove(&id);
                        }
                    }
                }
                if self.kind == OpKind::Copy {
                    self.batch.untag(tree, it.dir, &it.name);
                } else {
                    self.batch.remove(tree, it.dir, &it.name);
                }
                if let Some(d) = dest {
                    self.batch.add_dest(tree, &d, &self.open);
                    self.written.insert(d);
                }
                true
            }
            Outcome::Skipped => {
                self.report.skipped += 1;
                false
            }
            Outcome::Conflict(dest) => {
                self.report.conflicts.push((it.src.clone(), dest));
                false
            }
            Outcome::Failed(e, dest) => {
                self.report.failed.push((it.src.clone(), e));
                if let Some(d) = dest {
                    self.batch.add_dest(tree, &d, &self.open);
                    self.written.insert(d);
                }
                false
            }
            // Handled by the caller.
            Outcome::Copied(_) | Outcome::Cancelled => false,
        }
    }
}

/// A plan item resolved before anything changes (file refs go stale as
/// soon as the tree is updated; names do not).
struct Item {
    dir: DirId,
    name: OsString,
    src: PathBuf,
    dest_dir: PathBuf,
}

fn snapshot(tree: &Tree, plan: &OpPlan) -> Vec<Item> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in &plan.items {
        if !seen.insert((r.dir, r.idx)) {
            continue;
        }
        let name = tree.files(r.dir)[r.idx].name.clone();
        let src = tree.path(r.dir).join(&name);
        let dest_dir = dest_dir(tree, plan, r.dir);
        out.push(Item {
            dir: r.dir,
            name,
            src,
            dest_dir,
        });
    }
    out
}

/// Destination directory of the files of `dir` (validated plans only).
fn dest_dir(tree: &Tree, plan: &OpPlan, dir: DirId) -> PathBuf {
    let mut out = plan.dest.clone();
    match plan.layout {
        DestLayout::Flat => {}
        DestLayout::KeepRelative(base) => {
            out.extend(rel_below(tree, dir, base).unwrap_or_default());
        }
        DestLayout::KeepCurrent(base) => {
            // A root without a name ("/") contributes nothing.
            if let Some(name) = tree.path(base).file_name() {
                out.push(name);
            }
            out.extend(rel_below(tree, dir, base).unwrap_or_default());
        }
        DestLayout::KeepFull => {
            for c in tree.path(dir).components() {
                if let Component::Normal(n) = c {
                    out.push(n);
                }
            }
        }
    }
    out
}

/// Directory names from `base` (exclusive) down to `dir`, or `None` if
/// `dir` is not `base` or below it.
fn rel_below(tree: &Tree, dir: DirId, base: DirId) -> Option<Vec<OsString>> {
    let mut parts = Vec::new();
    let mut cur = dir;
    while cur != base {
        parts.push(tree.dir_name(cur).to_owned());
        cur = tree.parent(cur)?;
    }
    parts.reverse();
    Some(parts)
}

/// Absolute path with symlinks of the existing part resolved.
fn resolve(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut base = abs.as_path();
    let mut rest = Vec::new();
    loop {
        if let Ok(mut out) = fs::canonicalize(base) {
            for c in rest.iter().rev() {
                match c {
                    Component::ParentDir => {
                        out.pop();
                    }
                    Component::Normal(n) => out.push(n),
                    _ => {}
                }
            }
            return out;
        }
        match (base.parent(), base.components().next_back()) {
            (Some(parent), Some(last)) => {
                rest.push(last);
                base = parent;
            }
            _ => return abs,
        }
    }
}

/// Device and inode number of a file.
type FileId = (u64, u64);

/// Sources of a run that are not done yet, by [`FileId`], with a count.
type Pending = HashMap<FileId, usize>;

/// Paths and files one run must never replace.
struct Protected<'a> {
    /// Targets written by this run.
    written: &'a HashSet<PathBuf>,
    /// Sources of this run not done yet.
    pending: &'a Pending,
}

enum Outcome {
    /// Finished; the destination file if one was created.
    Done(Option<PathBuf>),
    /// Move by copy: the copy is complete under this name, the source is
    /// still there and is removed only after the flush.
    Copied(PathBuf),
    Skipped,
    /// Cancelled while the file was copied; its partial copy was removed.
    Cancelled,
    Conflict(PathBuf),
    /// Failed; a destination file that exists anyway (Move whose source
    /// could not be deleted after the copy).
    Failed(io::Error, Option<PathBuf>),
}

fn delete_one(src: &Path) -> io::Result<()> {
    if fs::symlink_metadata(src)?.is_dir() {
        return Err(io::Error::other("source is a directory"));
    }
    fs::remove_file(src)
}

fn into_itself() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "cannot copy/move file into itself",
    )
}

/// Copies or moves one file into `dest_dir`.
#[allow(clippy::too_many_arguments)]
fn transfer(
    env: &OpEnv,
    kind: OpKind,
    conflict: Conflict,
    src: &Path,
    dest_dir: &Path,
    name: &OsStr,
    protected: &Protected,
    cancel: &CancelToken,
) -> Outcome {
    let meta = match fs::symlink_metadata(src) {
        Ok(m) if m.is_dir() => {
            return Outcome::Failed(io::Error::other("source is a directory"), None)
        }
        Ok(m) => m,
        Err(e) => return Outcome::Failed(e, None),
    };
    if let Err(e) = fs::create_dir_all(dest_dir) {
        return Outcome::Failed(e, None);
    }
    let mut target = dest_dir.join(name);
    let mut replace = false;
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Outcome::Failed(e, None),
        Ok(dm) => {
            let decision = if same_file(src, &meta, &dm) {
                if kind == OpKind::Copy && conflict == Conflict::Rename {
                    Decision::Rename
                } else {
                    return Outcome::Failed(into_itself(), None);
                }
            } else {
                decide(conflict, &meta, &dm)
            };
            match decision {
                Decision::Ask => return Outcome::Conflict(target),
                Decision::Skip => return Outcome::Skipped,
                // Never replace what this run itself wrote (e.g. two
                // sources with the same name into a flat destination).
                Decision::Replace
                    if protected.written.contains(&target)
                        || protected.pending.contains_key(&(dm.dev(), dm.ino())) =>
                {
                    return Outcome::Conflict(target)
                }
                Decision::Replace if dm.is_dir() => {
                    return Outcome::Failed(io::Error::other("destination is a directory"), None)
                }
                Decision::Replace => replace = true,
                Decision::Rename => match free_seq_name(dest_dir, name) {
                    Ok(t) => target = t,
                    Err(e) => return Outcome::Failed(e, None),
                },
            }
        }
    }
    if kind == OpKind::Move && replace {
        // rename replaces the target atomically; that is wanted here.
        match (env.rename)(src, &target) {
            Ok(()) => return Outcome::Done(Some(target)),
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
            Err(e) => return Outcome::Failed(e, None),
        }
    } else if kind == OpKind::Move {
        // Without replacement: renameat2(RENAME_NOREPLACE) is atomic and
        // keeps inode, owner and xattrs. Only where it is unsupported
        // (EINVAL/ENOSYS): link + unlink, which also never replaces a
        // target that appeared after the existence check. Where hard
        // links are refused too (vfat, FUSE, protected_hardlinks): copy
        // with O_EXCL and delete below.
        let mut via_link = false;
        loop {
            let res = if via_link {
                match (env.hard_link)(src, &target) {
                    // Both names refer to the same inode; nothing can be lost.
                    Ok(()) => {
                        return match fs::remove_file(src) {
                            Ok(()) => Outcome::Done(Some(target)),
                            Err(e) => Outcome::Failed(e, Some(target)),
                        }
                    }
                    Err(e) => Err(e),
                }
            } else {
                (env.rename_noreplace)(src, &target)
            };
            match res {
                Ok(()) => return Outcome::Done(Some(target)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if conflict != Conflict::Rename {
                        return Outcome::Conflict(target);
                    }
                    match free_seq_name(dest_dir, name) {
                        Ok(t) => target = t,
                        Err(e) => return Outcome::Failed(e, None),
                    }
                }
                Err(e) if !via_link && noreplace_unsupported(&e) => via_link = true,
                Err(e) if e.kind() == io::ErrorKind::CrossesDevices => break,
                Err(e) if via_link && link_unsupported(&e) => break,
                Err(e) => return Outcome::Failed(e, None),
            }
        }
    }
    match copy_one(env, src, &meta, &target, replace, cancel) {
        Ok(()) => {}
        Err(_) if cancel.is_cancelled() => return Outcome::Cancelled,
        Err(e) if !replace && e.kind() == io::ErrorKind::AlreadyExists => {
            return Outcome::Conflict(target)
        }
        Err(e) => return Outcome::Failed(e, None),
    }
    if kind == OpKind::Move {
        // The copy is complete and its size verified; the source is
        // removed once the copy is on the disk (see `run_with`).
        return Outcome::Copied(target);
    }
    Outcome::Done(Some(target))
}

/// True if `target` (lstat metadata `dm`) is the source itself: the same
/// inode, or, for a symlink source, the file the link points to (copying
/// or moving the link there would replace its own target).
fn same_file(src: &Path, meta: &Metadata, dm: &Metadata) -> bool {
    let same = |m: &Metadata| m.dev() == dm.dev() && m.ino() == dm.ino();
    same(meta) || (meta.file_type().is_symlink() && fs::metadata(src).is_ok_and(|m| same(&m)))
}

/// Errors of `link` after which copy + delete is the right fallback.
pub(crate) fn link_unsupported(e: &io::Error) -> bool {
    const EMLINK: i32 = 31;
    matches!(
        e.kind(),
        io::ErrorKind::CrossesDevices
            | io::ErrorKind::PermissionDenied
            | io::ErrorKind::Unsupported
    ) || e.raw_os_error() == Some(EMLINK)
}

pub(crate) enum Decision {
    Ask,
    Skip,
    Replace,
    Rename,
}

pub(crate) fn decide(conflict: Conflict, src: &Metadata, dest: &Metadata) -> Decision {
    let mtime = |m: &Metadata| m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    match conflict {
        Conflict::Ask => Decision::Ask,
        Conflict::Skip => Decision::Skip,
        Conflict::Overwrite => Decision::Replace,
        Conflict::Rename => Decision::Rename,
        // The times and sizes of a link say nothing about a file: leave
        // both and report it.
        Conflict::Newer | Conflict::Diff if src.is_symlink() != dest.is_symlink() => Decision::Ask,
        Conflict::Newer if mtime(dest) < mtime(src) => Decision::Replace,
        Conflict::Newer => Decision::Skip,
        Conflict::Diff if dest.len() != src.len() || mtime(dest) != mtime(src) => Decision::Replace,
        Conflict::Diff => Decision::Skip,
    }
}

fn free_seq_name(dir: &Path, name: &OsStr) -> io::Result<PathBuf> {
    for n in RENAME_SEQ_FIRST..RENAME_SEQ_LIMIT {
        let cand = dir.join(rename_seq(name, n));
        match fs::symlink_metadata(&cand) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(cand),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
    }
    Err(io::Error::other("no free sequence name"))
}

/// Copies `src` (lstat metadata `meta`) to `target`.
///
/// The copy is written to a fresh temporary file in the destination
/// directory (`O_EXCL`, mode 0600 while it is written), gets its times and
/// permissions (the source's `& 0o777`: no setuid/setgid) and only then
/// takes the final name: with `replace` by `rename` over `target`,
/// otherwise by `renameat2(RENAME_NOREPLACE)`, which fails with
/// `AlreadyExists` if `target` appeared in the meantime (it is never
/// replaced). So an interrupted copy (error, cancel, crash) never leaves a
/// partial file under the real name. On every failure path the temporary
/// file is removed again.
///
/// The source is opened once (`O_NOFOLLOW | O_NONBLOCK`) and checked with
/// `fstat` to be the regular file that was planned (same device and inode
/// as `meta`), and the contents are copied from that descriptor: a source
/// swapped for a FIFO, device or another file is refused, never read.
pub(crate) fn copy_one(
    env: &OpEnv,
    src: &Path,
    meta: &Metadata,
    target: &Path,
    replace: bool,
    cancel: &CancelToken,
) -> io::Result<()> {
    // Checked before anything is opened: copying a FIFO blocks in open,
    // a device like /dev/zero never ends.
    let ft = meta.file_type();
    if !ft.is_file() && !ft.is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file (device, FIFO or socket); cannot copy",
        ));
    }
    let dir = target.parent().unwrap_or(Path::new("."));
    let (work, filled) = if ft.is_symlink() {
        let link = fs::read_link(src)?;
        let (work, _) = create_temp::<File>(dir, &|p| {
            std::os::unix::fs::symlink(&link, p).map(|()| None)
        })?;
        (work, Ok(()))
    } else {
        let from = open_source(src, meta)?;
        let (work, file) = create_temp(dir, &|p| {
            use std::os::unix::fs::OpenOptionsExt;
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_CLOEXEC)
                .open(p)
                .map(Some)
        })?;
        let res = match file {
            Some(f) => fill(env, &from, meta, &f, cancel),
            None => Err(io::Error::other("temporary file not opened")),
        };
        (work, res)
    };
    let res = filled.and_then(|()| commit(&work, target, replace));
    if res.is_err() {
        let _ = fs::remove_file(&work);
    }
    res
}

/// Opens the planned source once, without following symlinks and without
/// blocking on a FIFO, and checks that it is still the same regular file.
fn open_source(src: &Path, meta: &Metadata) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let from = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC)
        .open(src)?;
    let now = from.metadata()?;
    if !now.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file (device, FIFO or socket); cannot copy",
        ));
    }
    if (now.dev(), now.ino()) != (meta.dev(), meta.ino()) {
        return Err(io::Error::other("source was replaced while copying"));
    }
    Ok(from)
}

/// Gives the finished temporary file `work` its final name (see
/// [`copy_one`]).
fn commit(work: &Path, target: &Path, replace: bool) -> io::Result<()> {
    if replace {
        return fs::rename(work, target);
    }
    match crate::fsutil::rename_noreplace(work, target) {
        Err(e) if noreplace_unsupported(&e) => {
            // No RENAME_NOREPLACE here: claim the name exclusively with an
            // empty file, then rename the finished copy over that claim.
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(target)?;
            fs::rename(work, target).inspect_err(|_| {
                let _ = fs::remove_file(target);
            })
        }
        other => other,
    }
}

/// Creates a fresh temporary entry (`.tzw-copy-<pid>-<n>`) in `dir` with
/// `create`, which must fail with `AlreadyExists` for a taken name.
fn create_temp<T>(
    dir: &Path,
    create: &dyn Fn(&Path) -> io::Result<Option<T>>,
) -> io::Result<(PathBuf, Option<T>)> {
    let pid = std::process::id();
    for n in 0..RENAME_SEQ_LIMIT {
        let p = dir.join(format!(".tzw-copy-{pid}-{n}"));
        match create(&p) {
            Ok(v) => return Ok((p, v)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free temporary name"))
}

/// Copies the contents from the verified source `from` into the created
/// temporary file `f`, sets the permissions (without setuid/setgid) and
/// the timestamps (best effort) and verifies the size.
fn fill(
    env: &OpEnv,
    from: &File,
    meta: &Metadata,
    f: &File,
    cancel: &CancelToken,
) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    (env.copy_file)(from, f, cancel)?;
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    f.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o777))?;
    let mut times = FileTimes::new();
    if let Ok(m) = meta.modified() {
        times = times.set_modified(m);
    }
    if let Ok(a) = meta.accessed() {
        times = times.set_accessed(a);
    }
    // Not fatal: some filesystems cannot store timestamps.
    let _ = f.set_times(times);
    let len = f.metadata()?.len();
    if len != meta.len() {
        return Err(io::Error::other(format!(
            "copy incomplete: {len} of {} bytes",
            meta.len()
        )));
    }
    Ok(())
}

// --- Tree updates ----------------------------------------------------------

fn entry_pos(tree: &Tree, dir: DirId, name: &OsStr) -> Option<usize> {
    tree.files(dir).iter().position(|f| f.name == name)
}

pub(crate) fn untag_entry(tree: &mut Tree, dir: DirId, name: &OsStr) {
    if let Some(i) = entry_pos(tree, dir, name) {
        let side = tree.tag_side();
        tree.files_mut(dir)[i].set_tagged_on(side, false);
    }
}

/// The file list changes of one [`run_with`], collected per directory and
/// name and applied in one pass per directory at the end ([`Batch::apply`]):
/// updating the sorted lists file by file costs O(files) per file, i.e.
/// quadratic time for a directory with many files. Each change sees the
/// state left by the earlier ones, exactly as immediate updates would.
#[derive(Default)]
struct Batch {
    dirs: HashMap<DirId, BatchDir>,
}

/// Changes of one directory.
#[derive(Default)]
struct BatchDir {
    /// Position of each name in the directory's file list before the run
    /// (built on the first change).
    index: HashMap<OsString, usize>,
    /// New state of every touched name: `None` = removed.
    changed: HashMap<OsString, Option<FileEntry>>,
}

impl Batch {
    /// The current state of entry `name` of `dir` (with the changes so far).
    fn current(&mut self, tree: &Tree, dir: DirId, name: &OsStr) -> &mut Option<FileEntry> {
        let d = self.dirs.entry(dir).or_insert_with(|| BatchDir {
            index: tree
                .files(dir)
                .iter()
                .enumerate()
                .map(|(i, f)| (f.name.clone(), i))
                .collect(),
            changed: HashMap::new(),
        });
        let index = &d.index;
        d.changed
            .entry(name.to_owned())
            .or_insert_with(|| index.get(name).map(|&i| tree.files(dir)[i].clone()))
    }

    /// Like [`untag_entry`].
    fn untag(&mut self, tree: &Tree, dir: DirId, name: &OsStr) {
        let side = tree.tag_side();
        if let Some(e) = self.current(tree, dir, name) {
            e.set_tagged_on(side, false);
        }
    }

    /// Removes the entry `name` of `dir`.
    fn remove(&mut self, tree: &Tree, dir: DirId, name: &OsStr) {
        *self.current(tree, dir, name) = None;
    }

    /// Like [`add_dest_entry`]; directories are added to the tree at once.
    fn add_dest(&mut self, tree: &mut Tree, path: &Path, open: &HashSet<(DirId, OsString)>) {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        let Some(dir) = locate_dir(tree, parent) else {
            return;
        };
        if !tree.is_logged(dir) {
            return;
        }
        let Ok(meta) = fs::symlink_metadata(path) else {
            return;
        };
        let mut entry = dest_entry(name, &meta);
        let pending = open.contains(&(dir, name.to_owned()));
        let side = tree.tag_side();
        let cur = self.current(tree, dir, name);
        if let Some(old) = cur.as_ref() {
            entry.set_tagged_on(side, pending && old.tagged_on(side));
        }
        *cur = Some(entry);
    }

    /// Applies all changes: per directory one filter pass, the new entries
    /// appended and one sort (the list is sorted by name again).
    fn apply(self, tree: &mut Tree) {
        for (dir, d) in self.dirs {
            let files = tree.files_mut(dir);
            let mut out: Vec<FileEntry> = std::mem::take(files)
                .into_iter()
                .filter(|f| !d.changed.contains_key(&f.name))
                .collect();
            out.extend(d.changed.into_values().flatten());
            out.sort_by(|a, b| a.name.cmp(&b.name));
            *files = out;
        }
    }
}

fn dest_entry(name: &OsStr, meta: &Metadata) -> FileEntry {
    FileEntry {
        name: name.to_owned(),
        size: meta.len(),
        mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        mode: meta.mode(),
        tags: 0,
    }
}

/// Adds (or refreshes) the entry of a newly written destination file if
/// its directory belongs to the tree. Directories created below a known
/// directory are added as children.
pub(crate) fn add_dest_entry(tree: &mut Tree, path: &Path, open: &HashSet<(DirId, OsString)>) {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let Some(dir) = locate_dir(tree, parent) else {
        return;
    };
    // Never list an unlogged directory partially.
    if !tree.is_logged(dir) {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    let mut entry = dest_entry(name, &meta);
    let pending = open.contains(&(dir, name.to_owned()));
    let side = tree.tag_side();
    let files = tree.files_mut(dir);
    match files.binary_search_by(|f| f.name.as_os_str().cmp(name)) {
        Ok(i) => {
            // A source still to be handled (or failed) keeps its tag on the
            // side in effect. The new content is another file: the other
            // Split Screen side's tag does not pass to it.
            entry.set_tagged_on(side, pending && files[i].tagged_on(side));
            files[i] = entry;
        }
        Err(i) => files.insert(i, entry),
    }
}

/// The tree directory for `path`, adding missing trailing components below
/// the nearest known ancestor. `None` if no ancestor is in the tree.
pub(crate) fn locate_dir(tree: &mut Tree, path: &Path) -> Option<DirId> {
    let mut missing = Vec::new();
    let mut cur = path;
    let mut dir = loop {
        if let Some(d) = tree.find_dir(cur) {
            break d;
        }
        missing.push(cur.file_name()?.to_owned());
        cur = cur.parent()?;
    };
    // Below an unlogged directory nothing is listed, not even new ones.
    if !missing.is_empty() && !tree.is_logged(dir) {
        return None;
    }
    for name in missing.iter().rev() {
        dir = tree.add_child(dir, name);
    }
    Some(dir)
}
