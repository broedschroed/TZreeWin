// SPDX-License-Identifier: GPL-3.0-or-later

//! Application state and key handling (manual 1.3, 1.7.1, 2.2 to 2.7).
//!
//! [`App::handle_key`] looks the key up in the static [`KeyMap`] and runs the
//! [`Command`]; while a prompt or menu is open, keys go to the prompt
//! instead. Side effects the core cannot perform itself (quitting, logging,
//! file operations, opening the viewer) are returned as [`Effect`]s.
//!
//! Submodules: `nav` (highlight movement, spell search jumps), `tagging`
//! (tags, Tags-Only), `prompt` (filter, spell search prompt and the one-key
//! menus), `treespec` (Treespec navigation), `fileops` (Copy, Move, Delete,
//! Rename prompts, [`OpRequest`] and the busy state while one runs),
//! `viewer` (the internal viewer window), `split` (Split Screen, the
//! inactive side), `statistics` (the Extended Statistics window).

mod archive;
mod archive_session;
#[cfg(test)]
mod ask_tests;
mod attributes;
mod browse;
mod compare;
mod comparefilter;
mod dirops;
mod drives;
mod extract;
mod fileops;
mod help;
mod hidden;
mod histwin;
mod launch;
mod nav;
mod newdate;
pub(crate) mod prompt;
mod refresh;
mod split;
mod statistics;
mod tagging;
mod treespec;
mod viewer;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use crate::filter::{Date, Filter};
use crate::input::{History, InputLine};
use crate::keys::{Command, Key, KeyMap, Window};
use crate::localtime::Zone;
use crate::ops::OpKind;
use crate::tree::{log_dir, CancelToken, LogOptions};
use crate::tree::{DirId, Tree};
use crate::view::{
    collect_files, stats, stats_for, DisplayMode, FileRef, Sort, SortKey, Stats, WindowKind,
    EXT_DEFAULT, EXT_MAX,
};

pub use archive_session::{ARCHIVE_CHANGED, NOT_IN_ARCHIVE};
pub use browse::Browse;
pub use comparefilter::{
    content_opens, parse_tolerance, run_content, CompareFilterState, ContentPlan, FilterChoice,
    FilterOption, NameScope, NO_MATCH,
};
pub use drives::{LogEntry, LogEntryKind, LogList};
pub use extract::{ExtractPlan, ExtractPurpose, MEMBER_CAP};
pub use fileops::{
    op_summary, run_request, AskMark, AskThen, Notice, OpRequest, RenameSpec, ASK_EACH_LABEL,
    STALE_MSG,
};
pub use help::HelpTopic;
pub use histwin::HistoryRow;
pub use launch::{LaunchKind, LaunchRequest};
pub use prompt::{PathMode, Prompt, PromptKind, ASK_EACH_MENU, RUN_MENU};
pub use split::Side;
pub use statistics::DriveStats;

/// Shift-F1.
const ABOUT: &str = concat!(
    "TZreeWin ",
    env!("CARGO_PKG_VERSION"),
    "  -  GPL-3.0-or-later, no warranty  -  not connected with ZTreeWin"
);

/// What the caller (GUI) has to do after a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// State changed; repaint.
    Redraw,
    /// Leave the program.
    Quit,
    /// Invalid key or input.
    Beep,
    /// Log this directory and its whole branch (in the background).
    StartLog(DirId),
    /// Log one level of this directory (a new drive, or a directory on a
    /// network drive) in the background and install it with
    /// [`App::install_level`].
    LogDrive(DirId),
    /// List the volumes and shares (L): the front end asks its
    /// [`crate::volumes::VolumeService`] and gives the list to
    /// [`App::set_volumes`].
    ListVolumes,
    /// Mount this (asynchronously); the result goes to
    /// [`App::mount_finished`]. The request may hold a password: it is
    /// never printed (its `Debug` leaves it out).
    Mount(crate::volumes::MountRequest),
    /// Unmount what is mounted at `path` (never by force); the result goes
    /// to [`App::unmount_finished`].
    Unmount { path: PathBuf, name: String },
    /// Run a file operation (Copy, Move, Delete, Rename), see
    /// [`run_request`], [`App::take_tree_for_job`] and [`App::finish_job`].
    StartOp(OpRequest),
    /// F1: show the manual at this topic.
    OpenManual(HelpTopic),
    /// Start a program (Open, Edit).
    Launch(LaunchRequest),
    /// Open the viewer on this file: the front end calls
    /// [`App::open_viewer`].
    OpenViewer(PathBuf),
    /// Put this text on the clipboard (viewer F4 / F5 in Line mode).
    Clipboard(String),
}

/// The highlight of the current pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    /// Row in the active list: directory rows ([`App::dir_rows`]) in the
    /// directory window, [`App::visible_files`] in a file window.
    pub row: usize,
    /// The current directory (the highlighted one in the directory window).
    pub dir: DirId,
    /// The highlighted file (file windows only).
    pub file: Option<FileRef>,
}

/// One side of the screen. The active side is [`App::pane`]; in a Split
/// Screen the inactive side is [`App::inactive_pane`] (manual 1.8).
#[derive(Debug, Clone)]
pub struct Pane {
    /// Current directory (highlighted in the directory window).
    pub dir: DirId,
    pub window: Window,
    /// Cached file list of the window (the small file window of `dir` while
    /// in the directory window). Recomputed on window, directory, filter,
    /// sort and Tags-Only changes, not on tagging (manual 1.7.1: untagged
    /// files stay listed in Tags-Only mode until a refresh). See
    /// [`App::refresh`] for when a refresh actually recomputes it.
    pub files: Vec<FileRef>,
    /// Highlighted row in `files` (file windows).
    pub file_row: usize,
    pub filter: Filter,
    /// Source text of `filter` (for F4 recall), `*.*` by default.
    pub filter_text: String,
    pub sort: Sort,
    pub tags_only: bool,
    /// The file window's display format (Alt-F).
    pub display: DisplayMode,
    /// First visible row of the active list.
    pub scroll: usize,
    /// Open prompt or menu, if any.
    pub prompt: Option<Prompt>,
    /// The active Compare filter (Alt-D): `files` is a reduced list.
    pub compare_filter: Option<CompareFilterState>,
}

