// SPDX-License-Identifier: GPL-3.0-or-later

//! Browsing an archive as a tree (Shift-F5, Alt-F5, Alt-Shift-F5 on an
//! archive in a File Window).
//!
//! # Where the archive lives
//! The archive's tree ([`crate::archive_tree`]) *replaces* the App's tree
//! for as long as it is open: [`App::tree`] and [`App::pane`] are the
//! archive's, so every window (Directory Window, Normal, Branch, Showall
//! and Global File Windows), tagging, the filter, sorting, the spell
//! search and the statistics work on it unchanged. Everything that belongs
//! to the real tree is parked in [`ArchiveSession`]: the tree with its
//! tags, the pane (window, directory, highlight, scroll, file list), the
//! inactive side of a Split Screen, the remembered places on the drives
//! and the queued logs. Leaving swaps it back (O(1)), so the real tree,
//! its tags and the highlight are exactly as they were.
//!
//! A Split Screen with the archive on one side is not offered: both sides
//! share one tree (tags are per side within it), so an archive side would
//! need a tree per side throughout the program and the renderer. Opening
//! an archive from a Split Screen parks the split with the rest (it comes
//! back on leaving), and the opposite side's directory is kept as the
//! default destination for extraction ([`App::archive_dest_default`]).
//!
//! Results that arrive for the real tree while the archive is open (a
//! background log, a mount, a changed mount list, queued logs) are applied
//! to the parked state ([`App::with_real_tree`]); the front end uses
//! [`App::real_tree`] for its jobs. They never touch an open extraction
//! prompt: its members are the archive's, not the disk's.
//!
//! Jobs started inside the archive (extraction, see `extract`) get the
//! real tree; the archive's tree stays on the screen and only shows the
//! progress. F2 (Browse) at the `To:` line of an extraction swaps the
//! real tree in while its window is open ([`ArchiveSession::browsing`]),
//! so it shows and reads the disk; closing it swaps the archive back.
//!
//! # The guard
//! While an archive is open only the commands of [`allowed_in_archive`]
//! run: moving, the windows, tagging, filter, sort, display, hidden files,
//! collapsing, help and quitting, and the ones `extract` gives a meaning
//! of their own: C / Ctrl-C / Alt-C (in the Directory Window C and Alt-C,
//! the keys of Compare there) extract, V views and O opens a member. That function has no `_` arm, so every
//! command (also a new one) is refused unless it is listed there; refused
//! commands say [`NOT_IN_ARCHIVE`]. F3 / Shift-F3 read the archive again
//! (keeping tags and the place). Esc in the Directory Window leaves the
//! archive (it has no other meaning there; in a File Window Esc still
//! closes the window first).
//!
//! # Settings
//! Ctrl-H inside the archive is the user's (persisted) preference and
//! carries over to the real tree on leaving. Filter, sort and display
//! format start as those of the real pane but changes made inside the
//! archive stay there: the real pane comes back as it was.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use tzw_archive::Format;

use super::split::Split;
use super::{beep, redraw, App, Effect, ListKey, Pane};
use crate::archive_tree::{self, ArchiveTree, Limits};
use crate::durable::Stamp;
use crate::keys::{Command, Key, KeyCode, Window};
use crate::tree::{DirId, Tree};
use crate::view::FileRef;

/// What a refused command says while an archive is open.
pub const NOT_IN_ARCHIVE: &str = "Not available inside an archive";

/// What an extraction says when the archive file is not the one read.
pub const ARCHIVE_CHANGED: &str =
    "The archive changed since it was opened; press F3 to read it again";

/// The archive file as it was read (see [`crate::durable::Stamp::content`]:
/// device, inode, file type, size and modification time); `None` if it
/// could not be read (then every extraction is refused).
fn archive_stamp(path: &Path) -> Option<Stamp> {
    std::fs::metadata(path)
        .ok()
        .map(|m| Stamp::content(&tzw_sys::Stat::from(&m)))
}

/// The state of the real tree while an archive is shown instead.
#[derive(Debug)]
struct Parked {
    tree: Tree,
    pane: Pane,
    list_key: Option<ListKey>,
    split: Option<Box<Split>>,
    drive_places: HashMap<DirId, DirId>,
    queued_logs: Vec<DirId>,
    treespec_collapsed: Vec<DirId>,
}

