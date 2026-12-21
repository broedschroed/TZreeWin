// SPDX-License-Identifier: GPL-3.0-or-later

//! The App together with its background job (a log or a file operation),
//! independent of the display toolkit (the GTK front end drives it; tests
//! drive it directly). At most one job runs at a time.
//!
//! # Log jobs
//!
//! Threading model: the [`App`] is not `Sync` and stays on the UI thread.
//! A log job runs on a worker thread that logs into its **own** [`Tree`]
//! (rooted at the directory being logged) and sends progress counts and
//! finally that tree over an `mpsc` channel. [`Session::poll`], called
//! periodically on the UI thread, drains the channel and installs a
//! finished tree with [`App::install_log`]. The App's tree is therefore
//! never half-built and the renderer can read it at any time.
//!
//! While a job runs, keys go to the App and work on the old tree (moving,
//! tagging, filtering, opening file windows). Exceptions:
//! - Esc cancels the job (via its [`CancelToken`]) only in the Directory
//!   Window with no prompt, menu or dialog open, i.e. where Esc would
//!   otherwise do nothing; in every other state (file windows, prompts,
//!   menus) the key goes to the App as usual;
//! - a second log request ([`Effect::StartLog`]) is refused with a message;
//! - quitting cancels the job; the worker stops at its next check and is
//!   not waited for.
//!
//! A cancelled relog is discarded (a partial branch would wipe directories
//! it did not reach); a cancelled initial log is installed with what it
//! reached. Tags inside a relogged branch are lost, as with
//! [`tzw_core::tree::log_dir`].
//!
//! # File operation jobs
//!
//! [`Effect::StartOp`] (Copy, Move, Delete, Rename, Archive, Extract)
//! changes the disk *and*
//! the tree, file by file ([`tzw_core::ops::run`] keeps the tree in step
//! with the disk). Ruling: the App's tree is moved to the worker for the
//! duration ([`App::take_tree_for_job`]) and the App is busy, so no
//! half-updated tree is ever visible and the core operations stay
//! unchanged. For a command on files from a file window the App keeps a
//! copy of the tree and its list, which follows the worker's progress
//! ([`App::job_item`]); else it keeps an empty placeholder and renders a
//! busy screen. The worker sends every progress event (the status text
//! changes at most every [`PROGRESS_INTERVAL`]) and finally the tree and the
//! [`OpReport`] back;
//! [`App::finish_job`] reinstalls the tree, refreshes the lists and shows
//! the result. A panicking runner still returns the tree (`catch_unwind`);
//! as it may be mid-update, the whole tree is then relogged at once (the
//! message says so and stays in front of the log result).
//!
//! Keys while an operation runs:
//! - Esc (no prompt open) aborts it: the worker stops before the next
//!   file; files already handled stay handled, the rest stay tagged;
//! - Q opens the quit confirmation; confirmed, the operation is aborted
//!   and the session quits as soon as the worker is back (the current file
//!   is finished, never cut off): see [`Session::quit_requested`];
//! - every other key beeps with an "in progress" message.
//!
//! Archive and Extract jobs (F5 / Alt-F5 family) check the cancel token
//! between data chunks too: Esc or a confirmed quit stops them inside a
//! large file; the partial archive or the partially written member is
//! removed (never left half-written), members already extracted stay.
//!
//! An operation requested while a log runs is refused with a message, and
//! logs cannot be requested while an operation runs (the App refuses the
//! keys).
//!
//! Directory operations (make, rename, delete, prune, graft, mirror) are
//! operation jobs too.
//!
//! # Volumes and shares
//!
//! The L list, mounting and unmounting go through a
//! [`VolumeService`] (GIO in the GTK build, [`NoVolumes`] otherwise, a fake
//! in tests): [`Effect::ListVolumes`], [`Effect::Mount`] and
//! [`Effect::Unmount`] are handed to it, and [`Session::poll`] gives its
//! results back to the App. Nothing here waits for a server. Esc in the
//! Directory Window (nothing else open) cancels a running mount first.
//! Directories on network drives are read one level at a time in the
//! background (the App queues them, [`App::take_queued_logs`]).
//!
//! # Viewer
//!
//! [`Effect::OpenViewer`] opens the App's viewer ([`App::open_viewer`]);
//! [`Session::poll`] also continues its pending work (a long search, the
//! line index). A log may run while the viewer is open; the viewer cannot
//! be opened during a file operation (see `tzw_core::app` viewer docs).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::history::HistoryStore;
use crate::launch::{self, jump_args, Config, LaunchError, Launcher, SystemLauncher};
use crate::manual::{self, Language};
use crate::settings::Settings;
use tzw_core::app::LaunchRequest;
use tzw_core::app::{run_request, App, Effect, HelpTopic, Notice, OpRequest, STALE_MSG};
use tzw_core::keys::{Key, KeyCode, Window};
use tzw_core::mounts::Mounts;
use tzw_core::ops::{OpProgress, OpReport, Phase};
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};
use tzw_core::volumes::{NoVolumes, VolumeEvent, VolumeService};

use crate::colors::{Editor, Outcome, Scheme};
use crate::crash::panic_text;
use crate::grid::{default_palette, Grid, Style};
use crate::render::{render_with, sync_size, RenderCtx};

/// Logs a directory into a new tree: `(path, cancel, progress)`. The
/// default is a recursive [`log_dir`]; tests substitute their own.
pub type Logger =
    Box<dyn FnOnce(&Path, &CancelToken, &mut dyn FnMut(u64)) -> Tree + Send + 'static>;