impl Pane {
    /// A file window with nothing to list becomes the directory window; true
    /// if it did. The caller brings `files` up to date.
    fn leave_if_empty(&mut self) -> bool {
        if !matches!(self.window, Window::File(_)) || !self.files.is_empty() {
            return false;
        }
        self.window = Window::Dir;
        self.tags_only = false;
        self.file_row = 0;
        self.scroll = 0;
        true
    }
}

/// History lists kept by the app (persistence is the caller's concern).
#[derive(Debug, Clone, Default)]
pub struct Histories {
    pub filter: History,
    pub treespec: History,
    pub spell: History,
    /// Copy/Move destinations.
    pub dest: History,
    /// Rename masks and find-and-replace strings.
    pub rename: History,
    /// Copy/Move "as:" names and masks.
    pub copy_as: History,
    /// Viewer search strings.
    pub view_search: History,
    /// File names of the directory window's Edit.
    pub edit: History,
    /// "Open with" command lines.
    pub open_with: History,
    /// Mode inputs of the Attributes command.
    pub attributes: History,
    /// Input lines of the New date command.
    pub newdate: History,
    /// Directories logged with L.
    pub log: History,
    /// Second directories of C / Alt-C.
    pub compare: History,
    /// Second files of J / Alt-J.
    pub compare_files: History,
}

/// Default number of visible rows until the GUI reports the real size.
const DEFAULT_PAGE_ROWS: usize = 20;

/// The application state.
#[derive(Debug)]
pub struct App {
    tree: Tree,
    keymap: KeyMap,
    pane: Pane,
    /// Fixed date for `TODAY` (tests); `None`: the clock in [`App::zone`].
    today: Option<Date>,
    /// Where calendar dates of files and of `TODAY` come from.
    zone: Zone,
    page_rows: usize,
    histories: Histories,
    /// The two most recently used filters other than `*.*`, newest first
    /// (Ctrl-F).
    recent_filters: Vec<(String, Option<bool>)>,
    /// What the last entered filter line said about case (kept across runs).
    filter_case: bool,
    /// See [`App::ext_width`].
    ext_width: usize,
    /// One-line status message for the renderer, cleared by the next key.
    message: Option<String>,
    /// Last [`App::scope_stats`] result with the inputs it was computed
    /// from.
    stats_cache: RefCell<Option<StatsCache>>,
    /// Inputs [`Pane::files`] was last computed from (see
    /// [`App::refresh`]); `None` forces the next refresh to rebuild.
    list_key: Option<ListKey>,
    /// Number of list rebuilds so far (test hook, see
    /// [`App::list_rebuilds`]).
    list_rebuilds: u64,
    /// File operation command between its key and its request.
    op_draft: Option<fileops::OpDraft>,
    /// The open per-file questions of a command (see `AskEach`).
    ask: Option<fileops::AskEach>,
    /// Ctrl-D asks for each tagged file (F4 in its prompt, per session).
    ask_each: bool,
    /// Skipped by the questions, for the message after the job.
    ask_skipped: usize,
    /// F4 in the Rename prompt: ask for each new name (this command only).
    rename_preview: bool,
    /// Directory command between its key and its request.
    dir_draft: Option<dirops::DirDraft>,
    /// Tab / Ctrl-Tab case state of the open Rename / DirRename prompt.
    case_edit: Option<crate::casing::CaseEdit>,
    /// The open Browse Window.
    browse: Option<Box<browse::Browse>>,
    /// The last directory picked in it.
    browse_last: Option<PathBuf>,
    /// The drive the open Extended Statistics window looks at.
    statistics: Option<DirId>,
    /// Its figures as last computed.
    statistics_cache: RefCell<Option<statistics::DriveCache>>,
    /// Attributes command between its key and its request.
    attr_draft: Option<attributes::AttrDraft>,
    /// New date command between its key and its request.
    date_draft: Option<newdate::DateDraft>,
    /// The last line New date accepted, with its mode (F5).
    last_date: Option<(String, crate::newdate::Mode)>,
    /// The home directory, which Prune and Graft never touch.
    home: Option<PathBuf>,
    /// Files waiting for the answer of an Open/Edit prompt.
    pending_launch: Vec<PathBuf>,
    /// Programs waiting for the answer of the Run question.
    pending_run: Vec<PathBuf>,
    /// J / Alt-J between the key and the answer.
    compare_files: Option<launch::CompareDraft>,
    /// Set while the tree is out on a job (busy state).
    job: Option<fileops::JobState>,
    /// Raw paths of accepted destinations by their displayed text, so a
    /// history entry of a non-UTF-8 path still means that path (in memory
    /// only; persisted history is text).
    raw_dests: HashMap<String, PathBuf>,
    /// See [`App::take_notice`].
    notice: Option<Notice>,
    /// The open viewer; while set, [`App::window`] is `Window::Viewer`
    /// and keys go to it. The pane keeps its window underneath.
    viewer: Option<Box<crate::viewer::Viewer>>,
    /// Search strings and settings of the last viewer session.
    viewer_search: Option<crate::viewer::SearchState>,
    /// Text last put on the clipboard (F5 appends to it).
    clipboard: String,
    /// The inactive side while the screen is split (manual 1.8).
    split: Option<Box<split::Split>>,
    /// The temporary archive listing shown in the viewer (manual 3.8.7).
    listing: Option<archive::Listing>,
    /// The archive shown as the tree, with the real tree's state parked
    /// (see `archive_session`).
    archive: Option<Box<archive_session::ArchiveSession>>,
    /// The private copy of an archive member the viewer shows (V).
    viewed_copy: Option<extract::MemberCopy>,
    /// Effects of the last job for the front end (see
    /// [`App::take_after_job`]).
    after_job: Vec<Effect>,
    /// See [`App::hidden_preference`].
    hidden_preference: bool,
    /// Where the highlight was on each drive (by its top) when it was
    /// left.
    drive_places: HashMap<DirId, DirId>,
    /// The volumes and shares as the front end last listed them.
    volumes: Vec<crate::volumes::Volume>,
    /// The L list while the L prompt is open.
    log_list: Option<LogList>,
    /// What is being mounted (shown form), until its result comes.
    pending_mount: Option<String>,
    /// Alt-R on a drive that can be unmounted: the drive, the mount point
    /// and its name, while the question is open.
    release_unmount: Option<(DirId, PathBuf, String)>,
    /// Directories on network drives to be read one level in the
    /// background (see [`App::take_queued_logs`]).
    queued_logs: Vec<DirId>,
    /// The collapsed directories as the Treespec prompt found them (Esc
    /// collapses them again).
    treespec_collapsed: Vec<DirId>,
    /// The criteria last used by C (`[0]`) and Alt-C (`[1]`), for this
    /// session.
    compare_criteria: [crate::compare::Criteria; 2],
    /// The time tolerance of the comparisons (from the configuration).
    compare_tol: crate::compare::Tolerance,
}