/// An open archive (see the module docs).
#[derive(Debug)]
pub(crate) struct ArchiveSession {
    /// The archive file.
    path: PathBuf,
    format: Format,
    /// Member paths of encrypted members.
    encrypted: HashSet<PathBuf>,
    /// Default destination for extraction: the opposite side's directory
    /// of a Split Screen when the archive was opened, else the archive's
    /// directory.
    dest: PathBuf,
    /// The hidden-files preference when the archive was opened.
    hidden_preference: bool,
    /// The archive's full path in the real tree, to highlight it again on
    /// leaving even if a log changed the list or renumbered directories.
    entry: PathBuf,
    /// The archive was opened from a Split Screen: `dest` is the opposite
    /// side's directory.
    from_split: bool,
    /// The archive file when it was read (opened, F3): extraction
    /// refuses another one.
    stamp: Option<Stamp>,
    parked: Parked,
    /// The Browse Window of an extraction's `To:` line is open: the real
    /// tree is swapped in and the archive's is in `parked`.
    browsing: bool,
    /// The copy V or O extract into, until their job starts.
    pending_copy: Option<super::extract::MemberCopy>,
    /// Copies handed to applications (O): removed on leaving.
    opened: Vec<super::extract::MemberCopy>,
}

/// True if `c` may run while an archive is open. No `_` arm: a new
/// command is refused until it is decided here.
pub(super) fn allowed_in_archive(c: &Command) -> bool {
    use Command::*;
    match c {
        // Moving and scrolling.
        Up
        | Down
        | Home
        | End
        | PageUp
        | PageDown
        | ScrollPageUp
        | ScrollPageDown
        | JumpLogged { .. }
        | ScrollLine(_)
        | ScrollEdge(_)
        | CenterRow
        | JumpTenth(_)
        | DirLeft
        | DirDown
        | NextSibling
        | PrevSibling
        | FirstSibling
        | LastSibling
        | Backspace
        | SpellSearch
        | SpellJump(_) => true,
        // The windows.
        OpenFiles(_) | OpenFilesTagged(_) | CloseFiles | Collapse(_) => true,
        // Tags (in the archive's tree only).
        Tag | Untag | TagAll | UntagAll | TagBranch(_) | InvertBranch | InvertMenu
        | InvertAllMenu | TagMenu | UntagMenu | TagsOnly => true,
        // What is shown and how.
        Filter | PreviousFilter | SortMenu | ToggleHidden | DisplayFormat | ExtColumn(_) => true,
        Quit => true,
        // The Extended Statistics window reads the tree only.
        Statistics => true,
        // F3 / Shift-F3 read the archive again (see `archive_command`).
        Refresh(_) => true,
        // Extraction (see `extract`): Copy in the File Windows, Compare
        // (the C keys of the Directory Window) extracts a branch; V and O
        // use a private copy of the member. Ctrl-O (Open of the tagged
        // files) is not offered.
        View | Copy(_) | Compare(_) => true,
        Open(tagged) => !tagged,
        // Reading or writing the disk, running programs, other trees.
        SearchTagged | Edit(_) | AltEdit | EditName(_) | Execute(_) | TerminalHere | OpenDir
        | CompareFiles(_) | LogBranch | Expand | Release | Log | PrevDrive | NextDrive
        | ReleaseDrive | Treespec | PreviousTreespec | Move(_) | Delete(_) | Rename(_)
        | MakeDir | DirRename | DirDelete | Prune | Graft | Mirror | CompareFilter
        | Attributes(_) | DirAttributes | NewDate(_) | Split | SwitchSide | Pack(_)
        | OpenArchive => false,
    }
}

impl App {
    // -- getters ----------------------------------------------------------------

    /// True while an archive is shown as the tree.
    pub fn in_archive(&self) -> bool {
        self.archive.is_some()
    }

    /// The open archive's file.
    pub fn archive_path(&self) -> Option<&Path> {
        self.archive.as_ref().map(|s| s.path.as_path())
    }

    /// The open archive's format.
    pub fn archive_format(&self) -> Option<Format> {
        self.archive.as_ref().map(|s| s.format)
    }

