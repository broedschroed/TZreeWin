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
//!   source, the copy was flushed to the disk (see [`run_with`]) and the
//!   source is still the file that was copied; otherwise the source is
//!   kept. Plain Copy does not flush.
//! - Only regular files and symlinks are copied; FIFOs, devices and sockets
//!   are refused before anything is opened (a same-filesystem Move of them
//!   is allowed). The source is opened once without following symlinks or
//!   blocking and must still be the planned regular file (device and
//!   inode); the contents are copied from that descriptor.
//! - Cancel is checked between files and between 8 MiB chunks of a file; a
//!   file interrupted by it is removed again and keeps its tag.
//! - Each source is reached from the top of its drive without following a
//!   link below it, each destination directory below the chosen
//!   destination likewise (see `crate::listed`). Move and Delete refuse a
//!   file that is not the listed one any more (replaced or rewritten:
//!   other device, inode, type, size or modification time) as "changed
//!   since it was logged"; Copy takes the file as it is now.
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
use std::fs::{self, File, FileTimes, Metadata};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

pub use crate::durable::FsInfo;
use crate::durable::{self, Copy, FileId, Stamp};
use crate::listed::{Anchor, DestDirs, Dirs};
use crate::tree::{CancelToken, DirId, FileEntry, Tree};
use crate::view::FileRef;
use tzw_sys::noreplace::noreplace_unsupported;
/// An entry of an opened directory, as [`OpEnv`]'s functions get it.
pub use tzw_sys::Loc;
use tzw_sys::{Dir, Stat};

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
    /// The name each item gets in its destination directory (Copy and
    /// Move only). Empty: every file keeps its name. Otherwise one name
    /// per entry of `items`; for an item listed twice the first entry
    /// counts. [`validate`] refuses names that are not plain file names
    /// and two files that would get the same path. With names, a chain in
    /// one directory (`a`→`b`, `b`→`c`) depends on the order: a source that
    /// has not had its turn is never replaced (conflict), one that has been
    /// handled can be.
    pub target_names: Vec<OsString>,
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
    /// A Move writes the copies made so far to the disk before it removes
    /// their sources; `path` is the destination directory. Shown as a
    /// status only, it is not a file event.
    Flushing,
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
    /// A target path (with new names) is the path of its own source.
    TargetIsSource(PathBuf),
    /// The destination exists but is not a directory.
    DestNotDir,
    /// A file reference does not exist in the tree (stale).
    BadItem(FileRef),
    /// With `KeepRelative`/`KeepCurrent`, a file is not below the base
    /// directory (or the base does not exist).
    OutsideBase(PathBuf),
    /// A target name that is empty, `.`, `..` or holds `/` or NUL.
    BadTargetName(OsString),
    /// Two files would get the same path in the destination.
    DuplicateTarget(PathBuf),
    /// `target_names` is neither empty nor one name per item.
    TargetNames,
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpError::DestInsideSource => write!(f, "destination is inside the source"),
            OpError::TargetIsSource(p) => {
                write!(f, "{} is its own target", p.display())
            }
            OpError::DestNotDir => write!(f, "destination is not a directory"),
            OpError::BadItem(r) => write!(f, "no such file entry {r:?}"),
            OpError::OutsideBase(p) => {
                write!(f, "{} is not below the current directory", p.display())
            }
            OpError::BadTargetName(n) => write!(f, "bad target name {}", n.to_string_lossy()),
            OpError::DuplicateTarget(p) => {
                write!(f, "two files would get the same name ({})", p.display())
            }
            OpError::TargetNames => write!(f, "target names do not match the files"),
        }
    }
}

impl std::error::Error for OpError {}

