// SPDX-License-Identifier: GPL-3.0-or-later

//! Extracting from the open archive (see `archive_session`): Copy and its
//! forms extract members to a directory, V and O show or open a private
//! read-only copy of one member.
//!
//! # Extract (C, Ctrl-C, Alt-C)
//! The prompts are those of Copy: `To:` (history, Tab, F2 Browse, `~`;
//! default: the opposite side of a Split Screen the archive was opened
//! from, else the previous destination, else the archive's directory;
//! relative paths are relative to the archive's directory), `Make new
//! path?`, then
//! - C on a file: `File exists: X  Replace? (Y/N)` if the file is there
//!   (Y replaces, N or Esc cancels);
//! - C in the Directory Window: the highlighted directory with its branch,
//!   its name as the first level (for the top of the archive: the
//!   archive's name without its archive extension), then
//!   `Automatically replace existing files?`;
//! - Ctrl-C: the tagged files of the window into the destination itself,
//!   then `Automatically replace existing files?`;
//! - Alt-C: the tagged files with their directories, and Alt-C in the
//!   Directory Window the highlighted branch, after
//!   `Source: Paths are (CURRENT / relative)`: Current keeps the current
//!   directory's name (the archive's name at the top) as the first level,
//!   Relative starts below it. Full is not offered (the archive has no
//!   path on the disk above its top). The base is the current directory,
//!   in a Showall or Global window the top of the archive.
//!
//! Every letter of `Automatically replace existing files?` (Yes, No, Diff,
//! Older, neVer, Rename seq) is a policy of `tzw_archive::Conflict`, so the
//! menu is the one of Copy. The job ([`OpRequest::Extract`]) runs on the
//! real tree through `tzw_archive::extract_picks` (exact members, the last
//! member of a path wins, unsafe names skipped and counted, links and
//! special files never written); its progress highlights the members in
//! the archive's window and takes the tags of the extracted ones, Esc
//! stops it, and the destination is read again keeping its tags.
//!
//! # V and O
//! The highlighted member (a regular file of at most [`MEMBER_CAP`]) is
//! extracted as a job into a private directory (mode 0700 under
//! `$XDG_RUNTIME_DIR`, as the archive listing of V); the copy loses its
//! write bits. V shows it in the viewer (read-only: the hex editor is not
//! offered) under its path in the archive, and the copy goes when the
//! viewer closes. O hands it to the Open of the disk (the question before
//! running a program included); that copy stays until the archive is left
//! or the program ends. A failed or stopped extraction removes it at once.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tzw_archive::{ExtractOptions, Pick, Step};

use super::archive::{private_dir, to_archive_conflict, ArchiveDraft};
use super::fileops::plural;
use super::prompt::{is, menu_char, PathMode};
use super::{beep, redraw, App, Effect, OpRequest, PromptKind};
use crate::keys::{Key, KeyCode, OpScope, Window};
use crate::ops::{locate_dir, Conflict, DestLayout, OpProgress, OpReport, Phase};
use crate::tree::{relog_keep_tags, CancelToken, Tree};
use crate::view::WindowKind;

/// The largest member V and O copy.
pub const MEMBER_CAP: u64 = 256 * 1024 * 1024;

const S_IFMT: u32 = 0o170_000;
const S_IFREG: u32 = 0o100_000;

/// Progress lines while the names are checked or members passed over:
/// one per this many members.
const PROGRESS_EVERY: u64 = 4096;

/// What an extraction is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractPurpose {
    /// C, Ctrl-C, Alt-C: into a directory of the disk.
    Copy,
    /// V: a private copy for the viewer.
    View,
    /// O: a private copy for the desktop's application.
    Open,
}