    /// The default destination for extracting from the open archive (see
    /// [`ArchiveSession`]).
    pub fn archive_dest_default(&self) -> Option<&Path> {
        self.archive.as_ref().map(|s| s.dest.as_path())
    }

    /// The tree of the disk: [`App::tree`], or the parked one while an
    /// archive is open. For the front end's logs and jobs.
    pub fn real_tree(&self) -> &Tree {
        match &self.archive {
            Some(s) if !s.browsing => &s.parked.tree,
            _ => &self.tree,
        }
    }

    /// The opposite side's directory if the archive was opened from a
    /// Split Screen.
    pub(super) fn archive_split_dest(&self) -> Option<&Path> {
        (self.archive.as_ref())
            .filter(|s| s.from_split)
            .map(|s| s.dest.as_path())
    }

    /// For a job started inside the archive: the real tree, a stand-in
    /// left parked (see `finish_job`).
    pub(super) fn take_real_tree(&mut self) -> Option<Tree> {
        let s = self.archive.as_mut().filter(|s| !s.browsing)?;
        let root = s.parked.tree.path(s.parked.tree.root());
        Some(std::mem::replace(&mut s.parked.tree, Tree::new(root)))
    }

    pub(super) fn set_pending_copy(&mut self, c: super::extract::MemberCopy) {
        if let Some(s) = self.archive.as_mut() {
            s.pending_copy = Some(c);
        }
    }

    pub(super) fn take_pending_copy(&mut self) -> Option<super::extract::MemberCopy> {
        self.archive.as_mut()?.pending_copy.take()
    }

    pub(super) fn keep_opened_copy(&mut self, c: super::extract::MemberCopy) {
        if let Some(s) = self.archive.as_mut() {
            s.opened.push(c);
        }
    }

    /// `Ok` if the archive file is still the one read when it was opened
    /// or last read with F3 (see [`archive_stamp`]); else
    /// [`ARCHIVE_CHANGED`] is said and nothing may be extracted.
    pub(super) fn check_archive_unchanged(&mut self) -> Result<(), Vec<Effect>> {
        let Some(s) = self.archive.as_ref() else {
            return Ok(());
        };
        let path = s.path.clone();
        let same = s.stamp.is_some_and(|st| {
            std::fs::metadata(&path).is_ok_and(|now| {
                let dir = path.parent().unwrap_or(Path::new("/"));
                st.holds(&tzw_sys::Stat::from(&now), &|| {
                    crate::durable::real_synthetic_inodes(dir)
                })
            })
        });
        if same {
            return Ok(());
        }
        self.set_message(ARCHIVE_CHANGED);
        Err(vec![Effect::Beep, Effect::Redraw])
    }

    /// Removes the copies of O (and one not started yet).
    pub(super) fn drop_archive_copies(&mut self) {
        if let Some(s) = self.archive.as_mut() {
            s.pending_copy = None;
            s.opened.clear();
        }
    }

    /// The member path of file `r` of the open archive (exact: see
    /// [`crate::archive_tree`]).
    pub fn archive_member(&self, r: FileRef) -> Option<PathBuf> {
        self.archive.as_ref()?;
        archive_tree::file_member_path(&self.tree, r)
    }

    /// The member path of directory `d` of the open archive (empty for
    /// the top: the whole archive).
    pub fn archive_dir_member(&self, d: DirId) -> Option<PathBuf> {
        self.archive.as_ref()?;
        ((d.0 as usize) < self.tree.dir_count())
            .then(|| archive_tree::dir_member_path(&self.tree, d))
    }

    /// What the plain extract key would take: in a File Window the
    /// highlighted file's member path, in the Directory Window the
    /// highlighted directory's (its branch; empty for the top). Empty
    /// outside an archive or with nothing highlighted.
    pub fn archive_highlighted_members(&self) -> Vec<PathBuf> {
        if self.archive.is_none() {
            return Vec::new();
        }
        match self.pane.window {
            Window::File(_) => self
                .current_file()
                .and_then(|r| self.archive_member(r))
                .into_iter()
                .collect(),
            _ => self.archive_dir_member(self.pane.dir).into_iter().collect(),
        }
    }