/// Filesystem primitives used by [`run_with`], replaceable in tests. The
/// files are entries of opened directories ([`Loc`]).
#[derive(Debug, Clone, Copy)]
pub struct OpEnv {
    /// Renames a file (`renameat`, [`Loc::rename_to`]). Errors with `EXDEV`
    /// make Move fall back to copy and delete.
    pub rename: fn(&Loc, &Loc) -> io::Result<()>,
    /// Copies the contents of the opened source `from` into the already
    /// created, empty file `to` (`std::io::copy` in chunks, which uses
    /// `copy_file_range` where it can). Stops with an `Interrupted` error
    /// between chunks once `cancel` is set.
    pub copy_file: fn(&File, &File, &CancelToken) -> io::Result<u64>,
    /// Creates a hard link (`linkat`, [`Loc::hard_link_to`]). Used by Move
    /// without replacement because it never replaces an existing target.
    pub hard_link: fn(&Loc, &Loc) -> io::Result<()>,
    /// Renames without ever replacing the target (`renameat2` with
    /// `RENAME_NOREPLACE`): fails with `AlreadyExists` if it exists.
    pub rename_noreplace: fn(&Loc, &Loc) -> io::Result<()>,
    /// Device and type of the file system of an open destination
    /// directory: decides between one flush per batch and one per file.
    pub fs_info: fn(&File) -> io::Result<FsInfo>,
    /// `syncfs` on an open directory: flushes a batch of copies on one
    /// file system before their sources are removed.
    pub syncfs: fn(&File) -> io::Result<()>,
    /// `fsync` of an open file or directory: flushes one copy and its
    /// directory entry (FUSE, or a copying Move on one file system).
    pub fsync: fn(&File) -> io::Result<()>,
    /// At most this many files and bytes of a Move by copy wait for one
    /// batch flush ([`FLUSH_FILES`], [`FLUSH_BYTES`]).
    pub flush_after: (usize, u64),
    /// True if the file system holding a file (its directory's) makes
    /// inode numbers up (vfat, exFAT, CIFS, FUSE): there a file whose inode
    /// number changed still counts as the listed (or copied) one if its
    /// type, size and modification time are the same.
    pub synthetic_inodes: fn(&Loc) -> bool,
    /// Gives a finished copy its final name without replacing anything
    /// (`renameat2` with `RENAME_NOREPLACE`, as `rename_noreplace`, which
    /// Move uses for the file itself). Where that is unsupported, the
    /// name is claimed with an empty file first.
    pub commit_noreplace: fn(&Loc, &Loc) -> io::Result<()>,
}

fn real_hard_link(from: &Loc, to: &Loc) -> io::Result<()> {
    from.hard_link_to(to)
}

fn real_rename(from: &Loc, to: &Loc) -> io::Result<()> {
    from.rename_to(to)
}

fn real_rename_noreplace(from: &Loc, to: &Loc) -> io::Result<()> {
    from.rename_noreplace_to(to)
}

fn real_synthetic_inodes(at: &Loc) -> bool {
    at.synthetic_inodes()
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
            rename_noreplace: real_rename_noreplace,
            fs_info: crate::durable::real_fs_info,
            syncfs: crate::durable::real_syncfs,
            fsync: crate::durable::real_fsync,
            flush_after: (FLUSH_FILES, FLUSH_BYTES),
            synthetic_inodes: real_synthetic_inodes,
            commit_noreplace: real_rename_noreplace,
        }
    }
}

/// Checks a plan before running it. Changes nothing.
///
/// A flat copy into a subdirectory of a source directory is fine (the item
/// list is fixed). Structure-preserving layouts reject a destination equal
/// to or inside the source branch (the base directory, or each file's
/// directory for `KeepFull`), unless the files get new names: then only a
/// target that is its own source is refused.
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
    let mut inside = false;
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
            inside = dest.starts_with(resolve(&tree.path(base)));
        }
        DestLayout::KeepFull => {
            inside = (plan.items.iter()).any(|r| dest.starts_with(resolve(&tree.path(r.dir))));
        }
    }
    if inside && plan.target_names.is_empty() {
        return Err(OpError::DestInsideSource);
    }
    check_target_names(tree, plan)?;
    if inside {
        let mut seen = HashSet::new();
        for (r, name) in plan.items.iter().zip(&plan.target_names) {
            if !seen.insert((r.dir, r.idx)) {
                continue;
            }
            let mut dir = plan.dest.clone();
            dir.extend(dest_rel(tree, plan, r.dir));
            let src = resolve(&tree.path(r.dir)).join(&tree.files(r.dir)[r.idx].name);
            if resolve(&dir).join(name) == src {
                return Err(OpError::TargetIsSource(src));
            }
        }
    }
    Ok(())
}