/// Runs a file operation on the tree: `(tree, request, cancel, progress)`.
/// The default is [`run_request`]; tests substitute their own.
pub type OpRunner = Box<
    dyn FnOnce(&mut Tree, &OpRequest, &CancelToken, &mut dyn FnMut(OpProgress)) -> OpReport
        + Send
        + 'static,
>;

/// Minimum time between two progress messages of a log job, and between two
/// changes of the status text of a file operation.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);

/// What one poll takes from a file operation at most, in events and in
/// time, so that a fast worker cannot keep the UI thread; the rest waits
/// for the next poll.
const POLL_EVENTS: usize = 50_000;
const POLL_TIME: Duration = Duration::from_millis(20);

enum Msg {
    Progress(u64),
    Done(Box<Tree>),
}

struct LogJob {
    dir: DirId,
    path: PathBuf,
    /// The path as shown (a share as its address).
    shown: String,
    /// Install a cancelled result anyway (initial log).
    keep_partial: bool,
    /// A one-level log of a new drive: installed with
    /// [`App::install_level`].
    level: bool,
    cancel: CancelToken,
    rx: Receiver<Msg>,
    files: u64,
}

impl LogJob {
    fn status(&self) -> String {
        let what = if self.cancel.is_cancelled() {
            "Aborting log of"
        } else {
            "Logging"
        };
        format!(
            "{what} {} ... {} files (Esc aborts)",
            self.shown, self.files
        )
    }
}

enum OpMsg {
    Progress(OpProgress),
    /// The tree, the report, and whether the runner panicked.
    Done(Box<Tree>, OpReport, bool),
}

struct OpJob {
    activity: &'static str,
    total: usize,
    /// The directory of a directory operation, followed by a space.
    subject: String,
    cancel: CancelToken,
    rx: Receiver<OpMsg>,
    /// The drives' tops in logging order, the current one and the mount
    /// list, to rebuild the tree if the worker vanished.
    drives: Vec<PathBuf>,
    current: usize,
    mounts: Mounts,
    /// Progress not yet in the status text, and when that last changed.
    latest: Option<OpProgress>,
    shown: Option<Instant>,
}

impl OpJob {
    fn status(&self, p: Option<&OpProgress>) -> String {
        let what = if self.cancel.is_cancelled() {
            format!("Aborting: {}", self.activity.to_lowercase())
        } else {
            self.activity.to_string()
        };
        match p {
            // A Move writes its copies to the disk before it removes the
            // sources; that cannot be aborted half-way.
            Some(p) if p.phase == Phase::Flushing => {
                format!("{what}: Writing to disk: {} ...", p.path.display())
            }
            // Extraction does not know its total in advance.
            Some(p) if p.total == 0 => {
                format!("{what} {}: {} (Esc aborts)", p.done, p.path.display())
            }
            Some(p) => format!(
                "{what} {}/{}: {} (Esc aborts)",
                p.done,
                p.total,
                p.path.display()
            ),
            None if self.total == 0 => format!("{what} {}... (Esc aborts)", self.subject),
            None => format!("{what} {} files ... (Esc aborts)", self.total),
        }
    }
}

/// Test seam for [`Session::set_fault_hook`]: called with the key at the
/// start of [`Session::handle_key`], with `None` at the start of
/// [`Session::poll`].
pub type FaultHook = Box<dyn FnMut(&mut App, Option<Key>)>;

/// Renders the App: `(app, cols, rows, ctx)`; see
/// [`Session::render_guarded_with`].
pub type RenderFn<'a> = dyn FnMut(&mut App, usize, usize, &RenderCtx) -> Grid + 'a;

/// The App plus at most one running job.
pub struct Session {
    app: App,
    job: Option<LogJob>,
    op: Option<OpJob>,
    /// Quit confirmed while an operation runs: quit once it is back.
    quit_after_op: bool,
    quit: bool,
    /// Shown in front of the next log result (failed operation recovery).
    log_note: Option<String>,
    /// See [`Session::set_fault_hook`].
    fault_hook: Option<FaultHook>,
    /// Where the input histories are kept, if at all.
    history: Option<HistoryStore>,
    /// The settings file and what it holds, if settings are kept.
    settings: Option<(PathBuf, Settings)>,
    /// Shown behind the next log result (something said at start).
    start_note: Option<String>,
    /// Starts programs (Open, Edit).
    launcher: Box<dyn Launcher>,
    config: Config,
    /// The colors, their file and the open color screen.
    scheme: Scheme,
    colors_file: Option<PathBuf>,
    color_screen: Option<Editor>,
    /// Where the manual is put for the PDF viewer.
    manual: Option<(PathBuf, Language)>,
    /// Files handed to a program: read again when the window gets the focus.
    watched: Vec<PathBuf>,
    /// New drives (and network directories) whose one-level log waits for
    /// the job running when they came.
    pending_logs: Vec<DirId>,
    /// Lists, mounts and unmounts volumes and shares.
    volumes: Box<dyn VolumeService>,
    /// A beep a poll asks for (see [`Session::take_beep`]).
    beep: bool,
}

/// Shown at the start, in the statistics panel: where the help is.
const START_HINT: &str = "F1 opens the help, inside a command the matching section";