    /// The member paths of the tagged files listed in the current File
    /// Window (what Ctrl-C / Alt-C would take), in list order. Empty
    /// outside an archive or in the Directory Window.
    pub fn archive_tagged_members(&self) -> Vec<PathBuf> {
        if self.archive.is_none() || !matches!(self.pane.window, Window::File(_)) {
            return Vec::new();
        }
        (self.pane.files.iter())
            .filter(|r| (self.tree.files(r.dir).get(r.idx)).is_some_and(|f| self.tree.is_tagged(f)))
            .filter_map(|r| self.archive_member(*r))
            .collect()
    }

    /// True if the member at `member` is encrypted (cannot be extracted).
    pub fn archive_is_encrypted(&self, member: &Path) -> bool {
        self.archive
            .as_ref()
            .is_some_and(|s| s.encrypted.contains(member))
    }

    // -- opening and leaving -------------------------------------------------------

    /// Shift-F5 / Alt-F5 / Alt-Shift-F5: opens the highlighted archive as
    /// the tree. A file that is not an archive opens in the viewer
    /// (manual: what Alt-F5 does with one); RAR is refused.
    pub(super) fn open_archive_cmd(&mut self) -> Vec<Effect> {
        let Some(r) = self.current_file() else {
            return beep();
        };
        let path = self.file_path(r);
        let name = self.file_name(r);
        match tzw_archive::detect(&path) {
            Some(Format::Rar) => {
                self.set_message(format!(
                    "Cannot open {name}: RAR archives are not supported (no free RAR library)"
                ));
                return beep();
            }
            Some(_) => {}
            None => return vec![Effect::OpenViewer(path)],
        }
        // Taken before the read: a change while it reads is a change.
        let stamp = archive_stamp(&path);
        let at = match archive_tree::read(&path, &Limits::default()) {
            Ok(at) => at,
            Err(e) => {
                self.set_message(format!("Cannot open {name}: {e}"));
                return beep();
            }
        };
        let (dest, from_split) = match self.opposite_dirs() {
            Some((_, containing)) => (containing, true),
            None => (self.tree.path(r.dir), false),
        };
        let entry = path.clone();
        self.enter_archive(path, at, dest, entry);
        if let Some(s) = self.archive.as_mut() {
            s.from_split = from_split;
            s.stamp = stamp;
        }
        redraw()
    }

    /// Shows `at` instead of the real tree, which is parked.
    fn enter_archive(&mut self, path: PathBuf, mut at: ArchiveTree, dest: PathBuf, entry: PathBuf) {
        self.close_prompt();
        let message = at.summary();
        at.tree.set_show_hidden(self.tree.show_hidden());
        let root = at.tree.root();
        let pane = Pane {
            dir: root,
            window: Window::Dir,
            files: Vec::new(),
            file_row: 0,
            filter: self.pane.filter.clone(),
            filter_text: self.pane.filter_text.clone(),
            sort: self.pane.sort,
            tags_only: false,
            display: self.pane.display,
            scroll: 0,
            prompt: None,
            compare_filter: None,
        };
        let mut parked = Parked {
            tree: at.tree,
            pane,
            list_key: None,
            split: None,
            drive_places: HashMap::new(),
            queued_logs: Vec::new(),
            treespec_collapsed: Vec::new(),
        };
        self.swap_parked(&mut parked);
        self.archive = Some(Box::new(ArchiveSession {
            path,
            format: at.format,
            encrypted: at.encrypted,
            dest,
            hidden_preference: self.hidden_preference,
            entry,
            from_split: false,
            stamp: None,
            parked,
            browsing: false,
            pending_copy: None,
            opened: Vec::new(),
        }));
        self.refresh();
        self.set_message(message);
    }