/// Everything [`Pane::files`] depends on. The tag generation only matters
/// in Tags-Only mode (tags change neither membership nor order otherwise).
#[derive(Debug, Clone, PartialEq)]
struct ListKey {
    structure_generation: u64,
    tag_generation: Option<u64>,
    kind: WindowKind,
    dir: DirId,
    filter: Filter,
    tags_only: bool,
    sort: Sort,
}

#[derive(Debug)]
struct StatsCache {
    tree_generation: u64,
    kind: WindowKind,
    dir: DirId,
    filter: Filter,
    stats: (Stats, Stats),
}

impl App {
    pub fn new(tree: Tree) -> App {
        let root = tree.root();
        let mut app = App {
            tree,
            keymap: KeyMap::default(),
            pane: Pane {
                dir: root,
                window: Window::Dir,
                files: Vec::new(),
                file_row: 0,
                filter: Filter::all(),
                filter_text: "*.*".into(),
                sort: Sort {
                    key: SortKey::Name,
                    ascending: true,
                },
                tags_only: false,
                display: DisplayMode::default(),
                scroll: 0,
                prompt: None,
                compare_filter: None,
            },
            today: None,
            zone: Zone::Local,
            page_rows: DEFAULT_PAGE_ROWS,
            histories: Histories::default(),
            recent_filters: Vec::new(),
            filter_case: false,
            ext_width: EXT_DEFAULT,
            message: None,
            stats_cache: RefCell::new(None),
            list_key: None,
            list_rebuilds: 0,
            op_draft: None,
            dir_draft: None,
            case_edit: None,
            ask: None,
            ask_each: true,
            rename_preview: false,
            ask_skipped: 0,
            attr_draft: None,
            date_draft: None,
            last_date: None,
            browse: None,
            browse_last: None,
            statistics: None,
            statistics_cache: RefCell::new(None),
            home: std::env::var_os("HOME").map(PathBuf::from),
            pending_launch: Vec::new(),
            pending_run: Vec::new(),
            compare_files: None,
            job: None,
            raw_dests: HashMap::new(),
            notice: None,
            viewer: None,
            viewer_search: None,
            clipboard: String::new(),
            split: None,
            listing: None,
            archive: None,
            viewed_copy: None,
            after_job: Vec::new(),
            hidden_preference: true,
            drive_places: HashMap::new(),
            volumes: Vec::new(),
            log_list: None,
            pending_mount: None,
            release_unmount: None,
            queued_logs: Vec::new(),
            treespec_collapsed: Vec::new(),
            compare_criteria: Default::default(),
            compare_tol: Default::default(),
        };
        app.refresh();
        app
    }

    // -- plain getters for the renderer ------------------------------------

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// Mutable access to the tree, e.g. to apply a relog or the result of
    /// a file operation. Call [`App::refresh`] afterwards; it rebuilds the
    /// file list only if the change can affect it.
    pub fn tree_mut(&mut self) -> &mut Tree {
        &mut self.tree
    }

    /// Installs `sub`, a separately logged tree of directory `at`, into the
    /// App's tree (see [`Tree::graft`]) and refreshes. An open Copy/Move/
    /// Delete/Rename prompt is cancelled with a message (its file references
    /// would be stale). If the current
    /// directory vanished with the relog, the highlight moves to its nearest
    /// ancestor that still exists.
    ///
    /// A log during which a mount at, above or below `at` came, went or was
    /// replaced is discarded (it may have read another filesystem than the
    /// one there now); false then, and if `at` is gone.
    ///
    /// While an archive is open, the log goes to the parked real tree.
    pub fn install_log(&mut self, at: DirId, sub: Tree) -> bool {
        if self.in_archive() {
            return self.with_real_tree(|app| app.install_log(at, sub));
        }
        if !self.log_still_valid(at, &sub) {
            return false;
        }
        self.cancel_stale_draft();
        self.tree.graft(at, sub);
        self.set_dir(self.pane.dir);
        // The highlight of an open Browse Window may have vanished.
        self.browse_show_cursor();
        true
    }

