// SPDX-License-Identifier: GPL-3.0-or-later

//! Archive commands of the File Windows and the archive listing of the
//! viewer, on top of `tzw-archive`.
//!
//! - F5 / Ctrl-F5 (manual 2.5 l.3237, 2.6 l.3645): archive the highlighted
//!   / the tagged files. One input line with the path and name of the new
//!   archive; the type follows the extension (Tab / Shift-Tab cycle it,
//!   ruling instead of the original "A" archiver key, which would type a
//!   letter into the line). Default directory: the current directory, in a
//!   Split Screen the opposite side's; default name: the highlighted file's
//!   name with `.zip`, for Ctrl-F5 the highlighted name itself if it is an
//!   archive name (l.3647-3650). An existing archive asks "Replace?".
//!   Names in the archive are relative to the current directory (files of
//!   a Branch, Showall or Global window keep their subdirectories; files
//!   outside it are stored relative to the tree root).
//! - Alt-F5 / Alt-Shift-F5 (manual "Alt-F5 Extract", l.5020, l.6170; the
//!   original opens the archive as a tree, deferred): extract the
//!   highlighted archive. Ctrl-Shift-F5 (TZreeWin extension): extract the
//!   tagged archives. Prompts like Ctrl-Copy: `To:` (default: the current
//!   directory, in a Split Screen the opposite side's), "Make new path?",
//!   "Automatically replace existing files?". A highlighted file that is
//!   not recognised as an archive is opened in the viewer instead (manual
//!   l.4229-4230); among tagged files it is refused with a message.
//!   "Into itself" (F5/Ctrl-F5) is decided by device and inode, so a link
//!   to a source is caught too.
//! - V on an archive (manual 3.8.7): the viewer shows a generated listing
//!   from a private temporary file; A, D, H, J or W switch to the archive
//!   file itself in that mode. The temporary file and its directory are
//!   removed when the viewer closes or switches. Ruling (review C2): the
//!   listing stays on the UI thread but is bounded: it stops after
//!   `LIST_TIME` (2 s), checked between members *and on every read* of the
//!   archive and of the decompressed stream, so one huge compressed member
//!   cannot hold it longer (the zip and 7z header parsers are bounded by
//!   the same reads; a 7z header is also parsed under
//!   `tzw_archive::LIST_MEMORY_LIMIT`, 64 MiB, which bounds its entry
//!   table: a bigger one gives an error line instead); at most `LIST_MAX_ENTRIES` (100,000) lines and
//!   `LIST_MAX_BYTES` (16 MiB) of lines are shown, further entries are
//!   counted and the listing says it is incomplete.
//!
//! The commands use the same draft protections as Copy/Move (generation and
//! names checked at every confirming step) and run as jobs like them.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tzw_archive::{ArchiveEntry, CreateOptions, EntryKind, ExtractOptions, Format};

use super::fileops::{is_char, plural};
use super::prompt::is;
use super::{beep, redraw, App, Effect, OpRequest, PromptKind};
use crate::keys::{Key, KeyCode, OpScope};
use crate::ops::{add_dest_entry, locate_dir, untag_entry, Conflict, OpProgress, OpReport, Phase};
use crate::tree::{relog_keep_tags, CancelToken, DirId, Tree};
use crate::view::FileRef;
use crate::viewer::{Mode, Viewer};

/// What an archive command keeps between its prompts.
#[derive(Debug, Clone)]
pub(crate) enum ArchiveDraft {
    Pack {
        /// Directory of the prefilled name (raw, for non-UTF-8 paths).
        raw_dir: PathBuf,
        sources: Vec<(PathBuf, PathBuf)>,
        /// The checked target, once known.
        out: Option<(PathBuf, Format)>,
    },
    Unpack {
        archives: Vec<PathBuf>,
    },
}

/// Longest time V spends listing an archive (a big compressed TAR has to
/// be decompressed completely); the listing then says it is incomplete.
const LIST_TIME: Duration = Duration::from_secs(2);

fn to_archive_conflict(c: Conflict) -> tzw_archive::Conflict {
    match c {
        Conflict::Ask => tzw_archive::Conflict::Ask,
        Conflict::Overwrite => tzw_archive::Conflict::Overwrite,
        Conflict::Skip => tzw_archive::Conflict::Skip,
        Conflict::Newer => tzw_archive::Conflict::Newer,
        Conflict::Diff => tzw_archive::Conflict::Diff,
        Conflict::Rename => tzw_archive::Conflict::Rename,
    }
}