impl Session {
    pub fn new(app: App) -> Session {
        let mut app = app;
        if app.message().is_none() {
            app.set_message(START_HINT);
        }
        Session {
            app,
            job: None,
            op: None,
            quit_after_op: false,
            quit: false,
            log_note: None,
            fault_hook: None,
            history: None,
            settings: None,
            start_note: Some(START_HINT.to_owned()),
            launcher: Box::new(SystemLauncher),
            config: Config::default(),
            watched: Vec::new(),
            manual: None,
            scheme: Scheme::default(),
            colors_file: None,
            color_screen: None,
            pending_logs: Vec::new(),
            volumes: Box::new(NoVolumes::default()),
            beep: false,
        }
    }

    /// Uses `service` for volumes and shares and asks it for the list
    /// (Alt-R needs to know what can be unmounted).
    pub fn set_volume_service(&mut self, mut service: Box<dyn VolumeService>) {
        service.list();
        self.volumes = service;
    }

    /// Hands the service's results to the App; true if any came.
    fn poll_volumes(&mut self) -> bool {
        let events = self.volumes.take_events();
        let any = !events.is_empty();
        for ev in events {
            match ev {
                VolumeEvent::Listed(list) => self.app.set_volumes(list),
                VolumeEvent::Changed => {
                    // Not while an operation has the tree: it checks the
                    // mounts itself before it writes and when it is back.
                    if self.op.is_none() {
                        self.app.mounts_changed_elsewhere();
                    }
                    self.volumes.list();
                }
                VolumeEvent::Mounted(result) => {
                    let fx = self.app.mount_finished(result);
                    self.volumes.list();
                    for e in fx {
                        match e {
                            Effect::LogDrive(d) => self.log_level(d),
                            Effect::Beep => self.beep = true,
                            _ => {}
                        }
                    }
                }
                VolumeEvent::Unmounted { name, result } => {
                    // While an operation runs the mount list is read when
                    // it is back.
                    self.app.unmount_finished(&name, result);
                    self.volumes.list();
                }
            }
        }
        self.start_queued_logs();
        any
    }

    /// True once after a [`Session::poll`] that wants a beep (a mount
    /// failed).
    pub fn take_beep(&mut self) -> bool {
        std::mem::take(&mut self.beep)
    }

    /// For the start only, once the volume service has reported the
    /// shares: they are no change to what was just read.
    pub fn accept_mounts(&mut self) {
        self.app.accept_mounts();
    }

    /// Logs one level of `d` in the background, now or after the running
    /// job.
    fn log_level(&mut self, d: DirId) {
        if self.job.is_some() || self.op.is_some() {
            if !self.pending_logs.contains(&d) {
                self.pending_logs.push(d);
            }
        } else {
            self.start_drive_log(d);
        }
    }

    /// The network directories the App queued: read in the background.
    fn start_queued_logs(&mut self) {
        if self.op.is_some() {
            return;
        }
        for d in self.app.take_queued_logs() {
            self.log_level(d);
        }
    }

    /// Takes over the input histories stored in `dir` and keeps them up to
    /// date there.
    pub fn use_history_dir(&mut self, dir: PathBuf) {
        let (store, histories) = HistoryStore::load(dir);
        self.app.set_histories(histories);
        self.history = Some(store);
    }

    /// Applies the settings stored in `file` and keeps it up to date.
    pub fn use_settings_file(&mut self, file: PathBuf) {
        let stored = Settings::load(&file);
        self.app.set_filter_case(stored.filter_case);
        self.app.set_ext_width(stored.ext_width);
        if self.app.set_hidden_preference(stored.show_hidden) {
            // The initial log's messages would replace it.
            self.start_note = self.app.message().map(str::to_owned);
        }
        self.settings = Some((file, stored));
    }

    fn save_settings(&mut self) {
        let Some((file, stored)) = self.settings.as_mut() else {
            return;
        };
        let now = Settings {
            show_hidden: self.app.hidden_preference(),
            filter_case: self.app.filter_case(),
            ext_width: self.app.ext_width(),
        };
        if now == *stored {
            return;
        }
        // Not tried again before the next change.
        *stored = now;
        if let Err(e) = now.save(file) {
            self.app
                .set_message(format!("Cannot save the settings: {e}"));
        }
    }

    pub fn set_launcher(&mut self, launcher: Box<dyn Launcher>) {
        self.launcher = launcher;
    }

    pub fn set_config(&mut self, config: Config) {
        self.app
            .set_compare_tolerance(tzw_core::compare::Tolerance {
                two_seconds: config.compare_ignore_2s,
                one_hour: config.compare_ignore_1h,
            });
        self.config = config;
    }

    /// The window has the focus again: show what an editor may have changed.
    /// True if the display changed.
    pub fn focus_gained(&mut self) -> bool {
        // Never unwinds into the GTK callback.
        catch_unwind(AssertUnwindSafe(|| self.app.refresh_paths(&self.watched))).unwrap_or(false)
    }

    /// The general text style of the color scheme (a console editor in the
    /// window takes its text and background color).
    pub fn text_style(&self) -> Style {
        self.scheme.palette().normal
    }

    /// A console editor in the window has ended: the edited files are read
    /// again ([`Session::focus_gained`]) and `message`, if any, is shown.
    /// True if the display changed.
    pub fn editor_ended(&mut self, message: Option<String>) -> bool {
        let changed = self.focus_gained();
        match message {
            Some(m) => {
                self.app.set_message(m);
                true
            }
            None => changed,
        }
    }

    /// Takes the colors in `file` and writes them there when changed.
    pub fn use_colors_file(&mut self, file: PathBuf) {
        self.scheme = Scheme::load(&file);
        self.colors_file = Some(file);
    }

    pub fn set_scheme(&mut self, scheme: Scheme) {
        self.scheme = scheme;
    }