    /// Leaves the open archive: the real tree comes back as it was (tags,
    /// window, highlight, Split Screen). False if no archive is open or a
    /// job runs.
    pub fn leave_archive(&mut self) -> bool {
        if self.archive.is_none() || self.is_busy() {
            return false;
        }
        // Whatever was open belongs to the archive's tree.
        self.close_browse();
        if self.viewed_copy.is_some() {
            self.close_viewer();
        }
        self.close_prompt();
        self.close_statistics();
        self.op_draft = None;
        self.drop_ask();
        let Some(mut s) = self.archive.take() else {
            return false;
        };
        self.swap_parked(&mut s.parked);
        let changed_preference = s.hidden_preference != self.hidden_preference;
        let entry = std::mem::take(&mut s.entry);
        drop(s);
        self.fix_pane_dir();
        if changed_preference {
            // Ctrl-H inside the archive is the user's choice for the disk
            // too.
            self.apply_show_hidden(self.hidden_preference);
        }
        self.refresh();
        // The archive's entry again (a log meanwhile may have moved it).
        if let Window::File(_) = self.pane.window {
            let tree = &self.tree;
            let found = (self.pane.files.iter()).position(|r| {
                (r.dir.0 as usize) < tree.dir_count()
                    && (tree.files(r.dir).get(r.idx))
                        .is_some_and(|f| tree.path(r.dir).join(&f.name) == entry)
            });
            if let Some(i) = found {
                self.pane.file_row = i;
                self.ensure_visible();
            }
        }
        true
    }

    /// Exchanges the App's tree state with `p` (see [`Parked`]); the
    /// statistics caches are dropped (they are keyed by generations,
    /// which mean nothing across trees).
    fn swap_parked(&mut self, p: &mut Parked) {
        std::mem::swap(&mut self.tree, &mut p.tree);
        std::mem::swap(&mut self.pane, &mut p.pane);
        std::mem::swap(&mut self.list_key, &mut p.list_key);
        std::mem::swap(&mut self.split, &mut p.split);
        std::mem::swap(&mut self.drive_places, &mut p.drive_places);
        std::mem::swap(&mut self.queued_logs, &mut p.queued_logs);
        std::mem::swap(&mut self.treespec_collapsed, &mut p.treespec_collapsed);
        *self.stats_cache.borrow_mut() = None;
        *self.statistics_cache.borrow_mut() = None;
    }