/// Name without its extension (a leading dot does not start one).
fn stem(name: &OsStr) -> &[u8] {
    let b = name.as_bytes();
    match b.iter().rposition(|&c| c == b'.') {
        Some(i) if i > 0 => &b[..i],
        _ => b,
    }
}

/// Recognised archive suffixes, longest first, with their format.
const SUFFIXES: [(&str, Format); 10] = [
    (".tar.bz2", Format::TarBz2),
    (".tar.gz", Format::TarGz),
    (".tar.xz", Format::TarXz),
    (".tbz2", Format::TarBz2),
    (".tbz", Format::TarBz2),
    (".tgz", Format::TarGz),
    (".txz", Format::TarXz),
    (".tar", Format::Tar),
    (".zip", Format::Zip),
    (".7z", Format::SevenZ),
];

/// `text` with its archive extension replaced by the next (or previous)
/// writable type's; `.zip` added if it has none.
fn cycle_extension(text: &str, forward: bool) -> String {
    let lower = text.to_ascii_lowercase();
    let found = SUFFIXES
        .iter()
        .find(|(s, _)| lower.ends_with(s) && lower.len() > s.len());
    let all = Format::WRITABLE;
    let (base, next) = match found {
        Some((s, f)) => {
            let i = all.iter().position(|x| x == f).unwrap_or(0);
            let n = all.len();
            let j = if forward {
                (i + 1) % n
            } else {
                (i + n - 1) % n
            };
            (&text[..text.len() - s.len()], all[j])
        }
        None => (text, Format::Zip),
    };
    format!("{base}.{}", next.extension())
}