/// An extraction from the open archive (see the module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractPlan {
    /// The archive file.
    pub archive: PathBuf,
    /// What goes where (relative to `dest`).
    pub picks: Vec<Pick>,
    /// The destination directory (made if missing).
    pub dest: PathBuf,
    pub conflict: Conflict,
    /// The number of files picked; `None` for a branch (not known before).
    pub files: Option<usize>,
    pub purpose: ExtractPurpose,
    /// Most bytes to write (V, O); `None`: the free space of `dest`.
    pub max_bytes: Option<u64>,
    /// Tagged members left out because an earlier one has the same
    /// target (Ctrl-C of files with one name): reported as skipped.
    pub same_name: Vec<PathBuf>,
}

/// Why [`ExtractPlan::same_name`] members are skipped.
pub const SAME_NAME: &str = "another tagged file has its name";

/// A private copy of a member (V, O): its directory goes on drop.
#[derive(Debug)]
pub(crate) struct MemberCopy {
    dir: PathBuf,
    pub(super) file: PathBuf,
    /// Its path in the archive, as shown (archive path / member path).
    pub(super) shown: PathBuf,
}

impl Drop for MemberCopy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// `name` without its archive extension (`.tar.gz`, `.zip`, ...); with
/// `.d` appended if it has none (it must not be the archive's own name)
/// or nothing usable is left (`..zip`).
pub(super) fn archive_stem(name: &OsStr) -> OsString {
    let b = name.as_bytes();
    let lower = b.to_ascii_lowercase();
    for (suffix, _) in super::archive::SUFFIXES {
        let s = suffix.as_bytes();
        if lower.ends_with(s) && b.len() > s.len() {
            let stem = &b[..b.len() - s.len()];
            if stem != b"." && stem != b".." {
                return OsStr::from_bytes(stem).to_os_string();
            }
            break;
        }
    }
    let mut out = name.to_os_string();
    out.push(".d");
    out
}