    /// Runs `f` on the real tree's state: directly without an archive,
    /// else with the parked state swapped in (and out again after). An
    /// open extraction (its prompts, its Browse Window) is the archive's:
    /// `f` does not see it, so a log or mount change cannot cancel it.
    pub(super) fn with_real_tree<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        let Some(mut s) = self.archive.take() else {
            return f(self);
        };
        let draft = self.op_draft.take();
        let ask = self.ask.take();
        let r = if s.browsing {
            // The real tree is in place already (with the Browse Window).
            let browse = self.browse.take();
            let r = f(self);
            if browse.is_some() {
                self.browse = browse;
                self.browse_show_cursor();
            }
            r
        } else {
            self.swap_parked(&mut s.parked);
            let r = f(self);
            self.swap_parked(&mut s.parked);
            r
        };
        self.op_draft = draft;
        self.ask = ask;
        self.archive = Some(s);
        r
    }

    /// F2 at an extraction's `To:` line: the real tree comes in for the
    /// Browse Window (with the prompt). False if not in an archive.
    pub(super) fn browse_swap_in(&mut self) -> bool {
        let Some(mut s) = self.archive.take() else {
            return false;
        };
        if !s.browsing {
            let prompt = self.pane.prompt.take();
            self.swap_parked(&mut s.parked);
            self.pane.prompt = prompt;
            s.browsing = true;
        }
        self.archive = Some(s);
        true
    }

    /// The Browse Window closed: the archive's tree comes back. False if
    /// it was not swapped in.
    pub(super) fn browse_swap_out(&mut self) -> bool {
        let Some(mut s) = self.archive.take() else {
            return false;
        };
        let was = s.browsing;
        if was {
            let prompt = self.pane.prompt.take();
            self.swap_parked(&mut s.parked);
            self.pane.prompt = prompt;
            s.browsing = false;
        }
        self.archive = Some(s);
        was
    }

    // -- keys ---------------------------------------------------------------------

    /// Keys with a meaning of their own in an archive, before the key
    /// table: Esc in the Directory Window leaves it.
    pub(super) fn archive_key(&mut self, k: Key) -> Option<Vec<Effect>> {
        let plain = !k.mods.ctrl && !k.mods.alt && !k.mods.shift;
        if self.archive.is_some()
            && self.pane.window == Window::Dir
            && plain
            && k.code == KeyCode::Esc
        {
            self.leave_archive();
            return Some(redraw());
        }
        None
    }

    /// A command in an archive: refused unless allowed; F3 reads the
    /// archive again. `None`: run it as usual.
    pub(super) fn archive_command(&mut self, c: &Command) -> Option<Vec<Effect>> {
        self.archive.as_ref()?;
        if !allowed_in_archive(c) {
            self.set_message(NOT_IN_ARCHIVE);
            return Some(vec![Effect::Beep, Effect::Redraw]);
        }
        let in_files = matches!(self.pane.window, Window::File(_));
        match c {
            Command::Refresh(_) => Some(self.reload_archive()),
            Command::Copy(scope) if in_files => Some(self.extract_cmd(*scope)),
            Command::Compare(paths) if !in_files => Some(self.extract_branch_cmd(*paths)),
            Command::Copy(_) | Command::Compare(_) => Some(beep()),
            Command::View if in_files => {
                Some(self.member_copy_cmd(super::extract::ExtractPurpose::View))
            }
            Command::Open(false) if in_files => {
                Some(self.member_copy_cmd(super::extract::ExtractPurpose::Open))
            }
            Command::View | Command::Open(_) => Some(beep()),
            _ => None,
        }
    }

    /// F3 in an archive: reads it again; tags (by member path), the
    /// window and the place (by member path) stay where they can.
    fn reload_archive(&mut self) -> Vec<Effect> {
        let Some(path) = self.archive_path().map(Path::to_path_buf) else {
            return Vec::new();
        };
        let stamp = archive_stamp(&path);
        let mut at = match archive_tree::read(&path, &Limits::default()) {
            Ok(at) => at,
            Err(e) => {
                self.set_message(format!("Cannot read {} again: {e}", self.shown_path(&path)));
                return vec![Effect::Beep, Effect::Redraw];
            }
        };
        let old = &self.tree;
        let side = old.tag_side();
        let mut tags: HashMap<PathBuf, u8> = HashMap::new();
        for d in old.attached_dirs() {
            for (idx, f) in old.files(d).iter().enumerate() {
                if f.tags != 0 {
                    if let Some(p) = archive_tree::file_member_path(old, FileRef { dir: d, idx }) {
                        tags.insert(p, f.tags);
                    }
                }
            }
        }
        let here = archive_tree::dir_member_path(old, self.pane.dir);
        let current = self
            .current_file()
            .and_then(|r| archive_tree::file_member_path(old, r));
        let new = &mut at.tree;
        new.set_show_hidden(self.tree.show_hidden());
        new.set_tag_side(side);
        for d in new.attached_dirs() {
            let hits: Vec<(usize, u8)> = (0..new.files(d).len())
                .filter_map(|idx| {
                    let p = archive_tree::file_member_path(new, FileRef { dir: d, idx })?;
                    tags.get(&p).map(|t| (idx, *t))
                })
                .collect();
            if !hits.is_empty() {
                let files = new.files_mut(d);
                for (idx, t) in hits {
                    files[idx].tags = t;
                }
            }
        }
        let dir = find_member_dir(new, &here);
        let message = at.summary();
        if let Some(s) = self.archive.as_mut() {
            s.encrypted = at.encrypted;
            s.format = at.format;
            s.stamp = stamp;
        }
        self.tree = at.tree;
        *self.stats_cache.borrow_mut() = None;
        self.pane.dir = dir;
        self.pane.files.clear();
        self.list_key = None;
        self.refresh();
        self.leave_empty_windows(true, false);
        if let Some(cur) = current {
            let tree = &self.tree;
            if let Some(i) = (self.pane.files.iter())
                .position(|r| archive_tree::file_member_path(tree, *r).as_ref() == Some(&cur))
            {
                self.pane.file_row = i;
                self.ensure_visible();
            }
        }
        self.set_message(message);
        redraw()
    }
}

/// The directory of `tree` at member path `p`, or the nearest one above.
fn find_member_dir(tree: &Tree, p: &Path) -> DirId {
    let mut cur = tree.root();
    for name in p.iter() {
        match tree
            .children(cur)
            .iter()
            .find(|c| tree.dir_name(**c) == name)
        {
            Some(c) => cur = *c,
            None => break,
        }
    }
    cur
}
