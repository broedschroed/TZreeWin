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
//! - Nothing is overwritten unless the [`Conflict`] policy says so. A
//!   replaced file is written to a temporary file in the destination
//!   directory first and renamed over the old one only after the copy
//!   succeeded, so a failed copy never destroys the existing file. Without
//!   replacement the destination is created with `O_EXCL` and never
//!   clobbers.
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
//!   without hard link support it copies (`O_EXCL`) and deletes the source
//!   only after the copy fully succeeded and the copied size matches the
//!   source.
//! - Only regular files and symlinks are copied; FIFOs, devices and sockets
//!   are refused before anything is opened (a same-filesystem Move of them
//!   is allowed).
//! - [`OpKind::Delete`] removes files permanently (v1 has no trash).
//! - Files that succeed lose their tag; skipped, conflicting and failed
//!   files keep it. A problem with one file never aborts the others.
//!
//! Copies keep the modification and access times (best effort) and the
//! permission bits. Symlinks are copied as symlinks.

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
/// and 3.1.2: "appending a sequential number in parenthesis, eg.
/// filename(2).txt").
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

/// Progress after each file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpProgress {
    /// Files handled so far (done, skipped, conflicting or failed).
    pub done: usize,
    pub total: usize,
    /// The source file just handled.
    pub path: PathBuf,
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
/// keep their tags. `progress` is called after each file. The tree is
/// updated as files finish: moved/deleted entries are removed, copied
/// sources are untagged, and destination entries are added or replaced
/// when the destination directory (or its nearest existing ancestor, for
/// newly created directories) is part of the tree.
pub fn run_with(
    tree: &mut Tree,
    plan: &OpPlan,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
    env: &OpEnv,
) -> OpReport {
    let mut report = OpReport::default();
    if let Err(e) = validate(tree, plan) {
        report.failed.push((
            plan.dest.clone(),
            io::Error::new(io::ErrorKind::InvalidInput, e),
        ));
        return report;
    }
    let items = snapshot(tree, plan);
    let total = items.len();
    // Targets written by this run: never replaced again by the same run.
    let mut written: HashSet<PathBuf> = HashSet::new();
    // (dev, inode) of sources not done yet, with a count for hard links
    // tagged under several names: never replaced by another file of the
    // run, because that would destroy them before they are processed.
    let mut pending: Pending = HashMap::new();
    let ids: Vec<Option<FileId>> = items
        .iter()
        .map(|it| {
            fs::symlink_metadata(&it.src)
                .ok()
                .map(|m| (m.dev(), m.ino()))
        })
        .collect();
    for id in ids.iter().flatten() {
        *pending.entry(*id).or_default() += 1;
    }
    // Sources not (yet) done: their tree entries keep their tag even if an
    // earlier target replaced the entry.
    let mut open: HashSet<(DirId, OsString)> =
        items.iter().map(|it| (it.dir, it.name.clone())).collect();
    for (i, it) in items.iter().enumerate() {
        if cancel.is_cancelled() {
            break;
        }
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
                    written: &written,
                    pending: &pending,
                },
            ),
        };
        match outcome {
            Outcome::Done(dest) => {
                report.done += 1;
                open.remove(&(it.dir, it.name.clone()));
                if let Some(id) = ids[i] {
                    if let Some(n) = pending.get_mut(&id) {
                        *n -= 1;
                        if *n == 0 {
                            pending.remove(&id);
                        }
                    }
                }
                if plan.kind == OpKind::Copy {
                    untag_entry(tree, it.dir, &it.name);
                } else {
                    remove_entry(tree, it.dir, &it.name);
                }
                if let Some(d) = dest {
                    add_dest_entry(tree, &d, &open);
                    written.insert(d);
                }
            }
            Outcome::Skipped => report.skipped += 1,
            Outcome::Conflict(dest) => report.conflicts.push((it.src.clone(), dest)),
            Outcome::Failed(e, dest) => {
                report.failed.push((it.src.clone(), e));
                if let Some(d) = dest {
                    add_dest_entry(tree, &d, &open);
                    written.insert(d);
                }
            }
        }
        progress(OpProgress {
            done: i + 1,
            total,
            path: it.src.clone(),
        });
    }
    report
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
    Skipped,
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
fn transfer(
    env: &OpEnv,
    kind: OpKind,
    conflict: Conflict,
    src: &Path,
    dest_dir: &Path,
    name: &OsStr,
    protected: &Protected,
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
    match copy_one(env, src, &meta, &target, replace) {
        Ok(()) => {}
        Err(e) if !replace && e.kind() == io::ErrorKind::AlreadyExists => {
            return Outcome::Conflict(target)
        }
        Err(e) => return Outcome::Failed(e, None),
    }
    if kind == OpKind::Move {
        // The copy is complete and its size verified; only now delete.
        if let Err(e) = fs::remove_file(src) {
            return Outcome::Failed(e, Some(target));
        }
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

enum Decision {
    Ask,
    Skip,
    Replace,
    Rename,
}

fn decide(conflict: Conflict, src: &Metadata, dest: &Metadata) -> Decision {
    let mtime = |m: &Metadata| m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    match conflict {
        Conflict::Ask => Decision::Ask,
        Conflict::Skip => Decision::Skip,
        Conflict::Overwrite => Decision::Replace,
        Conflict::Rename => Decision::Rename,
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

/// Copies `src` to `target`. With `replace` the copy goes to a temporary
/// file in the same directory that is renamed over `target` on success;
/// otherwise `target` is created exclusively. On failure every file this
/// function created is removed again.
pub(crate) fn copy_one(
    env: &OpEnv,
    src: &Path,
    meta: &Metadata,
    target: &Path,
    replace: bool,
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
    let link = if meta.file_type().is_symlink() {
        Some(fs::read_link(src)?)
    } else {
        None
    };
    let create = |p: &Path| match &link {
        Some(l) => std::os::unix::fs::symlink(l, p),
        None => OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(p)
            .map(drop),
    };
    let work = if replace {
        let dir = target.parent().unwrap_or(Path::new("."));
        let name = target.file_name().unwrap_or_default();
        create_temp(dir, name, &create)?
    } else {
        create(target)?;
        target.to_path_buf()
    };
    let res = if link.is_some() {
        Ok(())
    } else {
        fill(env, src, meta, &work)
    };
    let res = res.and_then(|()| {
        if replace {
            fs::rename(&work, target)
        } else {
            Ok(())
        }
    });
    if res.is_err() {
        let _ = fs::remove_file(&work);
    }
    res
}

/// Creates a fresh temporary file next to `name` in `dir`.
fn create_temp(
    dir: &Path,
    name: &OsStr,
    create: &dyn Fn(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    for n in 0..RENAME_SEQ_LIMIT {
        let mut t = OsString::from(".");
        t.push(name);
        t.push(format!(".tzw-tmp{n}"));
        let p = dir.join(t);
        match create(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free temporary name"))
}

/// Copies the contents into the created file `work`, keeps the timestamps
/// (best effort) and verifies the size.
fn fill(env: &OpEnv, src: &Path, meta: &Metadata, work: &Path) -> io::Result<()> {
    let from = File::open(src)?;
    let f = OpenOptions::new().write(true).open(work)?;
    (env.copy_file)(&from, &f, &CancelToken::default())?;
    f.set_permissions(from.metadata()?.permissions())?;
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

fn remove_entry(tree: &mut Tree, dir: DirId, name: &OsStr) {
    if let Some(i) = entry_pos(tree, dir, name) {
        tree.files_mut(dir).remove(i);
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
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    let mut entry = FileEntry {
        name: name.to_owned(),
        size: meta.len(),
        mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        mode: meta.mode(),
        tags: 0,
    };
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
    for name in missing.iter().rev() {
        dir = tree.add_child(dir, name);
    }
    Some(dir)
}