/// True for a name that is one plain path component.
fn plain_name(n: &OsStr) -> bool {
    let b = n.as_bytes();
    !b.is_empty() && b != b"." && b != b".." && !b.contains(&b'/') && !b.contains(&0)
}

/// Checks `target_names`: right count, plain names, and no two files with
/// the same final path (destination + layout directories + name).
fn check_target_names(tree: &Tree, plan: &OpPlan) -> Result<(), OpError> {
    if plan.target_names.is_empty() {
        return Ok(());
    }
    if plan.target_names.len() != plan.items.len() {
        return Err(OpError::TargetNames);
    }
    if let Some(n) = plan.target_names.iter().find(|n| !plain_name(n)) {
        return Err(OpError::BadTargetName(n.clone()));
    }
    let mut items = HashSet::new();
    let mut finals = HashSet::new();
    for (r, name) in plan.items.iter().zip(&plan.target_names) {
        if !items.insert((r.dir, r.idx)) {
            continue;
        }
        let mut path = plan.dest.clone();
        path.extend(dest_rel(tree, plan, r.dir));
        path.push(name);
        if !finals.insert(path.clone()) {
            return Err(OpError::DuplicateTarget(path));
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
/// A Move that has to copy removes the source only after its copy is on
/// the disk, and only while the source is still the file that was copied.
/// To another (not FUSE) file system the copied files wait: every
/// [`OpEnv::flush_after`] files or bytes, and at the end of the run (also
/// when cancelled), each destination file system is flushed once with
/// `syncfs` (announced by [`Phase::Flushing`]) and then the sources are
/// removed; their [`Phase::End`] comes after the flush. On a FUSE
/// destination, which `syncfs` does not reach, and on the source's own
/// file system (where waiting sources would need extra free space) each
/// copy is flushed with `fsync` and its source removed at once. A failed
/// flush fails the file and keeps the source (see [`crate::durable`]).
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
    let mut srcs = Dirs::default();
    let ids: Vec<Option<FileId>> = items
        .iter()
        .map(|it| {
            let dir = srcs.get(tree, it.dir).ok()?;
            dir.at(&it.name).symlink_metadata().ok().map(|m| m.ident())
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
        dests: Dests::default(),
        srcs,
        dest_dirs: DestDirs::default(),
        dest: plan.dest.clone(),
        waiting: Vec::new(),
        waiting_bytes: 0,
        items,
        ids,
    };
    let (max_files, max_bytes) = env.flush_after;
    // Files handled so far, as reported in `OpProgress::done`.
    let mut reached = 0;
    for i in 0..st.items.len() {
        if cancel.is_cancelled() {
            break;
        }
        st.event(progress, &st.items[i].src, i, Phase::Start);
        let it = &st.items[i];
        let outcome = match st.srcs.get(tree, it.dir) {
            Err(e) => Outcome::Failed(e, None),
            Ok(dir) => {
                let src = dir.at(&it.name);
                match plan.kind {
                    OpKind::Delete => match delete_one(&src, &it.stamp, env.synthetic_inodes) {
                        Ok(()) => Outcome::Done(None),
                        Err(e) => Outcome::Failed(e, None),
                    },
                    OpKind::Copy | OpKind::Move => transfer(
                        env,
                        plan.kind,
                        plan.conflict,
                        Source {
                            at: src,
                            listed: (plan.kind == OpKind::Move).then_some(&it.stamp),
                        },
                        Dest {
                            root: &plan.dest,
                            rel: &it.rel,
                            shown: &it.dest_dir,
                            dirs: &mut st.dest_dirs,
                            flushing: &mut |dir: &Path| {
                                progress(OpProgress {
                                    done: i,
                                    total: st.total,
                                    path: dir.to_path_buf(),
                                    phase: Phase::Flushing,
                                })
                            },
                        },
                        &it.dest_name,
                        &Protected {
                            written: &st.written,
                            pending: &st.pending,
                        },
                        &mut st.dests,
                        cancel,
                    ),
                }
            }
        };
        let outcome = outcome.shown_in(&st.items[i].dest_dir);
        match outcome {
            // Interrupted by the user: nothing was written, the file
            // keeps its tag and counts nowhere.
            Outcome::Cancelled => {
                st.event(progress, &st.items[i].src, i, Phase::End { untag: false });
                break;
            }
            Outcome::Copied(copy) => {
                reached = i + 1;
                st.written.insert(copy.dest.clone());
                st.waiting_bytes += copy.stamp.size();
                st.waiting.push((i, copy));
                if st.waiting.len() >= max_files || st.waiting_bytes >= max_bytes {
                    st.flush(tree, env, progress, reached);
                }
            }
            outcome => {
                reached = i + 1;
                let untag = st.settle(tree, i, outcome);
                st.event(progress, &st.items[i].src, reached, Phase::End { untag });
            }
        }
    }
    st.flush(tree, env, progress, reached);
    st.batch.apply(tree);
    st.report
}

/// Default of the most copied files of a Move that wait for one flush.
pub const FLUSH_FILES: usize = 1000;

/// Default of the most bytes of copied files of a Move that wait for one
/// flush.
pub const FLUSH_BYTES: u64 = 256 << 20;

/// A complete copy of a Move whose source waits for the flush.
struct Waiting {
    /// The copy, as shown.
    dest: PathBuf,
    /// Device of the copy's directory: one flush per file system.
    dev: u64,
    stamp: Stamp,
    /// The copy itself.
    id: FileId,
    /// The copy replaced an existing file.
    replace: bool,
}

/// The destination directories of a run, each opened before the first
/// copy into it (so a flush sees every write-back error since), and one
/// open directory per device for its batch flush.
#[derive(Default)]
struct Dests {
    info: HashMap<PathBuf, FsInfo>,
    by_dev: HashMap<u64, (PathBuf, File)>,
}

impl Dests {
    /// The file system of the destination directory `shown`, open as `dir`.
    fn get(&mut self, env: &OpEnv, shown: &Path, dir: &Dir) -> io::Result<FsInfo> {
        if let Some(info) = self.info.get(shown) {
            return Ok(*info);
        }
        let d = dir.open_for_sync()?;
        let info = (env.fs_info)(&d)?;
        self.by_dev
            .entry(info.dev)
            .or_insert_with(|| (shown.to_path_buf(), d));
        self.info.insert(shown.to_path_buf(), info);
        Ok(info)
    }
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
    dests: Dests,
    /// The source directories, opened without following links.
    srcs: Dirs,
    /// The destination directories, likewise below the destination.
    dest_dirs: DestDirs,
    /// The destination the user chose.
    dest: PathBuf,
    /// Moves by copy (item index) whose sources go after the next flush.
    waiting: Vec<(usize, Waiting)>,
    waiting_bytes: u64,
}

impl RunState {
    fn event(&self, progress: &mut dyn FnMut(OpProgress), path: &Path, done: usize, phase: Phase) {
        progress(OpProgress {
            done,
            total: self.total,
            path: path.to_path_buf(),
            phase,
        })
    }

    /// Flushes each file system of the waiting copies once, then removes
    /// their sources (each only if unchanged); on a failed flush the
    /// sources stay. Sends the waiting files' [`Phase::End`] with `done`.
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
        for (_, w) in &waiting {
            if flushed.contains_key(&w.dev) {
                continue;
            }
            let res = match self.dests.by_dev.get(&w.dev) {
                Some((dir, fd)) => {
                    self.event(progress, dir, done, Phase::Flushing);
                    (env.syncfs)(fd)
                }
                None => Err(io::Error::other("destination not open")),
            };
            flushed.insert(w.dev, res);
        }
        for (i, w) in waiting {
            let res = match &flushed[&w.dev] {
                Ok(()) => Ok(()),
                Err(e) => Err(io::Error::new(e.kind(), e.to_string())),
            };
            let it = &self.items[i];
            let shown = w.dest.clone();
            let name = shown.file_name().unwrap_or_default();
            // The copy is reached as it was made; should its directory not
            // open again, by its path (it is removed only while it is the
            // copy).
            let dest_dir = self.dest_dirs.get(&self.dest, &it.rel);
            let copy = match &dest_dir {
                Ok(d) => d.at(name),
                Err(_) => Loc::path(&shown),
            };
            let outcome = match self.srcs.get(tree, it.dir) {
                Ok(d) => finish_move(
                    env,
                    &d.at(&it.name),
                    &copy,
                    w.dest,
                    w.replace,
                    &w.stamp,
                    w.id,
                    res,
                ),
                Err(e) if res.is_ok() => Outcome::Failed(e, Some(w.dest)),
                Err(_) => finish_move(
                    env,
                    &Loc::path(Path::new("")),
                    &copy,
                    w.dest,
                    w.replace,
                    &w.stamp,
                    w.id,
                    res,
                ),
            };
            let untag = self.settle(tree, i, outcome);
            self.event(progress, &self.items[i].src, done, Phase::End { untag });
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

/// The end of a Move by copy once its flush is done (`flushed`): the
/// source is removed if it is unchanged, else kept; after a failed flush
/// it is kept and a copy that replaced nothing is removed. `dest` is the
/// copy, `shown` its path in the outcome.
#[allow(clippy::too_many_arguments)]
fn finish_move(
    env: &OpEnv,
    src: &Loc,
    dest: &Loc,
    shown: PathBuf,
    replace: bool,
    stamp: &Stamp,
    id: FileId,
    flushed: io::Result<()>,
) -> Outcome {
    if let Err(e) = flushed {
        let (e, kept) = durable::unflushed(&e, dest, id, replace);
        return Outcome::Failed(e, kept.then_some(shown));
    }
    match durable::remove_if_unchanged(src, stamp, &|| (env.synthetic_inodes)(src)) {
        Ok(()) => Outcome::Done(Some(shown)),
        Err(e) => Outcome::Failed(e, Some(shown)),
    }
}

/// A plan item resolved before anything changes (file refs go stale as
/// soon as the tree is updated; names do not).
struct Item {
    dir: DirId,
    name: OsString,
    /// The name in the destination directory (`name` unless renamed).
    dest_name: OsString,
    /// The source as shown.
    src: PathBuf,
    /// The file as listed.
    stamp: Stamp,
    /// The destination directory as shown.
    dest_dir: PathBuf,
    /// The destination directory below the destination.
    rel: Vec<OsString>,
}

fn snapshot(tree: &Tree, plan: &OpPlan) -> Vec<Item> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (i, r) in plan.items.iter().enumerate() {
        if !seen.insert((r.dir, r.idx)) {
            continue;
        }
        let entry = &tree.files(r.dir)[r.idx];
        let name = entry.name.clone();
        let dest_name = match plan.target_names.get(i) {
            Some(n) if plan.kind != OpKind::Delete => n.clone(),
            _ => name.clone(),
        };
        let src = tree.path(r.dir).join(&name);
        let rel = dest_rel(tree, plan, r.dir);
        let mut dest_dir = plan.dest.clone();
        dest_dir.extend(&rel);
        out.push(Item {
            dir: r.dir,
            name,
            dest_name,
            src,
            stamp: Stamp::listed(entry),
            dest_dir,
            rel,
        });
    }
    out
}

/// Destination directory of the files of `dir` below the destination
/// (validated plans only).
fn dest_rel(tree: &Tree, plan: &OpPlan, dir: DirId) -> Vec<OsString> {
    let mut out = Vec::new();
    match plan.layout {
        DestLayout::Flat => {}
        DestLayout::KeepRelative(base) => {
            out.extend(rel_below(tree, dir, base).unwrap_or_default());
        }
        DestLayout::KeepCurrent(base) => {
            // A root without a name ("/") contributes nothing.
            if let Some(name) = tree.path(base).file_name() {
                out.push(name.to_owned());
            }
            out.extend(rel_below(tree, dir, base).unwrap_or_default());
        }
        DestLayout::KeepFull => {
            for c in tree.path(dir).components() {
                if let Component::Normal(n) = c {
                    out.push(n.to_owned());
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
    /// Move by copy to another file system: the copy is complete, the
    /// source is still there and is removed only after the batch flush.
    Copied(Waiting),
    Skipped,
    /// Cancelled while the file was copied; its partial copy was removed.
    Cancelled,
    Conflict(PathBuf),
    /// Failed; a destination file that exists anyway (Move whose source
    /// was kept after the copy).
    Failed(io::Error, Option<PathBuf>),
}

impl Outcome {
    /// The outcome with the destination files named in the directory
    /// `dir` as shown (instead of the opened directory).
    fn shown_in(self, dir: &Path) -> Outcome {
        let f = |p: PathBuf| match p.file_name() {
            Some(n) => dir.join(n),
            None => p,
        };
        match self {
            Outcome::Done(p) => Outcome::Done(p.map(f)),
            Outcome::Conflict(p) => Outcome::Conflict(f(p)),
            Outcome::Failed(e, p) => Outcome::Failed(e, p.map(f)),
            Outcome::Copied(mut w) => {
                w.dest = f(w.dest);
                Outcome::Copied(w)
            }
            o @ (Outcome::Skipped | Outcome::Cancelled) => o,
        }
    }
}

/// The source of [`transfer`]: the file in its opened directory and, for
/// a Move, the file as listed (a Copy takes the file as it is now).
struct Source<'a> {
    at: Loc<'a>,
    listed: Option<&'a Stamp>,
}

/// The destination directory of [`transfer`]: `rel` below `root`, shown
/// as `shown`.
struct Dest<'a> {
    root: &'a Path,
    rel: &'a [OsString],
    shown: &'a Path,
    dirs: &'a mut DestDirs,
    /// Announces a flush of one copy ([`Phase::Flushing`] of the shown
    /// directory).
    flushing: &'a mut dyn FnMut(&Path),
}

/// Deletes `src` (in its opened directory) while it is the file `listed`.
fn delete_one(src: &Loc, listed: &Stamp, synthetic: fn(&Loc) -> bool) -> io::Result<()> {
    let meta = src.symlink_metadata()?;
    listed.check_listed(&meta, &|| synthetic(src))?;
    if meta.is_dir() {
        return Err(io::Error::other("source is a directory"));
    }
    src.unlink()
}

fn into_itself() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "cannot copy/move file into itself",
    )
}

/// Copies or moves one file into the destination directory. The paths of
/// the outcome are bare names (see [`Outcome::shown_in`]).
#[allow(clippy::too_many_arguments)]
fn transfer(
    env: &OpEnv,
    kind: OpKind,
    conflict: Conflict,
    source: Source,
    dest: Dest,
    name: &OsStr,
    protected: &Protected,
    dests: &mut Dests,
    cancel: &CancelToken,
) -> Outcome {
    let src = source.at;
    let meta = match src.symlink_metadata() {
        Ok(m) => m,
        Err(e) => return Outcome::Failed(e, None),
    };
    let synthetic = || (env.synthetic_inodes)(&src);
    if let Some(Err(e)) = source.listed.map(|l| l.check_listed(&meta, &synthetic)) {
        return Outcome::Failed(e, None);
    }
    if meta.is_dir() {
        return Outcome::Failed(io::Error::other("source is a directory"), None);
    }
    let dest_dir: &Anchor = match dest.dirs.get(dest.root, dest.rel) {
        Ok(d) => d,
        Err(e) => return Outcome::Failed(e, None),
    };
    // The name the file gets in the destination directory.
    let mut target: OsString = name.to_owned();
    let mut replace = false;
    match dest_dir.at(&target).symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Outcome::Failed(e, None),
        Ok(dm) => {
            let decision = if same_file(&src, &meta, &dm) {
                if kind == OpKind::Copy && conflict == Conflict::Rename {
                    Decision::Rename
                } else {
                    return Outcome::Failed(into_itself(), None);
                }
            } else {
                decide(conflict, &meta, &dm)
            };
            match decision {
                Decision::Ask => return Outcome::Conflict(target.into()),
                Decision::Skip => return Outcome::Skipped,
                // Never replace what this run itself wrote (e.g. two
                // sources with the same name into a flat destination).
                Decision::Replace
                    if protected.written.contains(&dest.shown.join(name))
                        || protected.pending.contains_key(&dm.ident()) =>
                {
                    return Outcome::Conflict(target.into())
                }
                Decision::Replace if dm.is_dir() => {
                    return Outcome::Failed(io::Error::other("destination is a directory"), None)
                }
                Decision::Replace => replace = true,
                Decision::Rename => match free_seq_name(dest_dir.dir(), name) {
                    Ok(t) => target = t,
                    Err(e) => return Outcome::Failed(e, None),
                },
            }
        }
    }
    if kind == OpKind::Move && replace {
        // rename replaces the target atomically; that is wanted here.
        match (env.rename)(&src, &dest_dir.at(&target)) {
            Ok(()) => return Outcome::Done(Some(target.into())),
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
            let to = dest_dir.at(&target);
            let res = if via_link {
                match (env.hard_link)(&src, &to) {
                    // Both names refer to the same inode; nothing can be lost.
                    Ok(()) => {
                        return match durable::remove_if_is(&src, meta.ident()) {
                            Ok(()) => Outcome::Done(Some(target.into())),
                            Err(e) => Outcome::Failed(e, Some(target.into())),
                        }
                    }
                    Err(e) => Err(e),
                }
            } else {
                (env.rename_noreplace)(&src, &to)
            };
            match res {
                Ok(()) => return Outcome::Done(Some(target.into())),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if conflict != Conflict::Rename {
                        return Outcome::Conflict(target.into());
                    }
                    match free_seq_name(dest_dir.dir(), name) {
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
    // A Move opens the destination directory before the copy: its flush
    // then sees every write-back error of the copy.
    let fs_info = match kind {
        OpKind::Move => match dests.get(env, dest.shown, dest_dir.dir()) {
            Ok(info) => Some(info),
            Err(e) => return Outcome::Failed(e, None),
        },
        _ => None,
    };
    let to = dest_dir.at(&target);
    let copy = match copy_one(env, &src, &meta, &to, replace, cancel) {
        Ok(c) => c,
        Err(_) if cancel.is_cancelled() => return Outcome::Cancelled,
        Err(e) if !replace && e.kind() == io::ErrorKind::AlreadyExists => {
            return Outcome::Conflict(target.into())
        }
        Err(e) => return Outcome::Failed(e, None),
    };
    let Some(info) = fs_info else {
        return Outcome::Done(Some(target.into()));
    };
    // The copy is complete and its size verified; the source goes once
    // the copy is on the disk (see `run_with`).
    if info.fuse || info.dev == meta.dev {
        (dest.flushing)(dest.shown);
        let flushed = dest_dir
            .dir()
            .open_for_sync()
            .and_then(|d| durable::flush_one(env, copy.file.as_ref(), &d, info.fuse));
        return finish_move(
            env,
            &src,
            &to,
            PathBuf::from(&target),
            replace,
            &copy.stamp,
            copy.id,
            flushed,
        );
    }
    Outcome::Copied(Waiting {
        dest: target.into(),
        dev: info.dev,
        stamp: copy.stamp,
        id: copy.id,
        replace,
    })
}

/// True if `target` (lstat status `dm`) is the source itself: the same
/// inode, or, for a symlink source, the file the link points to (copying
/// or moving the link there would replace its own target).
fn same_file(src: &Loc, meta: &Stat, dm: &Stat) -> bool {
    let same = |m: &Stat| m.ident() == dm.ident();
    same(meta) || (meta.is_symlink() && src.stat_follow().is_ok_and(|m| same(&m)))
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

pub(crate) fn decide(conflict: Conflict, src: &Stat, dest: &Stat) -> Decision {
    let mtime = |m: &Stat| m.modified_exact();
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
        Conflict::Diff if dest.size != src.size || mtime(dest) != mtime(src) => Decision::Replace,
        Conflict::Diff => Decision::Skip,
    }
}

fn free_seq_name(dir: &Dir, name: &OsStr) -> io::Result<OsString> {
    for n in RENAME_SEQ_FIRST..RENAME_SEQ_LIMIT {
        let cand = rename_seq(name, n);
        match dir.at(&cand).symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(cand),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
    }
    Err(io::Error::other("no free sequence name"))
}

/// Copies `src` (lstat status `meta`) to `target` (both entries of opened
/// directories).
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
///
/// Returns the source's [`Stamp`] as it was opened (a later change shows
/// in it), the copy's identity and, for a regular file, the open copy.
pub(crate) fn copy_one(
    env: &OpEnv,
    src: &Loc,
    meta: &Stat,
    target: &Loc,
    replace: bool,
    cancel: &CancelToken,
) -> io::Result<Copy> {
    // Checked before anything is opened: copying a FIFO blocks in open,
    // a device like /dev/zero never ends.
    if !meta.is_file() && !meta.is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file (device, FIFO or socket); cannot copy",
        ));
    }
    let (work, filled) = if meta.is_symlink() {
        let link = src.read_link()?;
        let (work, _) = create_temp::<File>(target, &|p| p.symlink(&link).map(|()| None))?;
        let made = target
            .sibling(&work)
            .and_then(|w| w.symlink_metadata())
            .map(|m| Copy {
                stamp: Stamp::of(meta),
                id: m.ident(),
                file: None,
            });
        (work, made)
    } else {
        let (from, opened) = open_source(src, meta)?;
        let (work, file) = create_temp(target, &|p| p.create_new(0o600).map(Some))?;
        let res = match file {
            Some(f) => fill(env, &from, meta, &f, cancel).and_then(|()| {
                let m = f.metadata()?;
                Ok(Copy {
                    stamp: Stamp::of(&Stat::from(&opened)),
                    id: (m.dev(), m.ino()),
                    file: Some(f),
                })
            }),
            None => Err(io::Error::other("temporary file not opened")),
        };
        (work, res)
    };
    // Cannot fail: `create_temp` made the entry beside `target`.
    let work = target.sibling(&work)?;
    let res = filled.and_then(|c| commit(env, &work, target, replace).map(|()| c));
    if res.is_err() {
        let _ = work.unlink();
    }
    res
}

/// Opens the planned source once, without following symlinks and without
/// blocking on a FIFO, and checks that it is still the same regular file.
/// Returns it with its metadata as opened.
fn open_source(src: &Loc, meta: &Stat) -> io::Result<(File, Metadata)> {
    let from = src.open_read_nofollow_nonblock()?;
    let now = from.metadata()?;
    if !now.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file (device, FIFO or socket); cannot copy",
        ));
    }
    if (now.dev(), now.ino()) != meta.ident() {
        return Err(io::Error::other("source was replaced while copying"));
    }
    Ok((from, now))
}

/// Gives the finished temporary file `work` its final name (see
/// [`copy_one`]).
fn commit(env: &OpEnv, work: &Loc, target: &Loc, replace: bool) -> io::Result<()> {
    if replace {
        return work.rename_to(target);
    }
    match (env.commit_noreplace)(work, target) {
        Err(e) if noreplace_unsupported(&e) => {
            // No RENAME_NOREPLACE here: claim the name exclusively with an
            // empty file, then rename the finished copy over that claim.
            target.create_new(0o666)?;
            work.rename_to(target).inspect_err(|_| {
                let _ = target.unlink();
            })
        }
        other => other,
    }
}

/// Creates a fresh temporary entry (`.tzw-copy-<pid>-<n>`) in the directory
/// of `beside` with `create`, which must fail with `AlreadyExists` for a
/// taken name. Returns its name.
fn create_temp<T>(
    beside: &Loc,
    create: &dyn Fn(&Loc) -> io::Result<Option<T>>,
) -> io::Result<(OsString, Option<T>)> {
    let pid = std::process::id();
    for n in 0..RENAME_SEQ_LIMIT {
        let name = OsString::from(format!(".tzw-copy-{pid}-{n}"));
        match create(&beside.sibling(&name)?) {
            Ok(v) => return Ok((name, v)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free temporary name"))
}

/// Copies the contents from the verified source `from` into the created
/// temporary file `f`, sets the permissions (without setuid/setgid) and
/// the timestamps (best effort) and verifies the size.
fn fill(env: &OpEnv, from: &File, meta: &Stat, f: &File, cancel: &CancelToken) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    (env.copy_file)(from, f, cancel)?;
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    f.set_permissions(fs::Permissions::from_mode(meta.mode & 0o777))?;
    let times = FileTimes::new()
        .set_modified(meta.modified_exact())
        .set_accessed(meta.accessed_exact());
    // Not fatal: some filesystems cannot store timestamps.
    let _ = f.set_times(times);
    let len = f.metadata()?.len();
    if len != meta.size {
        return Err(io::Error::other(format!(
            "copy incomplete: {len} of {} bytes",
            meta.size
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
        id: (meta.dev(), meta.ino()),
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