    /// A key while the color screen is open, or Ctrl-F10 opening it; `None`
    /// if the key is for the program.
    fn color_key(&mut self, k: Key) -> Option<Vec<Effect>> {
        let Some(screen) = self.color_screen.as_mut() else {
            let opens = k.code == KeyCode::F(10) && k.mods.ctrl && !k.mods.alt;
            if !opens || self.app.is_busy() {
                return None;
            }
            self.color_screen = Some(Editor::new(self.scheme.clone()));
            return Some(vec![Effect::Redraw]);
        };
        if k == Key::plain(KeyCode::F(1)) {
            // The manual on the colors; the screen stays as it is.
            self.open_manual(HelpTopic::Colors);
            return Some(vec![Effect::Redraw]);
        }
        match screen.key(k) {
            Outcome::Changed => {}
            Outcome::Beep => return Some(vec![Effect::Beep]),
            Outcome::Cancel => self.color_screen = None,
            Outcome::Save(scheme) => {
                self.color_screen = None;
                self.scheme = scheme;
                let saved = self.colors_file.as_ref().map(|f| self.scheme.save(f));
                if let Some(Err(e)) = saved {
                    self.app.set_message(format!("Cannot save the colors: {e}"));
                }
            }
        }
        Some(vec![Effect::Redraw])
    }

    /// The directory F1 writes the manual to and opens it from, and the
    /// language of the manual.
    pub fn set_manual(&mut self, dir: PathBuf, language: Language) {
        self.manual = Some((dir, language));
    }

    /// F1: the manual at `topic` if the PDF viewer can jump there, else
    /// the manual as the desktop opens it.
    fn open_manual(&mut self, topic: HelpTopic) {
        let Some((dir, language)) = &self.manual else {
            self.app
                .set_message("No place for the manual (HOME is not set)");
            return;
        };
        let (file, language) = (dir.join(language.file_name()), *language);
        let file = file.as_path();
        let message = match manual::put(file, language) {
            Err(e) => format!("Cannot write the manual: {e}"),
            Ok(()) if self.jump_to(topic, file) => "Opening the manual ...".into(),
            Ok(()) => match self.launcher.open(file) {
                Ok(()) => "Opening the manual ...".into(),
                Err(LaunchError::NoApplication | LaunchError::WouldRun) => {
                    format!("No PDF viewer; the manual is {}", file.display())
                }
                Err(LaunchError::Failed(e)) => format!("Cannot open the manual: {e}"),
            },
        };
        self.app.set_message(message);
    }

    /// Starts the desktop's PDF viewer on `file` at `topic`; false if it
    /// cannot jump there, is not installed or does not start.
    fn jump_to(&mut self, topic: HelpTopic, file: &Path) -> bool {
        let Some(viewer) = self.launcher.pdf_viewer() else {
            return false;
        };
        let Some((name, args)) = jump_args(&viewer, topic.anchor(), file) else {
            return false;
        };
        let Some(program) = self.launcher.find_program(name) else {
            return false;
        };
        let dir = file.parent().unwrap_or(Path::new("/"));
        self.launcher.spawn(program.as_os_str(), &args, dir).is_ok()
    }

    fn launch(&mut self, req: LaunchRequest) {
        for f in &req.files {
            if !self.watched.contains(f) {
                self.watched.push(f.clone());
            }
        }
        let outcome = launch::run(self.launcher.as_mut(), &self.config, &req);
        if !outcome.to_run.is_empty() || !outcome.no_application.is_empty() {
            self.app.ask_run(outcome.to_run, outcome.no_application);
        }
        if let Some(message) = outcome.message {
            self.app.set_message(message);
        }
    }

    fn save_history(&mut self) {
        let Some(store) = self.history.as_mut() else {
            return;
        };
        if let Err(e) = store.save_changed(self.app.histories()) {
            self.app
                .set_message(format!("Cannot save the history: {e}"));
        }
    }

    /// Installs a hook run at the start of every key and poll (test seam to
    /// inject failures; `None` removes it).
    #[doc(hidden)]
    pub fn set_fault_hook(&mut self, hook: Option<FaultHook>) {
        self.fault_hook = hook;
    }

    fn run_fault_hook(&mut self, k: Option<Key>) {
        if let Some(h) = self.fault_hook.as_mut() {
            h(&mut self.app, k);
        }
    }

    /// [`Session::handle_key`] that never unwinds: a panic is caught, the
    /// App is reset to a safe state and the tree relogged (see
    /// [`Session::recover_from_panic`]). The front end calls this.
    pub fn handle_key_guarded(&mut self, k: Key) -> Vec<Effect> {
        match catch_unwind(AssertUnwindSafe(|| self.handle_key(k))) {
            Ok(fx) => fx,
            Err(p) => {
                self.recover_from_panic(&*p, true);
                vec![Effect::Redraw]
            }
        }
    }

    /// [`Session::poll`] that never unwinds (see
    /// [`Session::handle_key_guarded`]); true after a caught panic.
    pub fn poll_guarded(&mut self) -> bool {
        match catch_unwind(AssertUnwindSafe(|| self.poll())) {
            Ok(changed) => changed,
            Err(p) => {
                self.recover_from_panic(&*p, true);
                true
            }
        }
    }