/// Lossy text for messages and listings (controls as `?`).
fn shown(name: &OsStr) -> String {
    name.to_string_lossy()
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

impl App {
    // -- Pack -----------------------------------------------------------------

    /// F5 / Ctrl-F5: opens the archive name prompt.
    pub(super) fn pack_cmd(&mut self, tagged: bool) -> Vec<Effect> {
        let Some(items) = self.op_items(tagged) else {
            return beep();
        };
        let dir = match self.opposite_dirs() {
            Some((_, containing)) => containing,
            None => self.tree.path(self.pane.dir),
        };
        let highlighted = self
            .current_file()
            .map(|r| self.tree.files(r.dir)[r.idx].name.clone());
        let first = self.tree.files(items[0].dir)[items[0].idx].name.clone();
        let basis = if tagged {
            highlighted.unwrap_or(first)
        } else {
            first
        };
        let name = match Format::from_name(&basis) {
            Some(f) if tagged && f.is_supported() => basis.as_bytes().to_vec(),
            _ => {
                let mut n = stem(&basis).to_vec();
                n.extend_from_slice(b".zip");
                n
            }
        };
        let base = self.tree.path(self.pane.dir);
        let sources = items
            .iter()
            .map(|r| {
                let root = self.tree.path(self.tree.top_of(r.dir));
                let p = self.file_path(*r);
                let rel = p
                    .strip_prefix(&base)
                    .or_else(|_| p.strip_prefix(&root))
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|_| PathBuf::from(p.file_name().unwrap_or_default()));
                (p, rel)
            })
            .collect();
        let what = if tagged {
            plural(items.len(), "tagged file")
        } else {
            self.file_name(items[0])
        };
        let label = format!("Archive {what} as:");
        let scope = if tagged {
            OpScope::Tagged
        } else {
            OpScope::One
        };
        let text = dir.join(OsStr::from_bytes(&name)).display().to_string();
        let mut draft = self.new_draft(None, scope, items, label.clone());
        draft.archive = Some(ArchiveDraft::Pack {
            raw_dir: dir,
            sources,
            out: None,
        });
        self.op_draft = Some(draft);
        self.open_info(PromptKind::PackName, &text, label);
        redraw()
    }

    /// The archive path for the typed text: the prefilled (possibly
    /// non-UTF-8) directory is kept as raw bytes if the text still starts
    /// with its displayed form; otherwise like a destination.
    fn pack_path(&self, text: &str) -> PathBuf {
        if let Some(super::fileops::OpDraft {
            archive: Some(ArchiveDraft::Pack { raw_dir, .. }),
            ..
        }) = self.op_draft.as_ref()
        {
            let prefix = format!("{}/", raw_dir.display());
            if let Some(rest) = text.strip_prefix(&prefix) {
                if !rest.is_empty() {
                    return raw_dir.join(rest);
                }
            }
        }
        self.resolve_dest(text)
    }

    /// Shows an error in front of the prompt label; the prompt stays.
    fn pack_error(&mut self, msg: &str) -> Vec<Effect> {
        let label = self
            .op_draft
            .as_ref()
            .map(|d| d.label.clone())
            .unwrap_or_default();
        if let Some(p) = self.pane.prompt.as_mut() {
            p.info = format!("Error: {msg}.  {label}");
        }
        beep()
    }

    pub(super) fn pack_name_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            return self.cancel_op();
        }
        if k.code == KeyCode::Tab && !k.mods.ctrl && !k.mods.alt {
            let t = cycle_extension(&self.line_text(), !k.mods.shift);
            self.set_line(&t);
            return redraw();
        }
        if !is(k, KeyCode::Enter) {
            return if self.edit(k) { redraw() } else { Vec::new() };
        }
        let text = self.line_text();
        if text.trim().is_empty() {
            return beep();
        }
        let out = self.pack_path(&text);
        let format = match out.file_name().and_then(Format::from_name) {
            Some(Format::Rar) => {
                return self.pack_error("RAR archives cannot be created (not supported)")
            }
            Some(f) => f,
            None => {
                return self
                    .pack_error("Unknown archive type (.zip .tar .tar.gz .tar.xz .tar.bz2 .7z)")
            }
        };
        if let Err(fx) = self.check_fresh() {
            return fx;
        }
        if out.is_dir() {
            return self.pack_error("that is a directory");
        }
        let parent = out.parent().map(Path::to_path_buf).unwrap_or_default();
        if !parent.is_dir() {
            return self.fail_op(format!(
                "Cannot archive: directory {} does not exist",
                parent.display()
            ));
        }
        // By identity, so a link or another spelling of a source is caught.
        let target = fs::metadata(&out).ok().map(|m| (m.dev(), m.ino()));
        let into_itself = match self.op_draft.as_ref().and_then(|d| d.archive.as_ref()) {
            Some(ArchiveDraft::Pack { sources, .. }) => sources.iter().any(|(s, _)| {
                *s == out
                    || target.is_some_and(|t| {
                        fs::symlink_metadata(s).is_ok_and(|m| (m.dev(), m.ino()) == t)
                    })
            }),
            _ => false,
        };
        if into_itself {
            return self.fail_op(format!(
                "Cannot archive {} into itself",
                shown(out.as_os_str())
            ));
        }
        if let Some(Some(ArchiveDraft::Pack { out: o, .. })) =
            self.op_draft.as_mut().map(|d| d.archive.as_mut())
        {
            *o = Some((out.clone(), format));
        }
        if fs::symlink_metadata(&out).is_ok() {
            self.open_info(PromptKind::ArchiveExists, "", out.display().to_string());
            return redraw();
        }
        self.finish_pack(false)
    }

    pub(super) fn archive_exists_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) || is_char(k, 'n') {
            return self.cancel_op();
        }
        if is_char(k, 'y') {
            return self.finish_pack(true);
        }
        beep()
    }

    fn finish_pack(&mut self, overwrite: bool) -> Vec<Effect> {
        if let Err(fx) = self.check_fresh() {
            return fx;
        }
        let Some(d) = self.op_draft.take() else {
            return self.cancel_op();
        };
        self.close_prompt();
        match d.archive {
            Some(ArchiveDraft::Pack {
                sources,
                out: Some((out, format)),
                ..
            }) => vec![Effect::StartOp(OpRequest::Pack {
                items: d.items,
                sources,
                out,
                format,
                overwrite,
            })],
            _ => redraw(),
        }
    }

    // -- Unpack ---------------------------------------------------------------

    /// Alt-F5 / Alt-Shift-F5 / Ctrl-Shift-F5: checks that the files are
    /// supported archives and opens the `To:` prompt.
    pub(super) fn unpack_cmd(&mut self, tagged: bool) -> Vec<Effect> {
        let Some(items) = self.op_items(tagged) else {
            return beep();
        };
        let mut archives = Vec::with_capacity(items.len());
        for r in &items {
            let p = self.file_path(*r);
            match tzw_archive::detect(&p) {
                Some(Format::Rar) => {
                    self.set_message(format!(
                        "Cannot extract {}: RAR archives are not supported (no free RAR library)",
                        self.file_name(*r)
                    ));
                    return beep();
                }
                Some(_) => archives.push(p),
                // Manual l.4229-4230: a file not recognised as an archive
                // is opened in the viewer (the highlighted-file command).
                None if !tagged => return vec![Effect::OpenViewer(p)],
                None => {
                    self.set_message(format!("Not an archive: {}", self.file_name(*r)));
                    return beep();
                }
            }
        }
        let (default, tabs) = self.dest_candidates(false);
        let label = if tagged {
            format!("Extract {} to:", plural(items.len(), "tagged archive"))
        } else {
            format!("Extract {} to:", self.file_name(items[0]))
        };
        let scope = if tagged {
            OpScope::Tagged
        } else {
            OpScope::One
        };
        self.histories.dest.end_browse();
        let mut draft = self.new_draft(None, scope, items, label.clone());
        draft.tabs = tabs;
        draft.archive = Some(ArchiveDraft::Unpack { archives });
        self.op_draft = Some(draft);
        self.open_info(PromptKind::OpDest, &default.0, label);
        redraw()
    }

    /// Last step of an extraction (after the replace menu).
    pub(super) fn finish_unpack(&mut self, conflict: Conflict) -> Vec<Effect> {
        let Some(d) = self.op_draft.take() else {
            return self.cancel_op();
        };
        if fs::metadata(&d.dest).is_ok_and(|m| !m.is_dir()) {
            return self.fail_op("Cannot extract: destination is not a directory".into());
        }
        self.close_prompt();
        match d.archive {
            Some(ArchiveDraft::Unpack { archives }) => vec![Effect::StartOp(OpRequest::Unpack {
                items: d.items,
                archives,
                dest: d.dest,
                conflict,
            })],
            _ => redraw(),
        }
    }

    // -- Viewer listing (manual 3.8.7) -----------------------------------------

    /// If `path` is a supported archive, the listing to view instead.
    pub(super) fn archive_listing(path: &Path) -> Option<Listing> {
        let format = tzw_archive::detect(path).filter(|f| f.is_supported())?;
        let text = listing_text(path, format);
        Listing::create(path, &text).ok()
    }

    /// While a listing is shown: A, D, H, J, W view the archive itself in
    /// that mode. `None` if the key is not such a switch.
    pub(super) fn listing_key(&mut self, k: Key) -> Option<Vec<Effect>> {
        let archive = self.listing.as_ref()?.archive.clone();
        if self
            .viewer
            .as_ref()
            .is_some_and(|v| v.prompt().is_some() || v.is_editing())
        {
            return None;
        }
        let KeyCode::Char(c) = k.code else {
            return None;
        };
        if k.mods.ctrl || k.mods.alt {
            return None;
        }
        let mode = match c.to_ascii_lowercase() {
            'a' => Mode::Alpha,
            'd' => Mode::Dump,
            'h' => Mode::Hex,
            'j' => Mode::Junk,
            'w' => Mode::Wrap,
            _ => return None,
        };
        match Viewer::open(&archive) {
            Ok(mut v) => {
                if let Some(old) = self.viewer.take() {
                    v.set_search_state(old.search_state().clone());
                }
                v.set_mode(mode);
                self.viewer = Some(Box::new(v));
                self.listing = None;
                Some(redraw())
            }
            Err(e) => {
                self.set_message(format!("Cannot view {}: {e}", shown(archive.as_os_str())));
                Some(vec![Effect::Beep, Effect::Redraw])
            }
        }
    }
}