    /// True if `sub`, a log of `at`, may be installed: `at` is still in
    /// the tree and the mounts around it are those the log started with.
    fn log_still_valid(&mut self, at: DirId, sub: &Tree) -> bool {
        if !self.tree.is_attached(at) {
            // Its drive was released meanwhile.
            return false;
        }
        self.mounts_now();
        if !self.tree.is_attached(at) {
            return false;
        }
        let path = self.tree.path(at);
        let paths = [
            self.tree.mounts().real_as_far_as_possible(&path),
            path.clone(),
        ];
        let changed = self.tree.mounts().changed_since(sub.mounts());
        if let Some(m) = crate::mounts::touches(&changed, &paths) {
            self.set_message(format!(
                "Log of {} discarded: the mount at {} changed while it ran",
                path.display(),
                m.display()
            ));
            return false;
        }
        true
    }

    /// Installs `sub`, a log of one level of `at` (a new drive), like
    /// [`App::install_log`], but what is known below the subdirectories of
    /// `at` stays (see [`Tree::graft_level`]).
    pub fn install_level(&mut self, at: DirId, sub: Tree) -> bool {
        if self.in_archive() {
            return self.with_real_tree(|app| app.install_level(at, sub));
        }
        if !self.log_still_valid(at, &sub) {
            return false;
        }
        self.cancel_stale_draft();
        self.tree.graft_level(at, sub);
        self.set_dir(self.pane.dir);
        self.browse_show_cursor();
        true
    }

    /// Puts the App into a safe state after an internal error (a panic
    /// caught by the front end): closes the viewer (and an archive
    /// listing), any prompt or menu and a pending command draft, moves the
    /// current directory to an attached one and rebuilds the file list
    /// from scratch (not while busy: the job's end does that). The tree itself is left alone (the caller relogs it).
    pub fn reset_after_error(&mut self) {
        // An open archive is left: the real tree comes back.
        self.leave_archive();
        self.close_browse();
        self.close_statistics();
        self.close_viewer();
        self.close_prompt();
        self.op_draft = None;
        self.drop_ask();
        self.ask_skipped = 0;
        self.rename_preview = false;
        self.dir_draft = None;
        self.attr_draft = None;
        self.date_draft = None;
        if self.is_busy() {
            // The tree is out on a job; finish_job rebuilds the lists.
            return;
        }
        self.pane.dir = self.tree.nearest_visible(self.pane.dir);
        self.pane.file_row = 0;
        self.pane.scroll = 0;
        self.list_key = None;
        *self.stats_cache.borrow_mut() = None;
        self.refresh();
    }

    /// Number of times the visible file list was recomputed (test hook for
    /// [`App::refresh`]'s cache; not part of the stable API).
    #[doc(hidden)]
    pub fn list_rebuilds(&self) -> u64 {
        self.list_rebuilds
    }

    pub fn pane(&self) -> &Pane {
        &self.pane
    }

    /// Cells of the extension column in the file windows of both sides, the
    /// dot included; 0: no column, names are shown whole.
    pub fn ext_width(&self) -> usize {
        self.ext_width
    }

    /// Sets [`App::ext_width`]: 0 or `2..=EXT_MAX`.
    pub fn set_ext_width(&mut self, w: usize) {
        self.ext_width = if w == 0 { 0 } else { w.clamp(2, EXT_MAX) };
    }

    /// Shift-Left / Shift-Right: the column one cell wider or narrower. The
    /// narrowest column is 2 cells, the step below it is none.
    fn move_ext_column(&mut self, wider: bool) -> Vec<Effect> {
        let w = self.ext_width;
        self.set_ext_width(match (wider, w) {
            (true, 0) => 2,
            (true, _) => w + 1,
            (false, 0..=2) => 0,
            (false, _) => w - 1,
        });
        redraw()
    }

    /// The window receiving keys: `Window::Viewer` while the viewer is
    /// open, else the pane's window.
    pub fn window(&self) -> &Window {
        if self.viewer.is_some() {
            &Window::Viewer
        } else {
            &self.pane.window
        }
    }

    pub fn filter(&self) -> &Filter {
        &self.pane.filter
    }

    /// Files listed in the current window (see [`Pane::files`]).
    pub fn visible_files(&self) -> &[FileRef] {
        &self.pane.files
    }

    /// Totals of [`App::visible_files`]. Entries made stale by a relog
    /// before the next [`App::refresh`] are skipped.
    pub fn stats(&self) -> Stats {
        if self.tree_is_away() {
            return Stats::default();
        }
        let valid: Vec<FileRef> = self
            .pane
            .files
            .iter()
            .filter(|r| r.idx < self.tree.files(r.dir).len())
            .copied()
            .collect();
        stats(&self.tree, &valid)
    }

    /// Statistics of the current window's scope (manual 1.6.1):
    /// `(all files, files matching the filter)`. The Directory Window uses
    /// the whole tree (DISK statistics), a file window its own scope; Tags-
    /// Only does not apply. Cached until the tree (see
    /// [`Tree::generation`]), the window kind, the directory or the filter
    /// changes, so repaints and scrolling cost nothing.
    pub fn scope_stats(&self) -> (Stats, Stats) {
        if self.tree_is_away() {
            return (Stats::default(), Stats::default());
        }
        let kind = match self.pane.window {
            Window::File(k) => k,
            _ => WindowKind::Showall,
        };
        // Normal and Branch depend on the directory; Showall/Global do not.
        let dir = match kind {
            WindowKind::Normal | WindowKind::Branch => self.pane.dir,
            _ => self.tree.root(),
        };
        let gen = self.tree.generation();
        let mut cache = self.stats_cache.borrow_mut();
        if let Some(c) = cache.as_ref() {
            if c.tree_generation == gen
                && c.kind == kind
                && c.dir == dir
                && c.filter == self.pane.filter
            {
                return c.stats;
            }
        }
        let stats = stats_for(&self.tree, kind, dir, &self.pane.filter, false);
        *cache = Some(StatsCache {
            tree_generation: gen,
            kind,
            dir,
            filter: self.pane.filter.clone(),
            stats,
        });
        stats
    }