    /// Adjusts the App to the grid size and renders it; never unwinds (see
    /// [`Session::render_guarded_with`]).
    pub fn render_guarded(&mut self, cols: usize, rows: usize, ctx: &RenderCtx) -> Grid {
        let mut ctx = ctx.clone();
        ctx.scheme = match &self.color_screen {
            Some(screen) => screen.draft.clone(),
            None => self.scheme.clone(),
        };
        ctx.colors = self.color_screen.clone();
        self.render_guarded_with(cols, rows, &ctx, &mut |app, cols, rows, ctx| {
            sync_size(app, cols, rows);
            render_with(app, cols, rows, ctx)
        })
    }

    /// Renders with `render`. If it panics, the App is reset to a safe
    /// state (rendering does not change the tree: no relog) and rendering
    /// is tried once more; if that panics too, a grid with a one-line
    /// error message is returned.
    #[doc(hidden)]
    pub fn render_guarded_with(
        &mut self,
        cols: usize,
        rows: usize,
        ctx: &RenderCtx,
        render: &mut RenderFn<'_>,
    ) -> Grid {
        let app = &mut self.app;
        let first = catch_unwind(AssertUnwindSafe(|| render(app, cols, rows, ctx)));
        let p = match first {
            Ok(g) => return g,
            Err(p) => p,
        };
        self.recover_from_panic(&*p, false);
        let app = &mut self.app;
        match catch_unwind(AssertUnwindSafe(|| render(app, cols, rows, ctx))) {
            Ok(g) => g,
            Err(p) => error_grid(cols, rows, &internal_error(&*p)),
        }
    }

    /// After a panic caught on the UI thread: shows "Internal error ...",
    /// resets the App ([`App::reset_after_error`]: viewer, prompts and
    /// drafts closed, lists rebuilt) and, if `relog` (the tree may have
    /// been left mid-update) and no job runs, relogs the whole tree like
    /// after a failed file operation. Never unwinds itself.
    fn recover_from_panic(&mut self, payload: &(dyn std::any::Any + Send), relog: bool) {
        let msg = internal_error(payload);
        let reset = catch_unwind(AssertUnwindSafe(|| self.app.reset_after_error())).is_ok();
        let idle = self.op.is_none() && self.job.is_none();
        if (relog || !reset) && idle {
            let started = catch_unwind(AssertUnwindSafe(|| self.recover(&msg))).is_ok();
            if started {
                return;
            }
        }
        self.app.set_message(msg);
    }

    /// True once a quit confirmed during a file operation can happen (the
    /// operation is back); the front end then closes the window.
    pub fn quit_requested(&self) -> bool {
        self.quit
    }

    /// The window is about to close (window manager close button). True if
    /// it may close now; while a file operation runs it is aborted instead
    /// and [`Session::quit_requested`] turns true once it is back. A log
    /// job is simply cancelled.
    pub fn request_close(&mut self) -> bool {
        if let Some(op) = &self.op {
            op.cancel.cancel();
            self.quit_after_op = true;
            self.app
                .set_message("Aborting; quitting after the current file ...");
            return false;
        }
        if let Some(job) = &self.job {
            job.cancel.cancel();
        }
        // The private copies of archive members (V, O) go with the program.
        self.app.remove_member_copies();
        true
    }

    pub fn app(&self) -> &App {
        &self.app
    }

    pub fn app_mut(&mut self) -> &mut App {
        &mut self.app
    }