/// Lossy text for messages (controls as `?`).
fn shown(name: &OsStr) -> String {
    name.to_string_lossy()
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

impl App {
    // -- the commands ------------------------------------------------------------

    /// C / Ctrl-C / Alt-C in a File Window of the archive.
    pub(super) fn extract_cmd(&mut self, scope: OpScope) -> Vec<Effect> {
        if let Err(fx) = self.check_archive_unchanged() {
            return fx;
        }
        let Some(items) = self.op_items(scope != OpScope::One) else {
            return beep();
        };
        if scope == OpScope::One {
            let r = items[0];
            let f = &self.tree.files(r.dir)[r.idx];
            if f.mode & S_IFMT != S_IFREG {
                let msg = format!(
                    "Cannot extract {}: links and special files are not extracted",
                    shown(&f.name)
                );
                self.set_message(msg);
                return beep();
            }
        }
        let members: Vec<PathBuf> = items
            .iter()
            .filter_map(|r| self.archive_member(*r))
            .collect();
        let what = match scope {
            OpScope::One => self.file_name(items[0]),
            OpScope::Tagged => plural(items.len(), "tagged file"),
            OpScope::TaggedPaths => format!("{} with paths", plural(items.len(), "tagged file")),
        };
        // The directory the paths of Alt-C start from.
        let base = match self.pane.window {
            Window::File(WindowKind::Showall | WindowKind::Global) => self.tree.root(),
            _ => self.pane.dir,
        };
        self.open_extract(
            scope,
            items,
            members,
            base,
            false,
            format!("Extract {what} to:"),
        )
    }

    /// C / Alt-C in the Directory Window of the archive: the highlighted
    /// directory with its branch (the whole archive at the top).
    pub(super) fn extract_branch_cmd(&mut self, paths: bool) -> Vec<Effect> {
        if let Err(fx) = self.check_archive_unchanged() {
            return fx;
        }
        let d = self.pane.dir;
        let Some(member) = self.archive_dir_member(d) else {
            return beep();
        };
        let what = if self.tree.parent(d).is_none() {
            format!("all of {}", shown(self.tree.dir_name(d)))
        } else {
            format!("{} with its branch", shown(self.tree.dir_name(d)))
        };
        let scope = if paths {
            OpScope::TaggedPaths
        } else {
            OpScope::One
        };
        self.open_extract(
            scope,
            Vec::new(),
            vec![member],
            d,
            true,
            format!("Extract {what} to:"),
        )
    }

    fn open_extract(
        &mut self,
        scope: OpScope,
        items: Vec<crate::view::FileRef>,
        members: Vec<PathBuf>,
        base: crate::tree::DirId,
        branch: bool,
        label: String,
    ) -> Vec<Effect> {
        let (default, tabs) = self.archive_dest_candidates();
        self.histories.dest.end_browse();
        let mut draft = self.new_draft(None, scope, items, label.clone());
        draft.tabs = tabs;
        draft.layout = if branch && scope == OpScope::One {
            DestLayout::KeepCurrent(base)
        } else {
            DestLayout::Flat
        };
        draft.archive = Some(ArchiveDraft::Extract {
            members,
            base,
            branch,
        });
        self.op_draft = Some(draft);
        self.open_info(PromptKind::OpDest, &default.0, label);
        redraw()
    }

    /// Default and Tab candidates of the `To:` line in an archive: the
    /// archive's directory, the previous destination, the opposite side
    /// of the Split Screen the archive was opened from.
    fn archive_dest_candidates(&self) -> ((String, PathBuf), Vec<(String, PathBuf)>) {
        let raw_entry = |p: PathBuf| (p.display().to_string(), p);
        let here = raw_entry(self.archive_dir());
        let previous =
            (self.histories.dest.recent()).map(|t| (t.to_owned(), self.dest_for_text(t)));
        let split = self
            .archive_split_dest()
            .map(|p| raw_entry(p.to_path_buf()));
        let default = match (&split, &previous) {
            (Some(s), _) => s.clone(),
            (None, Some(p)) => p.clone(),
            (None, None) => here.clone(),
        };
        let mut tabs = vec![here];
        for t in [previous, split, Some(default.clone())]
            .into_iter()
            .flatten()
        {
            if !tabs.iter().any(|(text, _)| *text == t.0) {
                tabs.push(t);
            }
        }
        (default, tabs)
    }

    /// The directory holding the open archive (relative destinations
    /// start there).
    pub(super) fn archive_dir(&self) -> PathBuf {
        self.archive_path()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    // -- the prompts ---------------------------------------------------------------

    /// After `To:` (and Make new path?) for an extraction.
    pub(super) fn after_extract_dest(&mut self, existed: bool) -> Vec<Effect> {
        let Some(d) = self.op_draft.as_ref() else {
            return self.cancel_op();
        };
        let Some(ArchiveDraft::Extract {
            members, branch, ..
        }) = d.archive.as_ref()
        else {
            return self.cancel_op();
        };
        if existed && !d.dest.is_dir() {
            let msg = format!("Cannot extract: {} is not a directory", d.dest.display());
            return self.fail_op(msg);
        }
        match (d.scope, *branch) {
            (OpScope::TaggedPaths, _) => {
                self.open(
                    PromptKind::ExtractPaths {
                        mode: PathMode::Current,
                    },
                    "",
                );
                redraw()
            }
            (OpScope::One, false) => {
                let name = members
                    .first()
                    .and_then(|m| m.file_name())
                    .map(OsStr::to_os_string)
                    .unwrap_or_default();
                let target = d.dest.join(&name);
                if existed && fs::symlink_metadata(&target).is_ok() {
                    let info = target.display().to_string();
                    self.open_info(PromptKind::FileExists, "", info);
                    return redraw();
                }
                self.finish_extract(Conflict::Ask)
            }
            _ => {
                self.open(PromptKind::ReplaceMenu, "");
                redraw()
            }
        }
    }

    /// `Source: Paths are (CURRENT / relative)`: C, R, P cycles, Enter.
    pub(super) fn extract_paths_key(&mut self, k: Key, mode: PathMode) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            return self.cancel_op();
        }
        let chosen = if is(k, KeyCode::Enter) {
            mode
        } else {
            match menu_char(k) {
                Some('p') => {
                    let next = match mode {
                        PathMode::Current => PathMode::Relative,
                        _ => PathMode::Current,
                    };
                    if let Some(p) = self.pane.prompt.as_mut() {
                        p.kind = PromptKind::ExtractPaths { mode: next };
                    }
                    return redraw();
                }
                Some('c') => PathMode::Current,
                Some('r') => PathMode::Relative,
                _ => return beep(),
            }
        };
        if let Some(d) = self.op_draft.as_mut() {
            if let Some(ArchiveDraft::Extract { base, .. }) = d.archive.as_ref() {
                d.layout = match chosen {
                    PathMode::Relative => DestLayout::KeepRelative(*base),
                    _ => DestLayout::KeepCurrent(*base),
                };
            }
        }
        if let Err(fx) = self.check_fresh() {
            return fx;
        }
        self.open(PromptKind::ReplaceMenu, "");
        redraw()
    }

    /// The last answer: the extraction job.
    pub(super) fn finish_extract(&mut self, conflict: Conflict) -> Vec<Effect> {
        if let Err(fx) = self.check_fresh() {
            return fx;
        }
        // Again: the prompts may have been open for a while.
        if let Err(fx) = self.check_archive_unchanged() {
            self.op_draft = None;
            self.close_prompt();
            return fx;
        }
        let (Some(d), Some(archive)) = (self.op_draft.take(), self.archive_path()) else {
            return self.cancel_op();
        };
        let archive = archive.to_path_buf();
        self.close_prompt();
        let Some(ArchiveDraft::Extract {
            members, branch, ..
        }) = d.archive
        else {
            return redraw();
        };
        // The name a directory has as the first level (Current).
        let first_level = |app: &App, dir: crate::tree::DirId| -> PathBuf {
            if app.tree.parent(dir).is_none() {
                PathBuf::from(archive_stem(app.tree.dir_name(dir)))
            } else {
                PathBuf::from(app.tree.dir_name(dir))
            }
        };
        let picks: Vec<Pick> = match d.layout {
            DestLayout::KeepCurrent(base) | DestLayout::KeepRelative(base) => {
                let top = match d.layout {
                    DestLayout::KeepCurrent(_) => first_level(self, base),
                    _ => PathBuf::new(),
                };
                let base_member = self.archive_dir_member(base).unwrap_or_default();
                (members.iter())
                    .filter_map(|m| {
                        let below = m.strip_prefix(&base_member).ok()?;
                        let target = if below.as_os_str().is_empty() {
                            top.clone()
                        } else {
                            top.join(below)
                        };
                        Some(Pick {
                            member: m.clone(),
                            target,
                        })
                    })
                    .collect()
            }
            _ => (members.iter())
                .filter_map(|m| {
                    Some(Pick {
                        member: m.clone(),
                        target: PathBuf::from(m.file_name()?),
                    })
                })
                .collect(),
        };
        // One target, one member: the first tagged file keeps the name.
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut same_name = Vec::new();
        let picks: Vec<Pick> = (picks.into_iter())
            .filter(|p| {
                let first = seen.insert(p.target.clone());
                if !first {
                    same_name.push(p.member.clone());
                }
                first
            })
            .collect();
        // Current: the first level must be (or become) a directory.
        if let DestLayout::KeepCurrent(base) = d.layout {
            let top = d.dest.join(first_level(self, base));
            if fs::symlink_metadata(&top).is_ok_and(|m| !m.is_dir()) {
                let msg = format!(
                    "Cannot extract: {} exists and is not a directory",
                    top.display()
                );
                return self.fail_op(msg);
            }
        }
        if let Some(over) = self.target_over_archive(&archive, &d.dest, &picks) {
            let msg = format!("Cannot extract {} over the archive itself", over.display());
            return self.fail_op(msg);
        }
        let plan = ExtractPlan {
            archive,
            files: (!branch).then_some(picks.len() + same_name.len()),
            picks,
            dest: d.dest,
            conflict,
            purpose: ExtractPurpose::Copy,
            max_bytes: None,
            same_name,
        };
        vec![Effect::StartOp(OpRequest::Extract(plan))]
    }

    /// The member whose destination would be the open archive itself
    /// (same device and inode, so links are caught too), if any.
    fn target_over_archive(&self, archive: &Path, dest: &Path, picks: &[Pick]) -> Option<PathBuf> {
        use std::os::unix::fs::MetadataExt;
        let a = fs::metadata(archive).ok()?;
        let is_archive = |p: &Path| {
            fs::symlink_metadata(p).is_ok_and(|m| m.dev() == a.dev() && m.ino() == a.ino())
        };
        // Nothing on another device can be it.
        if fs::metadata(dest).is_ok_and(|m| m.dev() != a.dev()) {
            return None;
        }
        let exact: HashMap<&Path, &Path> = (picks.iter())
            .map(|p| (p.member.as_path(), p.target.as_path()))
            .collect();
        for dir in self.tree.attached_dirs() {
            for idx in 0..self.tree.files(dir).len() {
                let r = crate::view::FileRef { dir, idx };
                let Some(m) = crate::archive_tree::file_member_path(&self.tree, r) else {
                    continue;
                };
                let target = match exact.get(m.as_path()) {
                    Some(t) => Some(t.to_path_buf()),
                    None => picks.iter().find_map(|p| {
                        let below = m.strip_prefix(&p.member).ok()?;
                        (!below.as_os_str().is_empty()).then(|| p.target.join(below))
                    }),
                };
                if target.is_some_and(|t| is_archive(&dest.join(t))) {
                    return Some(m);
                }
            }
        }
        None
    }

    // -- V and O -----------------------------------------------------------------

    /// V / O on a member: its private copy, made by a job.
    pub(super) fn member_copy_cmd(&mut self, purpose: ExtractPurpose) -> Vec<Effect> {
        let Some(r) = self.current_file() else {
            return beep();
        };
        let (Some(member), Some(archive)) = (
            self.archive_member(r),
            self.archive_path().map(Path::to_path_buf),
        ) else {
            return beep();
        };
        if let Err(fx) = self.check_archive_unchanged() {
            return fx;
        }
        let f = self.tree.files(r.dir)[r.idx].clone();
        let verb = match purpose {
            ExtractPurpose::Open => "open",
            _ => "view",
        };
        let name = shown(&f.name);
        let refuse = |app: &mut App, why: String| {
            app.set_message(format!("Cannot {verb} {name}: {why}"));
            vec![Effect::Beep, Effect::Redraw]
        };
        if f.mode & S_IFMT != S_IFREG {
            return refuse(self, "links and special files are not extracted".into());
        }
        if self.archive_is_encrypted(&member) {
            return refuse(self, "encrypted (not supported)".into());
        }
        if f.size > MEMBER_CAP {
            return refuse(
                self,
                format!("larger than {} MiB", MEMBER_CAP / (1024 * 1024)),
            );
        }
        let dir = match private_dir() {
            Ok(d) => d,
            Err(e) => return refuse(self, format!("no private directory: {e}")),
        };
        let copy = MemberCopy {
            file: dir.join(&f.name),
            shown: archive.join(&member),
            dir,
        };
        let limit = tzw_archive::space_at(&copy.dir)
            .map(|sp| tzw_archive::space_limit(sp.avail, sp.total))
            .unwrap_or(u64::MAX);
        if limit < f.size {
            let base = copy.dir.parent().map(Path::to_path_buf).unwrap_or_default();
            drop(copy);
            return refuse(self, format!("not enough free space in {}", base.display()));
        }
        let plan = ExtractPlan {
            archive,
            picks: vec![Pick {
                member,
                target: PathBuf::from(&f.name),
            }],
            dest: copy.dir.clone(),
            conflict: Conflict::Ask,
            files: Some(1),
            purpose,
            max_bytes: Some(MEMBER_CAP.min(limit)),
            same_name: Vec::new(),
        };
        self.set_pending_copy(copy);
        vec![Effect::StartOp(OpRequest::Extract(plan))]
    }

    /// After an extraction job of the archive (see `finish_job`): V opens
    /// the viewer, O the application; else the message.
    pub(super) fn after_extract(
        &mut self,
        purpose: ExtractPurpose,
        copy: Option<MemberCopy>,
        report: &OpReport,
        cancelled: bool,
        message: String,
    ) {
        let copy = match (purpose, copy) {
            (ExtractPurpose::Copy, _) | (_, None) => {
                self.set_message(message);
                return;
            }
            (_, Some(c)) => c,
        };
        let complete = !cancelled
            && report.done == 1
            && report.failed.is_empty()
            && report.conflicts.is_empty()
            && fs::symlink_metadata(&copy.file).is_ok_and(|m| m.is_file());
        if !complete {
            // Not usable: the copy goes now.
            drop(copy);
            self.set_message(message);
            return;
        }
        // Read-only: the write bits go, the execute bits stay (Open asks
        // before it runs a program).
        if let Ok(m) = fs::metadata(&copy.file) {
            let mode = m.permissions().mode() & 0o555;
            let _ = fs::set_permissions(&copy.file, fs::Permissions::from_mode(mode));
        }
        match purpose {
            ExtractPurpose::View => self.open_member_viewer(copy),
            _ => {
                let name = copy.shown.file_name().map(shown).unwrap_or_default();
                self.after_job.push(Effect::Launch(super::LaunchRequest {
                    kind: super::LaunchKind::Open,
                    files: vec![copy.file.clone()],
                }));
                self.set_message(format!(
                    "Opening a read-only copy of {name} (removed when the archive is left)"
                ));
                self.keep_opened_copy(copy);
            }
        }
    }

    /// The viewer on a member's copy, shown under its archive path.
    fn open_member_viewer(&mut self, copy: MemberCopy) {
        // A member that is an archive itself is shown as its listing.
        let listing = App::archive_listing(&copy.file);
        let target = listing
            .as_ref()
            .map_or(copy.file.as_path(), |l| l.file.as_path());
        match crate::viewer::Viewer::open(target) {
            Ok(mut v) => {
                v.set_member(copy.shown.clone(), listing.is_some());
                if let Some(st) = self.viewer_search.clone() {
                    v.set_search_state(st);
                }
                self.listing = listing;
                self.viewer = Some(Box::new(v));
                self.viewed_copy = Some(copy);
                self.message = None;
            }
            Err(e) => {
                let name = copy.shown.file_name().map(shown).unwrap_or_default();
                self.set_message(format!("Cannot view {name}: {e}"));
            }
        }
    }

    /// Effects of the last job for the front end to carry out (O hands
    /// its copy to the application): call after [`App::finish_job`].
    pub fn take_after_job(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.after_job)
    }

    /// Removes every private copy of archive members (V, O): for the end
    /// of the program. The viewer of a copy closes.
    pub fn remove_member_copies(&mut self) {
        if self.viewed_copy.is_some() {
            self.close_viewer();
        }
        self.drop_archive_copies();
    }
}