    /// Open text prompt: its label and input line.
    pub fn input(&self) -> Option<(String, &InputLine)> {
        self.pane
            .prompt
            .as_ref()
            .filter(|p| p.is_text())
            .map(|p| (p.label(), &p.line))
    }

    /// True while the text of the open input line is selected (typing
    /// replaces it).
    pub fn prompt_selected(&self) -> bool {
        self.pane.prompt.as_ref().is_some_and(|p| p.selected)
    }

    /// Open prompt or one-key menu.
    pub fn prompt(&self) -> Option<&Prompt> {
        self.pane.prompt.as_ref()
    }

    /// True while the open rename line can change case with Tab (a single
    /// file or directory, not a mask for tagged files).
    pub fn case_edit_active(&self) -> bool {
        self.case_edit.is_some()
    }

    pub fn cursor(&self) -> Cursor {
        match self.pane.window {
            Window::File(_) => Cursor {
                row: self.pane.file_row,
                dir: self.pane.dir,
                file: self.pane.files.get(self.pane.file_row).copied(),
            },
            _ => Cursor {
                row: self.dir_row(),
                dir: self.pane.dir,
                file: None,
            },
        }
    }

    /// The directories of the Directory Window in display order (depth
    /// first, children sorted; nothing below a collapsed one).
    pub fn dir_rows(&self) -> Vec<DirId> {
        self.tree.shown_dirs_of(self.tree.root())
    }

    /// Status message shown on the message line, if any.
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// Shows `msg` on the message line until the next key or
    /// [`App::clear_message`].
    pub fn set_message(&mut self, msg: impl Into<String>) {
        self.message = Some(msg.into());
    }

    pub fn clear_message(&mut self) {
        self.message = None;
    }

    pub fn histories(&self) -> &Histories {
        &self.histories
    }

    pub fn set_histories(&mut self, histories: Histories) {
        // Ctrl-F toggles between the two most recent filters.
        self.recent_filters = histories
            .filter
            .entries()
            .iter()
            .rev()
            .filter(|t| *t != "*.*")
            .take(2)
            // From an earlier run: with the case setting of this one.
            .map(|t| (t.clone(), None))
            .collect();
        self.histories = histories;
    }

    /// What F2 of the filter line is set to (to be stored across runs).
    pub fn filter_case(&self) -> bool {
        self.filter_case
    }

    /// At start, from the stored setting.
    pub fn set_filter_case(&mut self, case_sensitive: bool) {
        self.filter_case = case_sensitive;
    }

    pub fn histories_mut(&mut self) -> &mut Histories {
        &mut self.histories
    }

    /// The home directory, which (with its ancestors) is never pruned or
    /// grafted (default: `$HOME` at [`App::new`]).
    pub fn set_home_dir(&mut self, home: Option<PathBuf>) {
        self.home = home;
    }

    /// The date `TODAY` in a filter means: the current date in
    /// [`App::zone`], unless fixed with [`App::set_today`].
    pub fn today(&self) -> Date {
        self.today.unwrap_or_else(|| self.zone.today())
    }

    /// Fixes the date used for `TODAY` in filters (default: the clock,
    /// read whenever a filter is applied or the list is refreshed).
    pub fn set_today(&mut self, today: Date) {
        self.today = Some(today);
    }

    /// Where calendar dates of files come from (filter, suggestions,
    /// `TODAY`). Default: [`Zone::Local`].
    pub fn zone(&self) -> Zone {
        self.zone
    }

    pub fn set_zone(&mut self, zone: Zone) {
        self.zone = zone;
    }

    pub fn page_rows(&self) -> usize {
        self.page_rows
    }

    /// Number of visible rows of the active list (for paging and scrolling).
    pub fn set_page_rows(&mut self, rows: usize) {
        if self.browse.is_some() {
            // The lists of the main window keep their size and scrolling.
            self.set_browse_page_rows(rows);
            return;
        }
        self.page_rows = rows.max(1);
        if !self.tree_is_away() {
            self.ensure_visible();
        }
    }

    /// Brings the file list up to date (e.g. after the tree changed),
    /// keeping the highlighted file if it is still listed.
    ///
    /// The list is only recomputed if one of its inputs changed since the
    /// last computation: the tree structure ([`Tree::structure_generation`]),
    /// the tags in Tags-Only mode ([`Tree::tag_generation`]), the window
    /// kind, the directory, the filter, Tags-Only or the sort order.
    /// Otherwise this only clamps the highlight and the scroll offset, so it
    /// is cheap to call after every key.
    ///
    /// In a Split Screen the inactive side's list is rebuilt too if the
    /// tree structure changed (its directory falls back to the nearest
    /// existing ancestor if it vanished).
    pub fn refresh(&mut self) {
        self.refresh_active();
        self.refresh_inactive_if_stale();
    }

    /// Called by the GUI's clock (every second): follows midnight with a
    /// `TODAY` filter (see [`App::follow_today`]); true if the screen must
    /// be drawn again. Waits while an operation runs or a prompt is open.
    pub fn tick(&mut self) -> bool {
        if self.pane.prompt.is_some() {
            return false;
        }
        self.follow_today()
    }