/// A generated archive listing in a private temporary directory
/// (`$XDG_RUNTIME_DIR` or the temp directory, mode 0700, file 0600),
/// removed on drop.
#[derive(Debug)]
pub(crate) struct Listing {
    pub(super) archive: PathBuf,
    pub(super) file: PathBuf,
    dir: PathBuf,
}

static LISTING_SEQ: AtomicU32 = AtomicU32::new(0);

impl Listing {
    fn create(archive: &Path, text: &str) -> std::io::Result<Listing> {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let pid = std::process::id();
        let dir = loop {
            let n = LISTING_SEQ.fetch_add(1, Ordering::Relaxed);
            let d = base.join(format!("tzreewin-{pid}-{n}"));
            match fs::DirBuilder::new().mode(0o700).create(&d) {
                Ok(()) => break d,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 10_000 => {}
                Err(e) => return Err(e),
            }
        };
        let file = dir.join("listing.txt");
        let listing = Listing {
            archive: archive.to_path_buf(),
            file: file.clone(),
            dir,
        };
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)?;
        f.write_all(text.as_bytes())?;
        Ok(listing)
    }
}

impl Drop for Listing {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(&self.dir);
    }
}

/// Local time `YYYY-MM-DD HH:MM:SS` (question marks if out of range).
pub(super) fn local_time(t: SystemTime) -> String {
    let secs: libc::time_t = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_secs())
            .unwrap_or(i64::MAX)
            .saturating_neg(),
    };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return "????-??-?? ??:??:??".into();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        i64::from(tm.tm_year) + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