// -- the job --------------------------------------------------------------------

/// Runs [`OpRequest::Extract`] on the real tree.
pub(super) fn run_extract(
    tree: &mut Tree,
    plan: &ExtractPlan,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    let mut report = OpReport::default();
    let created = !plan.dest.is_dir();
    if created {
        if let Err(e) = fs::create_dir_all(&plan.dest) {
            report.failed.push((plan.dest.clone(), e));
            return report;
        }
    }
    let opts = ExtractOptions {
        conflict: to_archive_conflict(plan.conflict),
        max_bytes: plan.max_bytes,
        skip_unsafe: true,
        ..ExtractOptions::default()
    };
    let total = plan.files.unwrap_or(0);
    let untag = plan.purpose == ExtractPurpose::Copy;
    let archive = &plan.archive;
    let mut done = 0usize;
    let mut extracted = 0usize;
    let mut passed = 0u64;
    let res = tzw_archive::extract_picks(
        archive,
        &plan.picks,
        &plan.dest,
        &opts,
        cancel,
        &mut |p| match p.step {
            Step::Checking | Step::Unselected | Step::Made => {
                passed += 1;
                if passed == 1 || passed.is_multiple_of(PROGRESS_EVERY) {
                    let what = if p.step == Step::Checking {
                        "checking the names"
                    } else {
                        "reading"
                    };
                    let note = format!("{} ({what}: {})", archive.display(), p.entries);
                    progress(OpProgress {
                        done,
                        total,
                        path: PathBuf::from(note),
                        phase: Phase::End { untag: false },
                    });
                }
            }
            Step::Extracted | Step::NotExtracted | Step::Stored => {
                let path = archive.join(&p.path);
                progress(OpProgress {
                    done,
                    total,
                    path: path.clone(),
                    phase: Phase::Start,
                });
                done += 1;
                let ok = p.step == Step::Extracted;
                extracted += usize::from(ok);
                progress(OpProgress {
                    done,
                    total,
                    path,
                    phase: Phase::End { untag: ok && untag },
                });
            }
        },
    );
    let mut tops: Vec<PathBuf> = Vec::new();
    match res {
        Ok(rep) => {
            report.done = rep.files.len();
            report.skipped = rep.skipped.len();
            report.note_skips(rep.skipped.iter().map(|(_, why)| why.as_str()));
            if !plan.same_name.is_empty() {
                report.skipped += plan.same_name.len();
                (report.skip_reasons).push((SAME_NAME.into(), plan.same_name.len()));
            }
            // Unsafe names can only be part of a branch.
            if rep.unsafe_names > 0 && plan.files.is_none() {
                report.skipped += rep.unsafe_names;
                report
                    .skip_reasons
                    .push(("unsafe name not extracted".into(), rep.unsafe_names));
            }
            report
                .conflicts
                .extend((rep.conflicts.iter()).map(|p| (archive.join(p), plan.dest.join(p))));
            report
                .failed
                .extend((rep.failed.into_iter()).map(|(p, e)| (plan.dest.join(p), e)));
            tops = rep.top_level;
        }
        Err(e) => {
            // What was extracted before the end stays.
            report.done = extracted;
            if !cancel.is_cancelled() {
                report.failed.push((archive.clone(), e));
            }
            tops.push(PathBuf::from("*"));
        }
    }
    if plan.purpose == ExtractPurpose::Copy {
        refresh_dest(tree, &plan.dest, &tops, created);
    }
    report
}

/// Reads the destination again (keeping tags): what the extraction wrote
/// to, or all of a destination it made.
fn refresh_dest(tree: &mut Tree, dest: &Path, tops: &[PathBuf], created: bool) {
    if created {
        if let Some(d) = locate_dir(tree, dest) {
            if tree.parent(d).is_some_and(|p| tree.is_logged(p)) {
                relog_keep_tags(tree, d, true);
            }
        }
        return;
    }
    super::archive::refresh_dest(tree, dest, tops);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems_of_archive_names() {
        assert_eq!(archive_stem(OsStr::new("pack.zip")), "pack");
        assert_eq!(archive_stem(OsStr::new("a.b.TAR.GZ")), "a.b");
        assert_eq!(archive_stem(OsStr::new("x.tgz")), "x");
        assert_eq!(archive_stem(OsStr::new("data")), "data.d");
        assert_eq!(archive_stem(OsStr::new(".zip")), ".zip.d");
        assert_eq!(archive_stem(OsStr::new("..zip")), "..zip.d");
        assert_eq!(archive_stem(OsStr::new("...zip")), "...zip.d");
        assert_eq!(archive_stem(OsStr::new("....zip")), "...");
    }
}
