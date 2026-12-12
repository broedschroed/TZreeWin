// SPDX-License-Identifier: GPL-3.0-or-later

//! The App together with its background log job, independent of the
//! display toolkit (the GTK front end drives it; tests drive it directly).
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

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use tzw_core::app::{App, Effect};
use tzw_core::keys::{Key, KeyCode, Window};
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};

/// Logs a directory into a new tree: `(path, cancel, progress)`. The
/// default is a recursive [`log_dir`]; tests substitute their own.
pub type Logger =
    Box<dyn FnOnce(&Path, &CancelToken, &mut dyn FnMut(u64)) -> Tree + Send + 'static>;

/// Minimum time between two progress messages from the worker.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);

enum Msg {
    Progress(u64),
    Done(Tree),
}

struct LogJob {
    dir: DirId,
    path: PathBuf,
    /// Install a cancelled result anyway (initial log).
    keep_partial: bool,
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
            self.path.display(),
            self.files
        )
    }
}

/// The App plus at most one running log job.
pub struct Session {
    app: App,
    job: Option<LogJob>,
}

impl Session {
    pub fn new(app: App) -> Session {
        Session { app, job: None }
    }

    pub fn app(&self) -> &App {
        &self.app
    }

    pub fn app_mut(&mut self) -> &mut App {
        &mut self.app
    }

    /// True while a log job runs (including one being cancelled).
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Starts logging the whole tree from its root; a cancelled initial log
    /// keeps what it reached. False if a job is already running.
    pub fn start_initial_log(&mut self) -> bool {
        let root = self.app.tree().root();
        self.start_job_with(root, true, Box::new(default_logger))
    }

    /// Starts relogging `dir` and its branch. False (with a message) if a
    /// job is already running.
    pub fn start_log(&mut self, dir: DirId) -> bool {
        self.start_job_with(dir, false, Box::new(default_logger))
    }

    /// [`Session::start_log`] with a custom logger (test hook).
    #[doc(hidden)]
    pub fn start_job_with(&mut self, dir: DirId, keep_partial: bool, logger: Logger) -> bool {
        if self.job.is_some() {
            self.app
                .set_message("Logging in progress; wait or press Esc to abort it");
            return false;
        }
        let path = self.app.tree().path(dir);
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
            let _ = tx.send(Msg::Done(tree));
        });
        let job = LogJob {
            dir,
            path,
            keep_partial,
            cancel,
            rx,
            files: 0,
        };
        self.app.set_message(job.status());
        self.job = Some(job);
        true
    }

    /// Processes worker messages; returns true if the display changed.
    pub fn poll(&mut self) -> bool {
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
                    self.finish(tree);
                    return true;
                }
                Err(TryRecvError::Empty) => return changed,
                Err(TryRecvError::Disconnected) => {
                    // The worker died without a result (a panic).
                    self.job = None;
                    self.app.set_message("Logging failed");
                    return true;
                }
            }
        }
    }

    fn finish(&mut self, tree: Tree) {
        let Some(job) = self.job.take() else {
            return;
        };
        let cancelled = job.cancel.is_cancelled();
        if cancelled && !job.keep_partial {
            self.app
                .set_message(format!("Log of {} aborted", job.path.display()));
            return;
        }
        let root_error = tree
            .errors()
            .iter()
            .find(|(p, _)| *p == job.path)
            .map(|(_, e)| e.to_string());
        let unreadable = tree.errors().len();
        let files = count_files(&tree);
        self.app.install_log(job.dir, tree);
        let msg = if let Some(e) = root_error {
            format!("Cannot read {}: {e}", job.path.display())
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
        self.app.set_message(msg);
    }

    /// Handles a key. Returns only the effects the front end has to carry
    /// out: [`Effect::Redraw`], [`Effect::Beep`] and [`Effect::Quit`].
    pub fn handle_key(&mut self, k: Key) -> Vec<Effect> {
        let plain_esc = k.code == KeyCode::Esc && !k.mods.ctrl && !k.mods.alt && !k.mods.shift;
        let esc_is_free = *self.app.window() == Window::Dir && self.app.prompt().is_none();
        if plain_esc && esc_is_free {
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
                Effect::OpenViewer(_) => {
                    self.app.set_message("Viewer not available yet");
                    push_once(&mut out, Effect::Redraw);
                }
                Effect::StartOp(_) => {
                    self.app.set_message("File operations not available yet");
                    push_once(&mut out, Effect::Redraw);
                }
                Effect::Quit => {
                    if let Some(job) = &self.job {
                        job.cancel.cancel();
                    }
                    out.push(Effect::Quit);
                }
                other => push_once(&mut out, other),
            }
        }
        // The key cleared the App's message; keep showing the progress.
        if self.app.message().is_none() {
            if let Some(job) = &self.job {
                self.app.set_message(job.status());
            }
        }
        out
    }
}

fn push_once(out: &mut Vec<Effect>, fx: Effect) {
    if !out.contains(&fx) {
        out.push(fx);
    }
}

fn count_files(tree: &Tree) -> usize {
    (0..tree.dir_count())
        .map(|i| tree.files(DirId(i as u32)).len())
        .sum()
}

fn default_logger(path: &Path, cancel: &CancelToken, progress: &mut dyn FnMut(u64)) -> Tree {
    let mut tree = Tree::new(path.to_path_buf());
    let root = tree.root();
    // log_dir records unreadable directories in the tree and never fails.
    let _ = log_dir(
        &mut tree,
        root,
        true,
        &LogOptions::default(),
        cancel,
        progress,
    );
    tree
}