/// Most entries the V listing shows; further ones are only counted.
const LIST_MAX_ENTRIES: usize = 100_000;
/// Most bytes of entry lines in the V listing; further entries are only
/// counted.
const LIST_MAX_BYTES: usize = 16 * 1024 * 1024;

/// The V listing being built: entry lines up to the caps, totals over
/// every entry seen.
struct ListingText {
    body: String,
    max_entries: usize,
    max_bytes: usize,
    shown: usize,
    not_shown: u64,
    files: u64,
    dirs: u64,
    bytes: u64,
}

impl ListingText {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        ListingText {
            body: String::new(),
            max_entries,
            max_bytes,
            shown: 0,
            not_shown: 0,
            files: 0,
            dirs: 0,
            bytes: 0,
        }
    }

    fn add(&mut self, e: &ArchiveEntry) {
        let size_col = match e.kind {
            EntryKind::File => {
                self.files += 1;
                self.bytes = self.bytes.saturating_add(e.size);
                e.size.to_string()
            }
            EntryKind::Dir => {
                self.dirs += 1;
                "<DIR>".into()
            }
            EntryKind::Symlink => "<LINK>".into(),
            EntryKind::Hardlink => "<HLINK>".into(),
            EntryKind::Other => "<SPEC>".into(),
        };
        if self.not_shown > 0 || self.shown >= self.max_entries {
            self.not_shown += 1;
            return;
        }
        let mut name = shown(e.path.as_os_str());
        if e.kind == EntryKind::Dir {
            name.push('/');
        }
        let line = format!("{size_col:>12}  {}  {name}\n", local_time(e.mtime));
        if self.body.len().saturating_add(line.len()) > self.max_bytes {
            self.not_shown += 1;
            return;
        }
        self.body.push_str(&line);
        self.shown += 1;
    }

    /// The whole text; `stopped` says why the listing ended early.
    fn finish(self, path: &Path, format: Format, stopped: Option<String>) -> String {
        let mut s = String::new();
        let total = self.shown as u64 + self.not_shown;
        let _ = writeln!(
            s,
            "Archive: {}  ({format}, {total} entries)",
            shown(path.as_os_str())
        );
        let _ = writeln!(
            s,
            "(A, D, H, J or W: view the archive file itself in that mode)"
        );
        let _ = writeln!(s);
        let _ = writeln!(s, "        Size  Date       Time      Name");
        let _ = writeln!(s, "------------  ---------- --------  ----");
        s.push_str(&self.body);
        let _ = writeln!(s, "------------");
        let _ = writeln!(
            s,
            "{:>12}  {}, {}",
            self.bytes,
            plural(self.files as usize, "file"),
            if self.dirs == 1 {
                "1 directory".to_string()
            } else {
                format!("{} directories", self.dirs)
            }
        );
        if self.not_shown > 0 {
            let _ = writeln!(s);
            let _ = writeln!(
                s,
                "Listing incomplete: {} more entries not shown (at most {} entries, {} MiB)",
                self.not_shown,
                self.max_entries,
                self.max_bytes / (1024 * 1024)
            );
        }
        if let Some(why) = stopped {
            let _ = writeln!(s);
            let _ = writeln!(s, "Listing incomplete: {why}");
        }
        s
    }
}

