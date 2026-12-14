// SPDX-License-Identifier: GPL-3.0-or-later

//! GTK 4 front end: one window with a [`TermView`] painting the rendered
//! grid, all keys routed to the [`Session`].
//!
//! Keys: an `EventControllerKey` in the capture phase on the window sees
//! every key press before any widget, shortcut or focus handling and always
//! stops it, so Tab, F10, Alt and friends reach the App. The window has no
//! menu bar and shows no mnemonics; no application accelerators are
//! registered. Input methods are not used (dead keys are ignored).
//!
//! Timers on the main loop: every 50 ms [`Session::poll`] picks up log and
//! file operation progress and results, continues pending viewer work
//! (and closes the window when a quit
//! confirmed during an operation can happen) and hands on the results of
//! the volume service ([`volumes::GioVolumes`]: the L list, mounting and
//! unmounting through GIO/GVfs); every second the clock, UTC offset and
//! free disk space for the [`RenderCtx`] are refreshed. The free space is
//! asked asynchronously and not asked again while an answer is pending,
//! so a share whose server is gone cannot block the window.
//!
//! Panics: a panic unwinding into a GTK callback would abort the process
//! (window gone, tags lost, a running operation killed mid-file). Keys,
//! polling and rendering therefore go through the `Session::*_guarded`
//! functions, which catch panics, reset the App to a safe state and show
//! "Internal error ..."; the clock update is guarded too. The panic hook
//! ([`crate::crash::install_panic_hook`]) records each panic on stderr and
//! in the crash log.

mod keymap;
mod launcher;
mod term;
mod volumes;

use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{gio, glib};
use tzw_core::app::{App, Effect};

pub use keymap::{held_after, translate, translate_key};
pub use term::TermView;

use crate::launch::Config;
use crate::paint::window_title;
use crate::render::{Held, RenderCtx};
use crate::session::Session;

/// Default font (Pango description).
pub const DEFAULT_FONT: &str = "Monospace 12";

/// Start-up options for [`run`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunConfig {
    /// Pango font description, e.g. "Monospace 12".
    pub font: String,
    /// Log the tree root in the background right after the window opens.
    pub log_on_start: bool,
    /// Directory of the input histories; `None` keeps them for this run
    /// only.
    pub history_dir: Option<PathBuf>,
    /// The configuration file (editors), if there is a place for one.
    pub config_file: Option<PathBuf>,
    /// The settings the program writes itself; `None` keeps them for this
    /// run only.
    pub settings_file: Option<PathBuf>,
    /// Where F1 puts the manual for the PDF viewer.
    pub manual_file: Option<PathBuf>,
    /// The colors (Ctrl-F10); `None` keeps changes for this run only.
    pub colors_file: Option<PathBuf>,
}

impl Default for RunConfig {
    fn default() -> RunConfig {
        RunConfig {
            font: DEFAULT_FONT.into(),
            log_on_start: true,
            history_dir: None,
            config_file: None,
            settings_file: None,
            manual_file: None,
            colors_file: None,
        }
    }
}

/// Initial window size in character cells.
const START_COLS: usize = 110;
const START_ROWS: usize = 40;

/// Minimum time between two beeps (no sound spam on key repeat).
const BEEP_INTERVAL: Duration = Duration::from_millis(150);

/// Opens the main window and runs the GTK main loop until the App quits or
/// the window is closed. Returns the process exit code (0 on a normal end).
pub fn run(app: App, cfg: RunConfig) -> i32 {
    let gapp = gtk4::Application::new(
        Some("io.github.tzreewin.TZreeWin"),
        gio::ApplicationFlags::NON_UNIQUE,
    );
    let state = Rc::new(RefCell::new(Some((app, cfg))));
    gapp.connect_activate(move |gapp| {
        if let Some((app, cfg)) = state.borrow_mut().take() {
            build_window(gapp, app, cfg);
        }
    });
    // Our own arguments are parsed by main; GTK gets none.
    gapp.run_with_args::<&str>(&[]).value()
}