    /// True while a job (log or file operation) runs, including one being
    /// cancelled.
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.op.is_some()
    }

    /// Starts logging the whole tree from its root; a cancelled initial log
    /// keeps what it reached. False if a job is already running.
    pub fn start_initial_log(&mut self) -> bool {
        let root = self.app.real_tree().root();
        let logger = self.logger(false);
        self.start_job_with(root, true, logger)
    }

    /// Starts relogging `dir` and its branch. False (with a message) if a
    /// job is already running.
    pub fn start_log(&mut self, dir: DirId) -> bool {
        let logger = self.logger(true);
        self.start_job_with(dir, false, logger)
    }

    /// Starts logging one level of the new drive `top` (L); a cancelled
    /// log keeps what it reached. False (with a message) if a job is
    /// already running.
    pub fn start_drive_log(&mut self, top: DirId) -> bool {
        let logger = self.logger(false);
        self.start_drive_log_with(top, logger)
    }

    /// [`Session::start_drive_log`] with a custom logger (test hook).
    #[doc(hidden)]
    pub fn start_drive_log_with(&mut self, top: DirId, logger: Logger) -> bool {
        let started = self.start_job_with(top, true, logger);
        if let (true, Some(job)) = (started, self.job.as_mut()) {
            job.level = true;
        }
        started
    }

    /// The default logger, with the App's mount list.
    fn logger(&self, recursive: bool) -> Logger {
        let mounts = self.app.real_tree().mounts().clone();
        Box::new(move |path, cancel, progress| logger(path, recursive, &mounts, cancel, progress))
    }

    /// [`Session::start_log`] with a custom logger (test hook).
    #[doc(hidden)]
    pub fn start_job_with(&mut self, dir: DirId, keep_partial: bool, logger: Logger) -> bool {
        if self.op.is_some() {
            self.app
                .set_message("File operation in progress; wait or press Esc to abort it");
            return false;
        }
        if self.job.is_some() {
            self.app
                .set_message("Logging in progress; wait or press Esc to abort it");
            return false;
        }
        // Logs are of the disk, also while an archive is shown.
        let path = self.app.real_tree().path(dir);
        let cancel = CancelToken::default();
        let (tx, rx) = channel();
        let (wpath, wcancel) = (path.clone(), cancel.clone());
        thread::spawn(move || {
            let mut last = Instant::now();
            let mut sent_any = false;
            let ptx = tx.clone();
            let mut progress = move |n: u64| {
                if !sent_any || last.elapsed() >= PROGRESS_INTERVAL {
                    sent_any = true;
                    last = Instant::now();
                    // The UI may have quit; nothing to report to then.
                    let _ = ptx.send(Msg::Progress(n));
                }
            };
            let tree = logger(&wpath, &wcancel, &mut progress);
            let _ = tx.send(Msg::Done(Box::new(tree)));
        });
        let job = LogJob {
            dir,
            shown: self.app.shown_path(&path),
            path,
            keep_partial,
            level: false,
            cancel,
            rx,
            files: 0,
        };
        self.app.set_message(job.status());
        self.job = Some(job);
        true
    }

    /// Runs `req` on a worker thread with [`run_request`]. False (with a
    /// message) if a job is already running.
    pub fn start_op(&mut self, req: OpRequest) -> bool {
        self.start_op_with(
            req,
            Box::new(|tree, req, cancel, progress| run_request(tree, req, cancel, progress)),
        )
    }

    /// [`Session::start_op`] with a custom runner (test hook).
    #[doc(hidden)]
    pub fn start_op_with(&mut self, req: OpRequest, runner: OpRunner) -> bool {
        if self.job.is_some() {
            self.app
                .set_message("Logging in progress; wait or press Esc to abort it");
            return false;
        }
        if self.op.is_some() {
            self.app.set_message("File operation in progress");
            return false;
        }
        // Inside an archive the job runs on the real tree (parked).
        let before = self.app.real_tree();
        let drives: Vec<PathBuf> = before.drives().iter().map(|&t| before.path(t)).collect();
        let current = (before.drives().iter())
            .position(|&t| t == before.root())
            .unwrap_or(0);
        let mounts = before.mounts().clone();
        let mut tree = self.app.take_tree_for_job(&req);
        let cancel = CancelToken::default();
        let (tx, rx) = channel();
        let job = OpJob {
            activity: req.activity(),
            subject: match &req {
                OpRequest::Dir(op) => format!("{} ", op.name.to_string_lossy()),
                _ => String::new(),
            },
            total: req.total().unwrap_or(0),
            cancel: cancel.clone(),
            rx,
            drives,
            current,
            mounts,
            latest: None,
            shown: None,
        };
        thread::spawn(move || {
            let ptx = tx.clone();
            // Every message is sent: none of the file events may be lost.
            let mut progress = move |p: OpProgress| {
                let _ = ptx.send(OpMsg::Progress(p));
            };
            let result = catch_unwind(AssertUnwindSafe(|| {
                runner(&mut tree, &req, &cancel, &mut progress)
            }));
            let msg = match result {
                Ok(report) => OpMsg::Done(Box::new(tree), report, false),
                Err(_) => OpMsg::Done(Box::new(tree), OpReport::default(), true),
            };
            // The UI may have quit; nothing to report to then.
            let _ = tx.send(msg);
        });
        self.app.set_busy_status(job.status(None));
        self.op = Some(job);
        true
    }

    /// Processes worker messages and continues pending viewer work (a
    /// search, the line index); returns true if the display changed.
    pub fn poll(&mut self) -> bool {
        self.run_fault_hook(None);
        let viewer = self.app.viewer_tick();
        let browse = self.app.browse_tick();
        let jobs = self.poll_jobs();
        let volumes = self.poll_volumes();
        jobs || viewer || browse || volumes
    }

    fn poll_jobs(&mut self) -> bool {
        if self.op.is_some() {
            return self.poll_op();
        }
        let Some(job) = self.job.as_mut() else {
            return false;
        };
        let mut changed = false;
        loop {
            match job.rx.try_recv() {
                Ok(Msg::Progress(n)) => {
                    job.files = n;
                    let status = job.status();
                    self.app.set_message(status);
                    changed = true;
                }
                Ok(Msg::Done(tree)) => {
                    self.finish(*tree);
                    self.start_pending_log();
                    return true;
                }
                Err(TryRecvError::Empty) => return changed,
                Err(TryRecvError::Disconnected) => {
                    // The worker died without a result (a panic).
                    self.job = None;
                    self.app.set_message("Logging failed");
                    self.start_pending_log();
                    return true;
                }
            }
        }
    }

    fn poll_op(&mut self) -> bool {
        let Some(job) = self.op.as_mut() else {
            return false;
        };
        let mut changed = false;
        let start = Instant::now();
        let mut taken = 0;
        loop {
            if taken == POLL_EVENTS || (taken > 0 && start.elapsed() >= POLL_TIME) {
                if let Some(p) = job.latest.take() {
                    let status = job.status(Some(&p));
                    self.app.set_busy_status(status);
                    job.shown = Some(Instant::now());
                }
                return true;
            }
            match job.rx.try_recv() {
                Ok(OpMsg::Progress(p)) => {
                    self.app.job_item(&p.path, p.phase);
                    job.latest = Some(p);
                    taken += 1;
                    changed = true;
                }
                Ok(OpMsg::Done(tree, report, panicked)) => {
                    let cancelled = job.cancel.is_cancelled();
                    self.op = None;
                    self.app.finish_job(*tree, &report, cancelled);
                    self.quit = self.quit_after_op;
                    // O inside an archive: its copy goes to the application.
                    for fx in self.app.take_after_job() {
                        if let Effect::Launch(req) = fx {
                            if !self.quit {
                                self.launch(req);
                            }
                        }
                    }
                    if panicked {
                        // The tree may have been left mid-update: relog the
                        // whole tree so it matches the disk again.
                        self.recover("File operation failed (internal error)");
                    } else {
                        self.start_pending_log();
                    }
                    return true;
                }
                Err(TryRecvError::Empty) => {
                    let due = job.shown.is_none_or(|t| t.elapsed() >= PROGRESS_INTERVAL);
                    if let Some(p) = job.latest.take_if(|_| due) {
                        let status = job.status(Some(&p));
                        self.app.set_busy_status(status);
                        job.shown = Some(Instant::now());
                        changed = true;
                    }
                    return changed;
                }
                Err(TryRecvError::Disconnected) => {
                    // Cannot happen (the worker catches panics), but never
                    // leave the App busy: start over with a fresh log of
                    // every drive.
                    let tree = lost_tree(&job.drives, job.current, job.mounts.clone());
                    self.op = None;
                    self.app.finish_job(tree, &OpReport::default(), true);
                    self.quit = self.quit_after_op;
                    let current = self.app.real_tree().root();
                    let others = self.app.real_tree().drives().iter().copied();
                    self.pending_logs.extend(others.filter(|&t| t != current));
                    self.recover("File operation failed (worker lost)");
                    return true;
                }
            }
        }
    }

    /// Starts the log of the next new drive that waited for a job, if it
    /// is still there and not logged.
    fn start_pending_log(&mut self) {
        if self.quit {
            return;
        }
        while !self.pending_logs.is_empty() {
            let d = self.pending_logs.remove(0);
            let tree = self.app.real_tree();
            if tree.is_attached(d) && !tree.is_logged(d) {
                self.start_drive_log(d);
                return;
            }
        }
    }

    /// After a failed operation: relog the whole tree (unless quitting)
    /// and keep `what` visible in front of the log messages.
    fn recover(&mut self, what: &str) {
        if self.quit {
            self.app.set_message(what);
            return;
        }
        let root = self.app.real_tree().root();
        self.log_note = Some(what.to_string());
        let logger = self.logger(false);
        self.start_job_with(root, false, logger);
        let status = self.job.as_ref().map(LogJob::status).unwrap_or_default();
        self.app.set_message(format!(
            "{what}; relogging the tree (tags cleared): {status}"
        ));
    }

    fn finish(&mut self, tree: Tree) {
        let Some(job) = self.job.take() else {
            return;
        };
        let note = self.log_note.take();
        let cancelled = job.cancel.is_cancelled();
        if cancelled && !job.keep_partial {
            self.app
                .set_message(format!("Log of {} aborted", job.shown));
            if let Some(n) = note {
                self.app.set_message(format!(
                    "{n}; relog aborted - the tree may not match the disk"
                ));
            }
            return;
        }
        let root_error = tree
            .errors()
            .iter()
            .find(|(p, _)| *p == job.path)
            .map(|(_, e)| e.to_string());
        let unreadable = tree.errors().len();
        let files = count_files(&tree);
        let installed = if job.level {
            self.app.install_level(job.dir, tree)
        } else {
            self.app.install_log(job.dir, tree)
        };
        if !installed {
            // The App said why (a mount changed), or the drive is gone.
            if let Some(n) = note {
                let why = self.app.message().unwrap_or_default().to_string();
                self.app.set_message(format!("{n}; {why}"));
            }
            return;
        }
        // install_log cancels an open file operation prompt; keep its reason.
        let stale =
            (self.app.take_notice() == Some(Notice::OpCancelledByRelog)).then_some(STALE_MSG);
        let msg = if let Some(e) = root_error {
            format!("Cannot read {}: {e}", job.shown)
        } else {
            let mut m = if cancelled {
                format!("Log aborted: {files} files logged")
            } else {
                format!("{files} files logged")
            };
            if unreadable > 0 {
                m.push_str(&format!(", {unreadable} unreadable entries"));
            }
            m
        };
        let mut msg = msg;
        if let Some(n) = note {
            msg = format!("{n}; relogged (tags cleared): {msg}");
        }
        if let Some(st) = stale {
            msg = format!("{msg} - {st}");
        }
        if let Some(note) = self.start_note.take() {
            msg = format!("{msg} - {note}");
        }
        self.app.set_message(msg);
    }

    /// Handles a key. Returns only the effects the front end has to carry
    /// out: [`Effect::Redraw`], [`Effect::Beep`], [`Effect::Clipboard`]
    /// and [`Effect::Quit`]. [`Effect::OpenViewer`] is carried out here
    /// ([`App::open_viewer`]).
    pub fn handle_key(&mut self, k: Key) -> Vec<Effect> {
        self.run_fault_hook(Some(k));
        if let Some(fx) = self.color_key(k) {
            return fx;
        }
        let plain_esc = k.code == KeyCode::Esc && !k.mods.ctrl && !k.mods.alt && !k.mods.shift;
        if let Some(op) = &self.op {
            if plain_esc && self.app.prompt().is_none() {
                op.cancel.cancel();
                let status = op.status(None);
                self.app.set_busy_status(status);
                self.app.set_message("Aborting after the current file ...");
                return vec![Effect::Redraw];
            }
        }
        // Inside an archive Esc in the Directory Window leaves it; a log
        // or mount of the disk can be stopped after that.
        let esc_is_free = *self.app.window() == Window::Dir
            && !self.app.in_archive()
            && self.app.prompt().is_none()
            && self.app.browse().is_none()
            && self.app.statistics_drive().is_none();
        if plain_esc && esc_is_free {
            if let Some(what) = self.app.mount_pending() {
                let msg = format!("Cancelling the mount of {what} ...");
                self.volumes.cancel_mount();
                self.app.set_message(msg);
                return vec![Effect::Redraw];
            }
            // A read on a dead server may never come back to look at the
            // token: a log of a share is dropped, its thread left to end by
            // itself.
            let abandoned = (self.job.as_ref())
                .filter(|j| self.app.real_tree().mounts().is_remote(&j.path))
                .map(|j| {
                    j.cancel.cancel();
                    format!("Abandoned the log of {}", j.shown)
                });
            if let Some(msg) = abandoned {
                self.job = None;
                self.app.set_message(msg);
                self.start_pending_log();
                return vec![Effect::Redraw];
            }
            if let Some(job) = &self.job {
                job.cancel.cancel();
                let status = job.status();
                self.app.set_message(status);
                return vec![Effect::Redraw];
            }
        }
        let mut out = Vec::new();
        for fx in self.app.handle_key(k) {
            match fx {
                Effect::StartLog(d) => {
                    self.start_log(d);
                    push_once(&mut out, Effect::Redraw);
                }
                Effect::LogDrive(d) => {
                    // Logged once the running job is done, if one runs.
                    self.log_level(d);
                    push_once(&mut out, Effect::Redraw);
                }
                Effect::ListVolumes => self.volumes.list(),
                Effect::Mount(req) => {
                    self.volumes.mount(req);
                    push_once(&mut out, Effect::Redraw);
                }
                Effect::Unmount { path, name } => {
                    self.volumes.unmount(path, name);
                    push_once(&mut out, Effect::Redraw);
                }
                Effect::OpenManual(topic) => {
                    self.open_manual(topic);
                    push_once(&mut out, Effect::Redraw);
                }
                Effect::Launch(req) => {
                    self.launch(req);
                    push_once(&mut out, Effect::Redraw);
                }
                Effect::OpenViewer(path) => {
                    for fx in self.app.open_viewer(&path) {
                        push_once(&mut out, fx);
                    }
                }
                Effect::StartOp(req) => {
                    self.start_op(req);
                    push_once(&mut out, Effect::Redraw);
                }
                Effect::Quit => {
                    if let Some(op) = &self.op {
                        op.cancel.cancel();
                        self.quit_after_op = true;
                        self.app
                            .set_message("Aborting; quitting after the current file ...");
                        push_once(&mut out, Effect::Redraw);
                        continue;
                    }
                    if let Some(job) = &self.job {
                        job.cancel.cancel();
                    }
                    out.push(Effect::Quit);
                }
                other => push_once(&mut out, other),
            }
        }
        self.start_queued_logs();
        // The key cleared the App's message; keep showing the progress
        // (the viewer screen shows only its own messages).
        if self.app.message().is_none() {
            if let Some(job) = &self.job {
                self.app.set_message(job.status());
            }
        }
        self.save_history();
        self.save_settings();
        out
    }
}