/// The list output for V (like an archiver's list command).
fn listing_text(path: &Path, format: Format) -> String {
    listing_text_within(path, format, LIST_TIME)
}

/// [`listing_text`] that stops after `limit`. The time is checked between
/// members and on every read of the archive (inside a member too), so V
/// returns after about `limit` even for a huge compressed member.
fn listing_text_within(path: &Path, format: Format, limit: Duration) -> String {
    let start = Instant::now();
    let deadline = move || start.elapsed() > limit;
    let mut text = ListingText::new(LIST_MAX_ENTRIES, LIST_MAX_BYTES);
    let res = tzw_archive::for_each_entry(path, &deadline, &mut |e| {
        text.add(&e);
        Ok(tzw_archive::Flow::Continue)
    });
    let stopped = res.err().map(|e| {
        if tzw_archive::ArchiveError::is_cancelled(&e) {
            format!("stopped after {} s", limit.as_secs_f64())
        } else {
            e.to_string()
        }
    });
    text.finish(path, format, stopped)
}

// -- running the jobs ---------------------------------------------------------

/// Runs [`OpRequest::Pack`] / [`OpRequest::Unpack`] (see
/// [`super::run_request`]).
pub(super) fn run_archive(
    tree: &mut Tree,
    req: &OpRequest,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    match req {
        OpRequest::Pack {
            items,
            sources,
            out,
            format,
            overwrite,
        } => run_pack(
            tree, items, sources, out, *format, *overwrite, cancel, progress,
        ),
        OpRequest::Unpack {
            items,
            archives,
            dest,
            conflict,
        } => run_unpack(tree, items, archives, dest, *conflict, cancel, progress),
        _ => OpReport::default(),
    }
}

/// The entry `r` if it still names the file at `path`.
fn entry_at(tree: &Tree, r: FileRef, path: &Path) -> Option<(DirId, std::ffi::OsString)> {
    let f = tree.files(r.dir).get(r.idx)?;
    (tree.path(r.dir).join(&f.name) == path).then(|| (r.dir, f.name.clone()))
}

#[allow(clippy::too_many_arguments)]
fn run_pack(
    tree: &mut Tree,
    items: &[FileRef],
    sources: &[(PathBuf, PathBuf)],
    out: &Path,
    format: Format,
    overwrite: bool,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    let mut report = OpReport::default();
    let total = sources.len();
    // The files are ended only after the archive is in place: nothing is
    // packed before that.
    let mut started: HashSet<PathBuf> = HashSet::new();
    let res = tzw_archive::create_with(
        format,
        out,
        sources,
        &CreateOptions { overwrite },
        cancel,
        &mut |p| {
            started.insert(p.path.clone());
            progress(OpProgress {
                done: (p.entries as usize).saturating_sub(1),
                total,
                path: p.path.clone(),
                phase: Phase::Start,
            })
        },
    );
    let mut added: HashSet<PathBuf> = HashSet::new();
    // The files the archive left out are reported too; after an error or an
    // abort only the files that were started.
    let archived = res.is_ok();
    match res {
        Ok(rep) => {
            report.done = rep.added.len();
            report.skipped = rep.skipped.len();
            report.note_skips(rep.skipped.iter().map(|(_, why)| why.as_str()));
            added = rep.added.into_iter().collect();
            for (r, (src, _)) in items.iter().zip(sources) {
                if added.contains(src) {
                    if let Some((dir, name)) = entry_at(tree, *r, src) {
                        untag_entry(tree, dir, &name);
                    }
                }
            }
            add_dest_entry(tree, out, &HashSet::new());
        }
        Err(e) => {
            if !cancel.is_cancelled() {
                report.failed.push((out.to_path_buf(), e));
            }
        }
    }
    for (i, (src, _)) in sources.iter().enumerate() {
        if !started.contains(src) {
            if !archived {
                continue; // never reached
            }
            progress(OpProgress {
                done: i,
                total,
                path: src.clone(),
                phase: Phase::Start,
            });
        }
        progress(OpProgress {
            done: i + 1,
            total,
            path: src.clone(),
            phase: Phase::End {
                untag: added.contains(src),
            },
        });
    }
    report
}