    /// If the active filter uses `TODAY` and the date has changed since it
    /// was resolved: resolves it with the new date, rebuilds the list and
    /// says so on the message line (also that a Compare filter ended).
    /// True if the list changed or a Compare filter ended.
    fn follow_today(&mut self) -> bool {
        if self.is_busy() {
            return false;
        }
        let Some(was) = self.pane.filter.today() else {
            return false;
        };
        let today = self.today();
        if today == was {
            return false;
        }
        let before = self.pane.files.clone();
        let had_compare = self.pane.compare_filter.is_some();
        self.refresh();
        let compare_ended = had_compare && self.pane.compare_filter.is_none();
        if self.pane.files == before && !compare_ended {
            return false;
        }
        let date = format!("{:04}-{:02}-{:02}", today.y, today.m, today.d);
        self.set_message(if compare_ended {
            format!("New day: TODAY in the filter is now {date}; the Compare filter has ended")
        } else {
            format!("New day: TODAY in the filter is now {date}; the list has changed")
        });
        true
    }

    /// [`App::refresh`] for the active side only.
    fn refresh_active(&mut self) {
        if self.is_busy() {
            return; // the tree is a placeholder
        }
        // A filter with `TODAY` follows the date (also between keys:
        // [`App::tick`]).
        if let Some(was) = self.pane.filter.today() {
            let today = self.today();
            if today != was {
                self.pane.filter.rebase_today(today);
            }
        }
        self.sync_drive();
        // Whatever led here (Treespec, a drive switch, the start): the
        // Directory Window shows its current directory.
        if self.pane.window == Window::Dir && (self.pane.dir.0 as usize) < self.tree.dir_count() {
            self.tree.reveal(self.pane.dir);
        }
        let (kind, tags_only) = match self.pane.window {
            Window::File(k) => (k, self.pane.tags_only),
            _ => (WindowKind::Normal, false),
        };
        let structure_generation = self.tree.structure_generation();
        let tag_generation = tags_only.then(|| self.tree.tag_generation());
        // The Compare filter belongs to the windows of several directories.
        let filter_out_of_place = self.pane.compare_filter.is_some()
            && !matches!(self.pane.window, Window::File(k) if k != WindowKind::Normal);
        let unchanged = !filter_out_of_place
            && self.list_key.as_ref().is_some_and(|k| {
                k.structure_generation == structure_generation
                    && k.tag_generation == tag_generation
                    && k.kind == kind
                    && k.dir == self.pane.dir
                    && k.tags_only == tags_only
                    && k.sort == self.pane.sort
                    && k.filter == self.pane.filter
            });
        if unchanged {
            let len = self.pane.files.len();
            self.pane.file_row = self.pane.file_row.min(len.saturating_sub(1));
        } else {
            self.rebuild_list(kind, tags_only);
            self.list_key = Some(ListKey {
                structure_generation,
                tag_generation,
                kind,
                dir: self.pane.dir,
                filter: self.pane.filter.clone(),
                tags_only,
                sort: self.pane.sort,
            });
        }
        self.ensure_visible();
    }

    /// Empties the file list (no highlighted file to keep); the next
    /// [`App::refresh`] rebuilds it.
    fn clear_list(&mut self) {
        self.pane.files.clear();
        self.list_key = None;
    }

    /// Recomputes [`Pane::files`]; the highlight follows the previously
    /// highlighted file (a linear scan, only on this rare path).
    /// A rebuild ends the Compare filter and brings back the sort from
    /// before it, unless another sort was chosen meanwhile.
    fn rebuild_list(&mut self, kind: WindowKind, tags_only: bool) {
        self.list_rebuilds += 1;
        if let Some(st) = self.pane.compare_filter.take() {
            if self.pane.sort == st.sort {
                self.pane.sort = st.saved_sort;
            }
        }
        let old_row = self.pane.file_row;
        let keep = self.pane.files.get(old_row).copied();
        self.pane.files = collect_files(
            &self.tree,
            kind,
            self.pane.dir,
            &self.pane.filter,
            tags_only,
            self.pane.sort,
        );
        let len = self.pane.files.len();
        self.pane.file_row = keep
            .and_then(|k| {
                if self.pane.files.get(old_row) == Some(&k) {
                    Some(old_row)
                } else {
                    self.pane.files.iter().position(|r| *r == k)
                }
            })
            .unwrap_or_else(|| old_row.min(len.saturating_sub(1)));
    }

    // -- key handling -------------------------------------------------------

    pub fn handle_key(&mut self, k: Key) -> Vec<Effect> {
        self.message = None;
        // F1 works everywhere and changes nothing that is open.
        if k.code == crate::keys::KeyCode::F(1) && !k.mods.ctrl && !k.mods.alt {
            if !k.mods.shift {
                return vec![Effect::OpenManual(self.help_topic())];
            }
            self.set_message(ABOUT);
            return redraw();
        }
        if self.is_busy() {
            return self.busy_key(k);
        }
        if self.viewer.is_some() {
            return self.viewer_key(k);
        }
        if self.browse.is_some() {
            return self.browse_key(k);
        }
        if self.statistics.is_some() {
            return self.statistics_key(k);
        }
        if self.pane.prompt.is_some() {
            return self.prompt_key(k);
        }
        if let Some(fx) = self.archive_key(k) {
            return fx;
        }
        let cmd = self
            .keymap
            .lookup_split(&self.pane.window, k, self.split.is_some());
        // After midnight a `TODAY` filter lists other files: a key that
        // acts on files must not act on the list the user saw before.
        if self.follow_today() && cmd.as_ref().is_some_and(|c| !only_moves(c)) {
            return redraw();
        }
        let Some(cmd) = cmd else {
            return Vec::new();
        };
        if let Some(fx) = self.archive_command(&cmd) {
            return fx;
        }
        self.run(cmd)
    }

