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
//! The window's child is a [`gtk4::Stack`]: the grid page with the
//! [`TermView`] and, with the feature `embedded-editor`, an editor page with
//! a VTE terminal while a console editor runs ([`editor`]). As long as the
//! editor page is up the key controller lets every key through to the
//! terminal (no TZreeWin key, F1 included, fires); when the editor ends the
//! grid is shown and focused again, the edited files are read again and a
//! status other than 0 is shown. Closing the window then sends the editor
//! SIGHUP and closes.
//!
//! Timers on the main loop: every 50 ms [`Session::poll`] picks up log and
//! file operation progress and results, continues pending viewer work
//! (and closes the window when a quit
//! confirmed during an operation can happen) and hands on the results of
//! the volume service ([`volumes::GioVolumes`]: the L list, mounting and
//! unmounting through GIO/GVfs); every second the clock, UTC offset and
//! size, used and free space of a disk (of the current drive, or of the
//! one the Extended Statistics window looks at) for the [`RenderCtx`] are
//! refreshed. They are asked asynchronously and not asked again while an
//! answer is pending, so a share whose server is gone cannot block the
//! window.
//!
//! Panics: a panic unwinding into a GTK callback would abort the process
//! (window gone, tags lost, a running operation killed mid-file). Keys,
//! polling and rendering therefore go through the `Session::*_guarded`
//! functions, which catch panics, reset the App to a safe state and show
//! "Internal error ..."; the clock update is guarded too. The panic hook
//! ([`crate::crash::install_panic_hook`]) records each panic on stderr and
//! in the crash log.

#[cfg(all(feature = "embedded-editor", target_os = "linux"))]
mod editor;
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
use tzw_core::localtime::Zone;

pub use keymap::{held_after, translate, translate_key};
pub use term::TermView;

#[cfg(all(feature = "embedded-editor", target_os = "linux"))]
use editor::{EditorHost, GRID_PAGE};

use crate::launch::Config;
use crate::manual;
use crate::paint::window_title;
use crate::render::{Held, RenderCtx};
use crate::session::Session;