fn run_unpack(
    tree: &mut Tree,
    items: &[FileRef],
    archives: &[PathBuf],
    dest: &Path,
    conflict: Conflict,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    let mut report = OpReport::default();
    if !dest.is_dir() {
        if let Err(e) = fs::create_dir_all(dest) {
            report.failed.push((dest.to_path_buf(), e));
            return report;
        }
    }
    let opts = ExtractOptions {
        conflict: to_archive_conflict(conflict),
        ..ExtractOptions::default()
    };
    let mut tops: Vec<PathBuf> = Vec::new();
    let mut seen_tops: HashSet<PathBuf> = HashSet::new();
    let mut entries_before = 0usize;
    for (r, archive) in items.iter().zip(archives) {
        if cancel.is_cancelled() {
            break;
        }
        let mut seen = 0usize;
        let mut untag = false;
        let mut report_phase = |done, path, phase| {
            progress(OpProgress {
                done,
                total: 0,
                path,
                phase,
            })
        };
        report_phase(entries_before, archive.clone(), Phase::Start);
        let res = tzw_archive::extract_with(archive, None, dest, &opts, cancel, &mut |p| {
            seen = p.entries as usize;
            // A member, not a source file: only the count and the name.
            report_phase(
                entries_before + seen,
                archive.join(&p.path),
                Phase::End { untag: false },
            );
        });
        entries_before += seen;
        match res {
            Ok(rep) => {
                let clean = rep.failed.is_empty() && rep.conflicts.is_empty();
                report.done += rep.files.len();
                report.skipped += rep.skipped.len();
                report.note_skips(rep.skipped.iter().map(|(_, why)| why.as_str()));
                report.conflicts.extend(
                    rep.conflicts
                        .iter()
                        .map(|p| (archive.join(p), dest.join(p))),
                );
                report
                    .failed
                    .extend(rep.failed.into_iter().map(|(p, e)| (dest.join(p), e)));
                for t in rep.top_level {
                    if seen_tops.insert(t.clone()) {
                        tops.push(t);
                    }
                }
                untag = clean;
                if clean {
                    if let Some((dir, name)) = entry_at(tree, *r, archive) {
                        untag_entry(tree, dir, &name);
                    }
                }
            }
            Err(e) => {
                if !cancel.is_cancelled() {
                    report.failed.push((archive.clone(), e));
                }
                // Top-level names are unknown after an error: refresh the
                // whole destination below.
                tops.push(PathBuf::from("*"));
            }
        }
        report_phase(entries_before, archive.clone(), Phase::End { untag });
    }
    refresh_dest(tree, dest, &tops);
    report
}