    fn run(&mut self, cmd: Command) -> Vec<Effect> {
        match cmd {
            Command::Up => self.move_by(-1),
            Command::Down => self.move_by(1),
            Command::Home => self.move_to(0),
            Command::End => self.move_to(usize::MAX),
            Command::PageUp => self.page_up(),
            Command::PageDown => self.page_down(),
            Command::ScrollPageUp => self.scroll_page(false),
            Command::ScrollPageDown => self.scroll_page(true),
            Command::JumpLogged { next, logged } => self.jump_logged(next, logged),
            Command::ScrollLine(down) => self.scroll_line(down),
            Command::ScrollEdge(down) => self.scroll_edge(down),
            Command::CenterRow => self.center_row(),
            Command::JumpTenth(n) => self.jump_tenth(n),
            Command::DirLeft => self.dir_left(),
            Command::DirDown => self.dir_down(),
            Command::NextSibling => self.sibling(true),
            Command::PrevSibling => self.sibling(false),
            Command::FirstSibling => self.sibling_edge(true),
            Command::LastSibling => self.sibling_edge(false),
            Command::Backspace => self.backspace(),
            Command::OpenFiles(kind) => self.open_files(kind),
            Command::OpenFilesTagged(kind) => self.open_files_tagged(kind),
            Command::CloseFiles => self.close_files(),
            Command::Tag => self.tag_current(true),
            Command::Untag => self.tag_current(false),
            Command::TagAll => self.tag_all(true),
            Command::UntagAll => self.tag_all(false),
            Command::TagBranch(tagged) => self.tag_branch(tagged),
            Command::InvertBranch => self.invert_branch(),
            Command::InvertMenu => self.open_menu(PromptKind::Invert { all: false }),
            Command::InvertAllMenu => self.open_menu(PromptKind::Invert { all: true }),
            Command::TagMenu => self.open_menu(PromptKind::TagMenu { tag: true }),
            Command::UntagMenu => self.open_menu(PromptKind::TagMenu { tag: false }),
            Command::TagsOnly => self.tags_only(),
            Command::Filter => self.open_filter(),
            Command::PreviousFilter => self.previous_filter(),
            Command::SortMenu => {
                let ascending = self.pane.sort.ascending;
                self.open_menu(PromptKind::Sort { ascending })
            }
            Command::Quit => self.open_menu(PromptKind::QuitConfirm),
            Command::View => self.view(),
            Command::SearchTagged => self.search_tagged_cmd(),
            Command::Open(tagged) => self.launch_cmd(LaunchKind::Open, tagged),
            Command::Edit(tagged) => self.launch_cmd(LaunchKind::Edit, tagged),
            Command::AltEdit => self.launch_cmd(LaunchKind::AltEdit, false),
            Command::EditName(alt) => self.edit_name_cmd(alt),
            Command::Execute(terminal) => self.execute_cmd(terminal),
            Command::TerminalHere => self.terminal_here_cmd(),
            Command::OpenDir => self.open_dir_cmd(),
            Command::CompareFiles(scope) => self.compare_files_cmd(scope),
            Command::LogBranch => {
                self.mounts_now();
                if self.tree.is_door(self.pane.dir) {
                    return self.enter_door(self.pane.dir);
                }
                self.tree.expand_branch(self.pane.dir);
                vec![Effect::StartLog(self.pane.dir)]
            }
            Command::Expand => {
                self.mounts_now();
                if self.tree.is_door(self.pane.dir) {
                    return self.enter_door(self.pane.dir);
                }
                self.tree.set_collapsed(self.pane.dir, false);
                self.expand(self.pane.dir);
                redraw()
            }
            Command::Collapse(levels) => self.collapse_cmd(levels),
            Command::Log => self.log_cmd(),
            Command::PrevDrive => self.switch_drive(false),
            Command::NextDrive => self.switch_drive(true),
            Command::ReleaseDrive => self.release_drive_cmd(),
            Command::Release => self.release(),
            Command::Statistics => self.open_statistics(),
            Command::Treespec => self.treespec(),
            Command::PreviousTreespec => self.previous_treespec(),
            Command::SpellSearch => self.open_spell(),
            Command::SpellJump(c) => self.spell_jump(c),
            Command::Copy(scope) => self.copy_move(OpKind::Copy, scope),
            Command::Move(scope) => self.copy_move(OpKind::Move, scope),
            Command::Delete(tagged) => self.delete_cmd(tagged),
            Command::Rename(tagged) => self.rename_cmd(tagged),
            Command::MakeDir => self.make_dir_cmd(),
            Command::DirRename => self.dir_rename_cmd(),
            Command::DirDelete => self.dir_delete_cmd(),
            Command::Prune => self.prune_cmd(),
            Command::Graft => self.graft_cmd(),
            Command::Mirror => self.mirror_cmd(),
            Command::Compare(branch) => self.compare_cmd(branch),
            Command::CompareFilter => self.compare_filter_cmd(),
            Command::Refresh(next_level) => self.refresh_cmd(next_level),
            Command::ToggleHidden => self.toggle_hidden(),
            Command::DisplayFormat => {
                self.pane.display = self.pane.display.next();
                redraw()
            }
            Command::ExtColumn(wider) => self.move_ext_column(wider),
            Command::Attributes(tagged) => self.attributes_cmd(tagged),
            Command::DirAttributes => self.dir_attributes_cmd(),
            Command::NewDate(tagged) => self.new_date_cmd(tagged),
            Command::Split => self.toggle_split(),
            Command::SwitchSide => self.switch_side(),
            Command::Pack(tagged) => self.pack_cmd(tagged),
            Command::OpenArchive => self.open_archive_cmd(),
        }
    }