fn build_window(gapp: &gtk4::Application, app: App, cfg: RunConfig) {
    let root = app.tree().path(app.tree().root());
    let mut session = Session::new(app);
    if let Some(dir) = cfg.history_dir.clone() {
        session.use_history_dir(dir);
    }
    if let Some(file) = cfg.settings_file.clone() {
        session.use_settings_file(file);
    }
    if let Some(file) = cfg.colors_file.clone() {
        session.use_colors_file(file);
    }
    if let Some(file) = cfg.manual_file.clone() {
        session.set_manual_file(file);
    }
    session.set_launcher(Box::new(launcher::DesktopLauncher));
    if let Some(file) = &cfg.config_file {
        session.set_config(Config::load(file));
    }
    let session = Rc::new(RefCell::new(session));
    let ctx = Rc::new(RefCell::new(RenderCtx::default()));
    update_clock(&mut ctx.borrow_mut());

    let view = TermView::new(&cfg.font);
    {
        let session = session.clone();
        let ctx = ctx.clone();
        // Never unwinds: a render panic resets the App and, if it
        // persists, draws a one-line error (Session::render_guarded).
        view.set_source(Box::new(move |cols, rows| {
            session
                .borrow_mut()
                .render_guarded(cols, rows, &ctx.borrow())
        }));
    }

    let (cw, ch) = view.cell_size();
    let window = gtk4::ApplicationWindow::builder()
        .application(gapp)
        .title(window_title(session.borrow().app()))
        .default_width((START_COLS as f64 * cw).ceil() as i32)
        .default_height((START_ROWS as f64 * ch).ceil() as i32)
        .show_menubar(false)
        .mnemonics_visible(false)
        .child(&view)
        .build();

    session
        .borrow_mut()
        .set_volume_service(Box::new(volumes::GioVolumes::new(&window)));
    session.borrow_mut().accept_mounts();

    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let last_beep = Rc::new(Cell::new(None::<Instant>));
    let timer_beep = last_beep.clone();
    {
        let session = session.clone();
        let view = view.clone();
        let window = window.clone();
        let ctx = ctx.clone();
        keys.connect_key_pressed(move |_, keyval, _code, state| {
            set_held(&ctx, &view, held_after(keyval, true, state));
            let Some(key) = translate(keyval, state) else {
                return glib::Propagation::Stop;
            };
            let effects = session.borrow_mut().handle_key_guarded(key);
            for fx in effects {
                match fx {
                    Effect::Beep => beep(&view, &last_beep),
                    Effect::Clipboard(text) => view.clipboard().set_text(&text),
                    Effect::Quit => {
                        window.close();
                        return glib::Propagation::Stop;
                    }
                    // Redraw happens below for every key: even an unbound
                    // key clears the message line.
                    _ => {}
                }
            }
            update_title(&window, &session.borrow());
            view.queue_draw();
            glib::Propagation::Stop
        });
    }
    {
        let ctx = ctx.clone();
        let view = view.clone();
        keys.connect_key_released(move |_, keyval, _code, state| {
            set_held(&ctx, &view, held_after(keyval, false, state));
        });
    }
    window.add_controller(keys);
    {
        // The release of a modifier goes elsewhere once the focus is gone.
        let ctx = ctx.clone();
        let view = view.clone();
        let session = session.clone();
        window.connect_is_active_notify(move |w| {
            if !w.is_active() {
                set_held(&ctx, &view, None);
            } else if let Ok(mut session) = session.try_borrow_mut() {
                // An editor may have changed files meanwhile.
                if session.focus_gained() {
                    view.queue_draw();
                }
            }
        });
    }
    {
        // Never cut a file operation off in the middle of a file.
        let session = session.clone();
        let view = view.clone();
        window.connect_close_request(move |_| {
            if session.borrow_mut().request_close() {
                glib::Propagation::Proceed
            } else {
                view.queue_draw();
                glib::Propagation::Stop
            }
        });
    }

    {
        let session = session.clone();
        let view = view.downgrade();
        let window = window.downgrade();
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let (Some(view), Some(window)) = (view.upgrade(), window.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            let changed = session.borrow_mut().poll_guarded();
            if session.borrow_mut().take_beep() {
                beep(&view, &timer_beep);
            }
            if changed {
                if session.borrow().quit_requested() {
                    // Quit was confirmed during a file operation that is
                    // now back.
                    window.close();
                    return glib::ControlFlow::Break;
                }
                update_title(&window, &session.borrow());
                view.queue_draw();
            }
            glib::ControlFlow::Continue
        });
    }
    {
        let view = view.downgrade();
        let session = session.clone();
        let mut root = root;
        let asking = Rc::new(RefCell::new(SpaceQuery::default()));
        glib::timeout_add_local(Duration::from_secs(1), move || {
            let Some(view) = view.upgrade() else {
                return glib::ControlFlow::Break;
            };
            // The free space is that of the current drive.
            if let Ok(s) = session.try_borrow() {
                let tree = s.app().tree();
                root = tree.path(tree.root());
            }
            let before = ctx.borrow().clone();
            // A failure here must not take the window down (a panic in a
            // GTK callback aborts the process); keep the old values.
            let _ = catch_unwind(AssertUnwindSafe(|| update_clock(&mut ctx.borrow_mut())));
            if *ctx.borrow() != before {
                view.queue_draw();
            }
            let (ask, forget) = asking.borrow_mut().tick(&root);
            if forget && ctx.borrow().disk_free.is_some() {
                ctx.borrow_mut().disk_free = None;
                view.queue_draw();
            }
            if ask {
                let (ctx, asking, view) = (ctx.clone(), asking.clone(), view.downgrade());
                let asked = root.clone();
                ask_disk_free(&root, move |free| {
                    if !asking.borrow_mut().answered(&asked) {
                        return;
                    }
                    if ctx.borrow().disk_free != free {
                        ctx.borrow_mut().disk_free = free;
                        if let Some(v) = view.upgrade() {
                            v.queue_draw();
                        }
                    }
                });
            }
            glib::ControlFlow::Continue
        });
    }

    if cfg.log_on_start {
        session.borrow_mut().start_initial_log();
    }
    window.present();
}