/// The message shown after a caught panic.
fn internal_error(payload: &(dyn std::any::Any + Send)) -> String {
    format!(
        "Internal error \u{2014} operation aborted, state reset: {}",
        panic_text(payload)
    )
}

/// A grid showing only `msg` on its first line.
fn error_grid(cols: usize, rows: usize, msg: &str) -> Grid {
    let pal = default_palette();
    let mut g = Grid::new(cols, rows, pal.normal);
    if rows > 0 {
        g.put_str(0, 0, cols, msg, pal.normal);
    }
    g
}

/// A fresh tree with the drives `drives` (tops, in logging order), none
/// logged, the one at `current` current.
fn lost_tree(drives: &[PathBuf], current: usize, mounts: Mounts) -> Tree {
    let first = drives
        .first()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("/"));
    let mut tree = Tree::with_mounts(first, mounts);
    let mut tops = vec![tree.root()];
    for p in drives.iter().skip(1) {
        tops.push(tree.add_drive(p.clone()));
    }
    if let Some(&t) = tops.get(current) {
        tree.set_current_drive(t);
    }
    tree
}

fn push_once(out: &mut Vec<Effect>, fx: Effect) {
    if !out.contains(&fx) {
        out.push(fx);
    }
}

fn count_files(tree: &Tree) -> usize {
    tree.attached_dirs()
        .into_iter()
        .map(|d| tree.files(d).len())
        .sum()
}

/// Logs the branch at `path` (`*`), or one level of it (what the program
/// starts with, manual 1.1, and a new drive). Mount points inside it are
/// not entered (see [`tzw_core::mounts`]).
fn logger(
    path: &Path,
    recursive: bool,
    mounts: &Mounts,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(u64),
) -> Tree {
    let mut tree = Tree::with_mounts(path.to_path_buf(), mounts.clone());
    let root = tree.root();
    // log_dir records unreadable directories in the tree and never fails.
    let _ = log_dir(
        &mut tree,
        root,
        recursive,
        &LogOptions::default(),
        cancel,
        progress,
    );
    tree
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_worker_keeps_every_drive() {
        let t = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(t.path()).unwrap();
        for d in ["a", "b", "c"] {
            std::fs::create_dir(base.join(d)).unwrap();
        }
        let drives: Vec<PathBuf> = ["a", "b", "c"].iter().map(|d| base.join(d)).collect();
        let tree = lost_tree(&drives, 1, Mounts::fixed(Vec::new()));
        let paths: Vec<PathBuf> = tree.drives().iter().map(|&d| tree.path(d)).collect();
        assert_eq!(paths, drives);
        assert_eq!(tree.path(tree.root()), base.join("b"));
    }
}