    // -- window changes -----------------------------------------------------

    /// Logs one level of `d` (`+`, manual 1.1): its files and the names of
    /// its subdirectories. Deeper levels already logged stay. Reading one
    /// local directory is quick enough to do at once; one on a network
    /// filesystem is queued for the background instead (see
    /// [`App::take_queued_logs`]).
    pub(super) fn expand(&mut self, d: DirId) {
        // An archive's tree is never read from the disk.
        if self.is_busy() || self.in_archive() {
            return;
        }
        let path = self.tree.path(d);
        if self.tree.mounts().is_remote(&path) {
            // A network directory may take long or hang: read it in the
            // background.
            if !self.queued_logs.contains(&d) {
                self.queued_logs.push(d);
            }
            self.set_message(format!(
                "Reading {} in the background ...",
                self.shown_path(&path)
            ));
            return;
        }
        // What cannot be read is recorded in the tree and stays as it was.
        let before = self.tree.errors().len();
        let _ = log_dir(
            &mut self.tree,
            d,
            false,
            &LogOptions::default(),
            &CancelToken::default(),
            &mut |_| {},
        );
        let path = self.tree.path(d);
        let failed = self.tree.errors()[before..].iter().any(|(p, _)| *p == path);
        if failed || !self.tree.is_logged(d) {
            self.set_message("Cannot read this directory");
        }
        self.refresh();
    }

    /// F6 (`levels` 1) collapses or expands the current directory; F5
    /// (`levels` 2) keeps its first level and does that below, or expands
    /// what is collapsed there already.
    fn collapse_cmd(&mut self, levels: u8) -> Vec<Effect> {
        let cur = self.pane.dir;
        let has_children = |d: &DirId| self.tree.visible_children(*d).next().is_some();
        if !has_children(&cur) {
            return beep();
        }
        if levels == 1 {
            let on = !self.tree.is_collapsed(cur);
            self.tree.set_collapsed(cur, on);
        } else {
            let mut targets: Vec<DirId> = self
                .tree
                .visible_children(cur)
                .filter(has_children)
                .collect();
            let collapsed = |d: &DirId| self.tree.is_collapsed(*d);
            if collapsed(&cur) || targets.iter().any(collapsed) {
                targets.push(cur);
                for d in targets {
                    self.tree.set_collapsed(d, false);
                }
            } else if targets.is_empty() {
                return beep();
            } else {
                for d in targets {
                    self.tree.set_collapsed(d, true);
                }
            }
        }
        self.collapse_inactive();
        self.refresh();
        redraw()
    }

    fn release(&mut self) -> Vec<Effect> {
        if self.is_busy() {
            return beep();
        }
        self.tree.release(self.pane.dir);
        self.pane.file_row = 0;
        self.refresh();
        self.ensure_visible();
        redraw()
    }

    fn open_files(&mut self, kind: WindowKind) -> Vec<Effect> {
        // Enter on an unlogged directory logs it first (manual 1.1).
        if kind == WindowKind::Normal && !self.tree.is_logged(self.pane.dir) {
            self.mounts_now();
            if self.tree.is_door(self.pane.dir) {
                return self.enter_door(self.pane.dir);
            }
            self.expand(self.pane.dir);
            return redraw();
        }
        // There is no empty file window.
        let (all, matching) = stats_for(&self.tree, kind, self.pane.dir, &self.pane.filter, false);
        if matching.files == 0 {
            self.set_message(if all.files == 0 {
                "No files"
            } else {
                "No files match the filter"
            });
            return redraw();
        }
        self.pane.window = Window::File(kind);
        self.pane.tags_only = false;
        self.pane.file_row = 0;
        self.pane.scroll = 0;
        self.refresh();
        redraw()
    }

    /// The active and/or the inactive side goes to the directory window if
    /// it is in a file window with an empty list. The lists must be up to
    /// date. For after an action; a filter change stays in its window.
    pub(super) fn leave_empty_windows(&mut self, active: bool, inactive: bool) {
        if self.is_busy() {
            return;
        }
        if inactive {
            self.leave_empty_inactive();
        }
        if active {
            self.pane.leave_if_empty();
        }
        self.refresh();
    }

    fn close_files(&mut self) -> Vec<Effect> {
        self.pane.window = Window::Dir;
        self.pane.tags_only = false;
        self.pane.file_row = 0;
        self.pane.scroll = 0;
        self.refresh();
        redraw()
    }

    fn view(&mut self) -> Vec<Effect> {
        match self.current_file() {
            Some(r) => {
                let name = &self.tree.files(r.dir)[r.idx].name;
                vec![Effect::OpenViewer(self.tree.path(r.dir).join(name))]
            }
            None => beep(),
        }
    }

    /// The highlighted file in a file window, if it is still valid.
    fn current_file(&self) -> Option<FileRef> {
        if !matches!(self.pane.window, Window::File(_)) {
            return None;
        }
        self.pane
            .files
            .get(self.pane.file_row)
            .copied()
            .filter(|r| r.idx < self.tree.files(r.dir).len())
    }
}

fn redraw() -> Vec<Effect> {
    vec![Effect::Redraw]
}

fn beep() -> Vec<Effect> {
    vec![Effect::Beep]
}

/// Commands that only move the highlight or scroll: after the list changed
/// under them (midnight, `TODAY`) they may still run on the new list.
fn only_moves(c: &Command) -> bool {
    use Command::*;
    matches!(
        c,
        Up | Down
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
            | SpellJump(_)
    )
}