/// Switches the bottom lines to the menu of the held modifier.
fn set_held(ctx: &RefCell<RenderCtx>, view: &TermView, held: Option<Held>) {
    if ctx.borrow().held != held {
        ctx.borrow_mut().held = held;
        view.queue_draw();
    }
}

fn update_title(window: &gtk4::ApplicationWindow, session: &Session) {
    let title = window_title(session.app());
    if window.title().as_deref() != Some(title.as_str()) {
        window.set_title(Some(&title));
    }
}

/// Which drive the free space is being asked for. A query on a dead share
/// may never answer: it must not keep other drives from being asked, and a
/// late answer must not be shown for another drive.
#[derive(Debug, Default)]
struct SpaceQuery {
    shown: PathBuf,
    pending: Option<PathBuf>,
}

impl SpaceQuery {
    /// For the drive at `root`: whether to ask now, and whether what is
    /// shown belongs to another drive.
    fn tick(&mut self, root: &Path) -> (bool, bool) {
        let forget = self.shown != root;
        if forget {
            self.shown = root.to_owned();
        }
        let ask = self.pending.as_deref() != Some(root);
        if ask {
            self.pending = Some(root.to_owned());
        }
        (ask, forget)
    }

    /// True if the answer for `asked` is the one still waited for.
    fn answered(&mut self, asked: &Path) -> bool {
        let wanted = self.pending.as_deref() == Some(asked) && self.shown == asked;
        if wanted {
            self.pending = None;
        }
        wanted
    }
}

/// System beep, at most once per [`BEEP_INTERVAL`].
fn beep(view: &TermView, last: &Cell<Option<Instant>>) {
    let now = Instant::now();
    if last
        .get()
        .is_some_and(|t| now.duration_since(t) < BEEP_INTERVAL)
    {
        return;
    }
    last.set(Some(now));
    view.display().beep();
}

/// Local date, time and UTC offset.
fn update_clock(ctx: &mut RenderCtx) {
    if let Ok(now) = glib::DateTime::now_local() {
        if let Ok(s) = now.format("%Y-%m-%d %H:%M") {
            ctx.datetime = s.to_string();
        }
        ctx.utc_offset_secs = now.utc_offset().as_seconds();
    }
}

/// Asks for the free space of the disk of `root` without waiting; `done`
/// gets the answer on the main loop.
fn ask_disk_free(root: &Path, done: impl FnOnce(Option<u64>) + 'static) {
    let file = gio::File::for_path(PathBuf::from(root));
    file.query_filesystem_info_async(
        gio::FILE_ATTRIBUTE_FILESYSTEM_FREE,
        glib::Priority::LOW,
        gio::Cancellable::NONE,
        move |res| {
            let free = res.ok().and_then(|info| {
                info.has_attribute(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE)
                    .then(|| info.attribute_uint64(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE))
            });
            done(free);
        },
    );
}

#[cfg(test)]
mod space_tests {
    use super::*;

    #[test]
    fn a_query_that_never_answers_blocks_no_other_drive() {
        let mut q = SpaceQuery::default();
        let (share, home) = (Path::new("/share"), Path::new("/home"));
        assert_eq!(q.tick(share), (true, true));
        assert_eq!(q.tick(share), (false, false), "one at a time");
        assert_eq!(q.tick(home), (true, true));
        assert!(!q.answered(share), "late, for another drive");
        assert!(q.answered(home));
        assert_eq!(q.tick(home), (true, false), "asked again");
    }
}