/// Brings the tree up to date with the destination: relogs `dest` itself
/// and, recursively, the directories the extraction wrote to (all of them
/// after an error), keeping every tag.
fn refresh_dest(tree: &mut Tree, dest: &Path, tops: &[PathBuf]) {
    let Some(d) = locate_dir(tree, dest) else {
        return;
    };
    if !tree.is_logged(d) {
        return;
    }
    if tops.iter().any(|t| t == Path::new("*")) {
        relog_keep_tags(tree, d, true);
        return;
    }
    relog_keep_tags(tree, d, false);
    let children: HashMap<std::ffi::OsString, DirId> = tree
        .children(d)
        .iter()
        .map(|c| (tree.dir_name(*c).to_os_string(), *c))
        .collect();
    for t in tops {
        if let Some(c) = children.get(t.as_os_str()) {
            relog_keep_tags(tree, *c, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_cycling() {
        assert_eq!(cycle_extension("/a/x.zip", true), "/a/x.tar");
        assert_eq!(cycle_extension("/a/x.TGZ", true), "/a/x.tar.xz");
        assert_eq!(cycle_extension("/a/x.zip", false), "/a/x.7z");
        assert_eq!(cycle_extension("/a/x", true), "/a/x.zip");
    }

    #[test]
    fn stems() {
        assert_eq!(stem(OsStr::new("a.txt")), b"a");
        assert_eq!(stem(OsStr::new(".bashrc")), b".bashrc");
        assert_eq!(stem(OsStr::new("a.tar.gz")), b"a.tar");
    }

    fn entry(name: &str, size: u64, mtime: SystemTime) -> ArchiveEntry {
        ArchiveEntry {
            path: PathBuf::from(name),
            size,
            mtime,
            is_dir: false,
            kind: EntryKind::File,
        }
    }

    /// The listing shows at most the entry cap and counts the rest
    /// (review C1).
    #[test]
    fn listing_caps_entries_and_counts_the_rest() {
        let mut t = ListingText::new(3, LIST_MAX_BYTES);
        for i in 0..5 {
            t.add(&entry(&format!("f{i}"), 1, UNIX_EPOCH));
        }
        let s = t.finish(Path::new("x.zip"), Format::Zip, None);
        assert!(s.contains("f2") && !s.contains("f3"), "{s}");
        assert!(s.contains("5 entries"), "{s}");
        assert!(s.contains("2 more entries not shown"), "{s}");
        // The totals count every entry.
        assert!(s.contains("5 files"), "{s}");
    }

    #[test]
    fn listing_caps_bytes() {
        let mut t = ListingText::new(LIST_MAX_ENTRIES, 4096);
        let long = "n".repeat(1500);
        for _ in 0..4 {
            t.add(&entry(&long, 1, UNIX_EPOCH));
        }
        assert_eq!(t.shown, 2);
        assert_eq!(t.not_shown, 2);
        assert!(t.body.len() <= 4096);
        let s = t.finish(Path::new("x.zip"), Format::Zip, None);
        assert!(s.contains("2 more entries not shown"), "{s}");
    }

    #[test]
    fn real_caps_are_the_reviewed_ones() {
        assert_eq!(LIST_MAX_ENTRIES, 100_000);
        assert_eq!(LIST_MAX_BYTES, 16 * 1024 * 1024);
    }

    /// Extreme sizes and times do not overflow (review M1).
    #[test]
    fn extreme_sizes_and_times() {
        let mut t = ListingText::new(10, LIST_MAX_BYTES);
        let far = UNIX_EPOCH.checked_add(Duration::from_secs(i64::MAX as u64));
        let past = UNIX_EPOCH.checked_sub(Duration::from_secs(i64::MAX as u64));
        for m in [far, past].into_iter().flatten() {
            t.add(&entry("big", u64::MAX, m));
            let _ = local_time(m);
        }
        t.add(&entry("big", u64::MAX, UNIX_EPOCH));
        let s = t.finish(Path::new("x.tar"), Format::Tar, None);
        assert!(s.contains(&u64::MAX.to_string()), "{s}");
    }

    /// V on a TAR.GZ with one huge member returns after the time limit,
    /// not after decompressing the member (review C2).
    #[test]
    fn listing_time_limit_applies_inside_a_member() {
        use std::io::Write as _;
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("huge.tar.gz");
        let mut enc = flate2::write::GzEncoder::new(
            fs::File::create(&p).unwrap(),
            flate2::Compression::fast(),
        );
        let size: u64 = 1 << 30;
        let mut h = [0u8; 512];
        h[..5].copy_from_slice(b"zeros");
        h[100..108].copy_from_slice(b"0000644\0");
        h[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
        h[136..148].copy_from_slice(b"00000000000\0");
        h[156] = b'0';
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        enc.write_all(&h).unwrap();
        let chunk = vec![0u8; 1 << 20];
        for _ in 0..1024 {
            enc.write_all(&chunk).unwrap();
        }
        enc.write_all(&[0u8; 1024]).unwrap();
        enc.finish().unwrap();

        let start = Instant::now();
        let s = listing_text_within(&p, Format::TarGz, Duration::from_millis(10));
        let took = start.elapsed();
        // Generous bound: a full decode of the member must not happen.
        assert!(took < Duration::from_secs(2), "took {took:?}");
        assert!(s.contains("Listing incomplete: stopped"), "{took:?} {s}");
        // At most the one member (a stall before its header lists none).
        assert!(
            s.contains("(TAR.GZ, 0 entries)") || s.contains("(TAR.GZ, 1 entries)"),
            "{s}"
        );
    }
}