/// Default font (Pango description).
pub use crate::platform::font::DEFAULT_FONT;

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
    /// The directory F1 puts the manual into for the PDF viewer.
    pub manual_dir: Option<PathBuf>,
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
            manual_dir: None,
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
    let config = cfg.config_file.as_deref().map(Config::load);
    let config = config.unwrap_or_default();
    if let Some(dir) = cfg.manual_dir.clone() {
        let language =
            manual::language_of(config.manual, crate::platform::locale::system_language());
        session.set_manual(dir, language);
    }
    session.set_config(config);
    let session = Rc::new(RefCell::new(session));
    let ctx = Rc::new(RefCell::new(RenderCtx::default()));
    update_clock(&mut ctx.borrow_mut());

    let view = TermView::new(&cfg.font);
    let stack = gtk4::Stack::new();
    stack.add_named(&view, Some(GRID_PAGE));
    stack.set_visible_child_name(GRID_PAGE);
    let editor = EditorHost::new(&stack, &view);
    session
        .borrow_mut()
        .set_launcher(Box::new(launcher::DesktopLauncher::new(&editor)));
    {
        let session = session.clone();
        let ctx = ctx.clone();
        let editor = editor.clone();
        // Never unwinds: a render panic resets the App and, if it
        // persists, draws a one-line error (Session::render_guarded).
        view.set_source(Box::new(move |cols, rows| {
            let mut session = session.borrow_mut();
            editor.set_colors(session.text_style());
            session.render_guarded(cols, rows, &ctx.borrow())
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
        .child(&stack)
        .build();
    {
        // The editor has ended: show what it changed, and its status.
        let session = Rc::downgrade(&session);
        let window = window.downgrade();
        let view = view.downgrade();
        editor.set_on_end(move |message| {
            let (Some(session), Some(window), Some(view)) =
                (session.upgrade(), window.upgrade(), view.upgrade())
            else {
                return;
            };
            // Runs on an idle callback, never inside a session borrow.
            let mut s = session.borrow_mut();
            s.editor_ended(message);
            update_title(&window, &s);
            view.queue_draw();
        });
    }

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
        let editor = editor.clone();
        keys.connect_key_pressed(move |_, keyval, code, state| {
            // Every key belongs to the console editor while it runs.
            if editor.is_editing() {
                return glib::Propagation::Proceed;
            }
            let (keyval, state) = crate::platform::keys::normalise_key(keyval, code, state);
            set_held(&ctx, &view, held_after(keyval, true, state));
            let Some(key) = translate(keyval, state) else {
                return glib::Propagation::Stop;
            };
            let before = space_root(session.borrow().app());
            let effects = session.borrow_mut().handle_key_guarded(key);
            // The disk figures on screen belong to the drive left behind.
            if space_root(session.borrow().app()) != before {
                set_space(&mut ctx.borrow_mut(), Space::default());
            }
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
        keys.connect_key_released(move |_, keyval, code, state| {
            let (keyval, state) = crate::platform::keys::normalise_key(keyval, code, state);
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
        let editor = editor.clone();
        window.connect_close_request(move |_| {
            if session.borrow_mut().request_close() {
                // A console editor still running gets SIGHUP (nano saves
                // a changed buffer to NAME.save, vim keeps its swap file).
                editor.hang_up();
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
            if let Ok(s) = session.try_borrow() {
                root = space_root(s.app());
            }
            // After midnight a `TODAY` filter lists other files.
            if let Ok(mut s) = session.try_borrow_mut() {
                let changed = catch_unwind(AssertUnwindSafe(|| s.app_mut().tick()));
                if changed.unwrap_or(false) {
                    view.queue_draw();
                }
            }
            let before = ctx.borrow().clone();
            // A failure here must not take the window down (a panic in a
            // GTK callback aborts the process); keep the old values.
            let _ = catch_unwind(AssertUnwindSafe(|| update_clock(&mut ctx.borrow_mut())));
            if *ctx.borrow() != before {
                view.queue_draw();
            }
            let (ask, forget) = asking.borrow_mut().tick(&root);
            if forget && set_space(&mut ctx.borrow_mut(), Space::default()) {
                view.queue_draw();
            }
            if ask {
                let (ctx, asking, view) = (ctx.clone(), asking.clone(), view.downgrade());
                let (asked, session) = (root.clone(), session.clone());
                ask_space(&root, move |space| {
                    let Ok(current) = session.try_borrow().map(|s| space_root(s.app())) else {
                        asking.borrow_mut().pending = None;
                        return;
                    };
                    if !asking.borrow_mut().answered(&asked, &current) {
                        return;
                    }
                    if set_space(&mut ctx.borrow_mut(), space) {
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

/// Name of the grid page of the window's stack.
#[cfg(not(all(feature = "embedded-editor", target_os = "linux")))]
const GRID_PAGE: &str = "grid";

/// Without the feature `embedded-editor`: no editor page, nothing runs.
#[cfg(not(all(feature = "embedded-editor", target_os = "linux")))]
#[derive(Clone)]
struct EditorHost;

#[cfg(not(all(feature = "embedded-editor", target_os = "linux")))]
impl EditorHost {
    fn new(_stack: &gtk4::Stack, _view: &TermView) -> EditorHost {
        EditorHost
    }
    fn set_on_end(&self, _f: impl Fn(Option<String>) + 'static) {}
    fn set_colors(&self, _style: crate::grid::Style) {}
    fn is_editing(&self) -> bool {
        false
    }
    fn hang_up(&self) {}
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

/// The drive whose disk figures are shown: the one the Extended Statistics
/// window looks at, else the current one.
fn space_root(app: &App) -> PathBuf {
    let tree = app.tree();
    tree.path(app.statistics_drive().unwrap_or(tree.root()))
}

/// What the system says about a disk, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Space {
    size: Option<u64>,
    used: Option<u64>,
    free: Option<u64>,
}

/// Puts `space` into `ctx`; true if that changed something.
fn set_space(ctx: &mut RenderCtx, space: Space) -> bool {
    let old = Space {
        size: ctx.disk_size,
        used: ctx.disk_used,
        free: ctx.disk_free,
    };
    ctx.disk_size = space.size;
    ctx.disk_used = space.used;
    ctx.disk_free = space.free;
    old != space
}

/// Which drive the disk figures are being asked for. A query on a dead share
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

    /// True if the answer for `asked` is to be shown: it is the one waited
    /// for and `current`, the drive wanted now, is still that one (a key may
    /// have switched drives since the last tick).
    fn answered(&mut self, asked: &Path, current: &Path) -> bool {
        if self.pending.as_deref() != Some(asked) {
            return false;
        }
        self.pending = None;
        self.shown == asked && current == asked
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

/// Local date and time; file times in the local zone.
fn update_clock(ctx: &mut RenderCtx) {
    ctx.zone = Zone::Local;
    if let Ok(now) = glib::DateTime::now_local() {
        if let Ok(s) = now.format("%Y-%m-%d %H:%M") {
            ctx.datetime = s.to_string();
        }
    }
}

/// Asks for size, used and free space of the disk of `root` without
/// waiting; `done` gets the answer on the main loop.
fn ask_space(root: &Path, done: impl FnOnce(Space) + 'static) {
    let file = gio::File::for_path(PathBuf::from(root));
    let attributes = [
        gio::FILE_ATTRIBUTE_FILESYSTEM_SIZE,
        gio::FILE_ATTRIBUTE_FILESYSTEM_USED,
        gio::FILE_ATTRIBUTE_FILESYSTEM_FREE,
    ]
    .map(|a| a.as_str())
    .join(",");
    file.query_filesystem_info_async(
        &attributes,
        glib::Priority::LOW,
        gio::Cancellable::NONE,
        move |res| {
            let space = res.map(|info| {
                let get = |name: &str| {
                    info.has_attribute(name)
                        .then(|| info.attribute_uint64(name))
                };
                Space {
                    size: get(gio::FILE_ATTRIBUTE_FILESYSTEM_SIZE),
                    used: get(gio::FILE_ATTRIBUTE_FILESYSTEM_USED),
                    free: get(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE),
                }
            });
            done(space.unwrap_or_default());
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
        assert!(!q.answered(share, home), "late, for another drive");
        assert!(q.answered(home, home));
        assert_eq!(q.tick(home), (true, false), "asked again");
    }

    #[test]
    fn an_answer_after_a_drive_switch_is_not_shown() {
        let mut q = SpaceQuery::default();
        let (one, two) = (Path::new("/one"), Path::new("/two"));
        assert_eq!(q.tick(one), (true, true));
        // Switched by a key, before the next tick.
        assert!(!q.answered(one, two));
        // Back again before the next tick: asked anew.
        assert_eq!(q.tick(one), (true, false));
    }
}
