// SPDX-License-Identifier: GPL-3.0-or-later

//! A console editor (nano, vim, ...) inside the window (feature
//! `embedded-editor`): the window's [`gtk4::Stack`] shows a VTE terminal
//! page instead of the grid until the editor ends.
//!
//! [`EditorHost::start`] puts a fresh `vte4::Terminal` (window font, the
//! scheme's general text colors, no scrollback) on the editor page, spawns
//! the argv as given (no shell) in the directory of the first file and
//! focuses the terminal. When the child ends (any status) or cannot be
//! spawned, the grid page is shown again, the terminal is dropped, the grid
//! gets the focus and the end callback (re-read the files, message) runs from
//! an idle callback, so it never meets a borrowed [`crate::session::Session`].
//!
//! While a terminal is up ([`EditorHost::is_editing`]) the window's key
//! controller leaves every key to VTE. Closing the window sends the editor
//! SIGHUP ([`EditorHost::hang_up`]): nano writes a modified buffer to
//! `NAME.save`, vim keeps its swap file.
//!
//! The spawn goes through the C function, not the `&str` binding: file names
//! need not be UTF-8 and reach the editor byte for byte.

use std::cell::{Cell, RefCell};
use std::ffi::{CString, OsStr, OsString};
use std::os::raw::c_char;
use std::os::unix::ffi::OsStrExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{glib, pango};
use vte4::prelude::*;

use super::term::{rgba, TermView};
use crate::colors::CHOICES;
use crate::grid::{Color, Style};
use crate::launch::{child_path, editor_end_message, EmbeddedError};

/// Name of the grid page of the stack.
pub(super) const GRID_PAGE: &str = "grid";
const EDITOR_PAGE: &str = "editor";

/// Called on the main loop after the editor page is gone, with the message
/// to show (none after exit status 0).
type EndCallback = Box<dyn Fn(Option<String>)>;

struct Running {
    /// Tells the callbacks of an older terminal apart.
    serial: u64,
    terminal: vte4::Terminal,
    pid: Option<glib::Pid>,
}

struct Inner {
    stack: gtk4::Stack,
    view: TermView,
    font: pango::FontDescription,
    colors: Cell<Style>,
    running: RefCell<Option<Running>>,
    serial: Cell<u64>,
    on_end: RefCell<Option<EndCallback>>,
}

/// The editor page of the window; cheap to clone (shared).
#[derive(Clone)]
pub(super) struct EditorHost {
    inner: Rc<Inner>,
}

impl EditorHost {
    /// The host for `stack`, whose grid page is `view`.
    pub fn new(stack: &gtk4::Stack, view: &TermView) -> EditorHost {
        EditorHost {
            inner: Rc::new(Inner {
                stack: stack.clone(),
                view: view.clone(),
                font: view.font(),
                colors: Cell::new(crate::colors::Scheme::default().palette().normal),
                running: RefCell::new(None),
                serial: Cell::new(0),
                on_end: RefCell::new(None),
            }),
        }
    }

    /// What runs after the editor page is gone (see [`EndCallback`]).
    pub fn set_on_end(&self, f: impl Fn(Option<String>) + 'static) {
        *self.inner.on_end.borrow_mut() = Some(Box::new(f));
    }

    /// The colors for the next terminal (the general text of the scheme).
    pub fn set_colors(&self, style: Style) {
        self.inner.colors.set(style);
    }

    /// True while the editor page is shown: keys belong to the editor.
    pub fn is_editing(&self) -> bool {
        self.inner.running.borrow().is_some()
    }

    /// Sends the running editor SIGHUP (the window is closing).
    pub fn hang_up(&self) {
        let pid = self.inner.running.borrow().as_ref().and_then(|r| r.pid);
        if let Some(pid) = pid {
            // SAFETY: kill(2) takes plain integers. The pid is our child,
            // not reaped yet: `child-exited` (VTE reaps first) clears it at
            // once, before anything else runs on the main loop.
            unsafe {
                libc::kill(pid.0, libc::SIGHUP);
            }
        }
    }

    /// Shows the editor page and starts `argv` in `dir`; Ok once the page is
    /// shown (the spawn itself finishes later).
    pub fn start(&self, argv: Vec<OsString>, dir: &Path) -> Result<(), EmbeddedError> {
        if self.is_editing() {
            return Err(EmbeddedError::Failed("an editor is already running".into()));
        }
        if argv.is_empty() {
            return Err(EmbeddedError::Failed("no program".into()));
        }
        let argv = argv
            .iter()
            .map(|a| c_string(a))
            .collect::<Result<Vec<_>, _>>()?;
        let dir = c_string(dir.as_os_str())?;
        let mut path = OsString::from("PATH=");
        path.push(child_path());
        let env = vec![c_string(&path)?];

        let terminal = self.new_terminal();
        let serial = self.inner.serial.get() + 1;
        self.inner.serial.set(serial);
        *self.inner.running.borrow_mut() = Some(Running {
            serial,
            terminal: terminal.clone(),
            pid: None,
        });
        self.inner.stack.add_named(&terminal, Some(EDITOR_PAGE));
        self.inner.stack.set_visible_child_name(EDITOR_PAGE);
        terminal.grab_focus();

        {
            let host = self.clone();
            terminal.connect_child_exited(move |_, status| {
                // VTE has reaped the child: its pid may be reused from now
                // on, so `hang_up` must not use it any more.
                if let Some(r) = host.inner.running.borrow_mut().as_mut() {
                    if r.serial == serial {
                        r.pid = None;
                    }
                }
                host.finish(serial, editor_end_message(exit_code(status)));
            });
        }
        // The editor reads the terminal size when it starts: spawn once the
        // page has its size (the first frame with an allocation), not with
        // VTE's 80x24 default.
        let host = self.clone();
        let job = RefCell::new(Some((argv, dir, env)));
        terminal.add_tick_callback(move |terminal, _| {
            if terminal.width() <= 0 || terminal.height() <= 0 {
                return glib::ControlFlow::Continue;
            }
            let job = job.borrow_mut().take();
            if let Some((argv, dir, env)) = job {
                let host = host.clone();
                spawn(terminal, &argv, &dir, &env, move |result| match result {
                    Ok(pid) => {
                        if let Some(r) = host.inner.running.borrow_mut().as_mut() {
                            if r.serial == serial {
                                r.pid = Some(pid);
                            }
                        }
                    }
                    Err(e) => host.finish(serial, Some(format!("Cannot start the editor: {e}"))),
                });
            }
            glib::ControlFlow::Break
        });
        Ok(())
    }

    fn new_terminal(&self) -> vte4::Terminal {
        let terminal = vte4::Terminal::new();
        terminal.set_font(Some(&self.inner.font));
        let style = self.inner.colors.get();
        let palette = palette(style.fg, style.bg).map(rgba);
        let palette: Vec<&gtk4::gdk::RGBA> = palette.iter().collect();
        terminal.set_colors(Some(&rgba(style.fg)), Some(&rgba(style.bg)), &palette);
        terminal.set_scrollback_lines(0);
        terminal.set_hexpand(true);
        terminal.set_vexpand(true);
        terminal.add_controller(clipboard_keys(&terminal));
        terminal
    }

    /// Back to the grid after the terminal `serial` ended (on an idle
    /// callback: the spawn callback may come while the session is busy).
    fn finish(&self, serial: u64, message: Option<String>) {
        let host = self.clone();
        glib::idle_add_local_once(move || {
            let running = {
                let mut slot = host.inner.running.borrow_mut();
                match slot.as_ref() {
                    Some(r) if r.serial == serial => slot.take(),
                    _ => None,
                }
            };
            let Some(running) = running else {
                return;
            };
            let stack = &host.inner.stack;
            stack.set_visible_child_name(GRID_PAGE);
            stack.remove(&running.terminal);
            host.inner.view.grab_focus();
            if let Some(f) = host.inner.on_end.borrow().as_ref() {
                f(message);
            }
        });
    }
}

/// Ctrl-Shift-V pastes the clipboard, Ctrl-Shift-C copies the selection
/// (VTE itself only knows Shift-Insert, Ctrl-Shift-Insert and the middle
/// button). Other keys go on to the terminal.
fn clipboard_keys(terminal: &vte4::Terminal) -> gtk4::EventControllerKey {
    use gtk4::gdk::{Key, ModifierType as M};
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = terminal.downgrade();
    keys.connect_key_pressed(move |_, key, _, state| {
        let mods = state & (M::CONTROL_MASK | M::SHIFT_MASK | M::ALT_MASK | M::SUPER_MASK);
        let Some(t) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        if mods != (M::CONTROL_MASK | M::SHIFT_MASK) {
            return glib::Propagation::Proceed;
        }
        match key.to_lower() {
            Key::v => {
                t.paste_clipboard();
                glib::Propagation::Stop
            }
            Key::c => {
                if t.has_selection() {
                    t.copy_clipboard_format(vte4::Format::Text);
                }
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    });
    keys
}

/// Least contrast (WCAG ratio) of a palette color against the background.
const MIN_CONTRAST: f64 = 2.0;

/// The 16 ANSI colors from the scheme's own colors ([`CHOICES`], the CGA
/// set), in ANSI order. A color too close to the background `bg` (blue on
/// the delivered dark blue) is replaced by its bright twin, or by the text
/// color `fg` if that is no better. Black (0) stays: programs use it as a
/// background.
pub(super) fn palette(fg: Color, bg: Color) -> [Color; 16] {
    let c = |name: &str| {
        CHOICES
            .iter()
            .find(|(n, _)| *n == name)
            .map(|&(_, c)| c)
            .unwrap_or(fg)
    };
    let base = [
        c("Black"),
        c("Red"),
        c("Green"),
        c("Brown"),
        c("Blue"),
        c("Magenta"),
        c("Cyan"),
        c("Light gray"),
        c("Dark gray"),
        c("Bright red"),
        c("Bright green"),
        c("Yellow"),
        c("Bright blue"),
        c("Bright magenta"),
        c("Bright cyan"),
        c("White"),
    ];
    let mut out = base;
    for (i, slot) in out.iter_mut().enumerate().skip(1) {
        if contrast(base[i], bg) >= MIN_CONTRAST {
            continue;
        }
        let twin = base[i ^ 8];
        *slot = if contrast(twin, bg) >= MIN_CONTRAST {
            twin
        } else {
            fg
        };
    }
    out
}

/// WCAG contrast ratio of two colors (1 to 21).
fn contrast(a: Color, b: Color) -> f64 {
    let lum = |c: Color| {
        let ch = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.039_28 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn c_string(s: &OsStr) -> Result<CString, EmbeddedError> {
    CString::new(s.as_bytes())
        .map_err(|_| EmbeddedError::Failed("a NUL byte in the command".into()))
}

/// The exit status from the wait status VTE reports; 128 + N after signal N
/// (as shells show it).
pub(super) fn exit_code(wait_status: i32) -> i32 {
    if libc::WIFEXITED(wait_status) {
        libc::WEXITSTATUS(wait_status)
    } else if libc::WIFSIGNALED(wait_status) {
        128 + libc::WTERMSIG(wait_status)
    } else {
        wait_status
    }
}

type SpawnDone = Box<dyn FnOnce(Result<glib::Pid, glib::Error>)>;

unsafe extern "C" fn spawned(
    _terminal: *mut vte4::ffi::VteTerminal,
    pid: glib::ffi::GPid,
    error: *mut glib::ffi::GError,
    data: glib::ffi::gpointer,
) {
    use glib::translate::FromGlibPtrNone;
    // SAFETY: `data` is the box made in `spawn`, handed over exactly once;
    // `error` is null or a valid GError owned by VTE (copied here).
    let done: Box<SpawnDone> = unsafe { Box::from_raw(data as *mut SpawnDone) };
    let result = match unsafe { Option::<glib::Error>::from_glib_none(error) } {
        Some(e) => Err(e),
        None => Ok(glib::Pid(pid)),
    };
    // A panic must not unwind into C.
    let _ = catch_unwind(AssertUnwindSafe(move || done(result)));
}

/// `vte_terminal_spawn_async` with byte strings: `argv` (program first, an
/// absolute path, no PATH search), `env` added to ours, in `dir`; `done` gets
/// the child's pid or the error on the main loop.
fn spawn(
    terminal: &vte4::Terminal,
    argv: &[CString],
    dir: &CString,
    env: &[CString],
    done: impl FnOnce(Result<glib::Pid, glib::Error>) + 'static,
) {
    use glib::translate::{IntoGlib, ToGlibPtr};
    let list = |v: &[CString]| -> Vec<*mut c_char> {
        v.iter()
            .map(|s| s.as_ptr() as *mut c_char)
            .chain(std::iter::once(std::ptr::null_mut()))
            .collect()
    };
    let mut argv = list(argv);
    let mut env = list(env);
    let done: Box<SpawnDone> = Box::new(Box::new(done));
    // SAFETY: the pointer arrays are NULL-terminated and, like `dir`, live
    // until the call returns (VTE copies them before it returns). The
    // callback gets `done` back exactly once (VTE always calls it).
    unsafe {
        vte4::ffi::vte_terminal_spawn_async(
            terminal.to_glib_none().0,
            vte4::PtyFlags::DEFAULT.into_glib(),
            dir.as_ptr(),
            argv.as_mut_ptr(),
            env.as_mut_ptr(),
            // VTE puts the child into a systemd user scope of its own
            // (vte-spawn-*.scope), as in GNOME Terminal; kept: harmless, and
            // the SIGHUP / pty hangup reaches it there too.
            glib::SpawnFlags::DEFAULT.into_glib(),
            None,
            std::ptr::null_mut(),
            None,
            -1,
            std::ptr::null_mut(),
            Some(spawned),
            Box::into_raw(done) as glib::ffi::gpointer,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::exit_code;

    #[test]
    fn palette_is_readable_on_the_background() {
        use super::{contrast, palette, MIN_CONTRAST};
        use crate::grid::Color;
        let navy = Color::rgb(0x00, 0x00, 0x80);
        let off_white = Color::rgb(0xe6, 0xe6, 0xe6);
        let p = palette(off_white, navy);
        assert_eq!(
            p[4],
            Color::rgb(0x55, 0x55, 0xff),
            "blue becomes bright blue"
        );
        assert_eq!(p[2], Color::rgb(0x00, 0xaa, 0x00), "green stays");
        assert_eq!(p[0], Color::rgb(0, 0, 0), "black stays");
        for (i, &c) in p.iter().enumerate().skip(1) {
            assert!(contrast(c, navy) >= MIN_CONTRAST, "{i}: {c:?}");
        }
        let white = Color::rgb(0xff, 0xff, 0xff);
        let p = palette(Color::rgb(0, 0, 0), white);
        assert_eq!(
            p[15],
            Color::rgb(0xaa, 0xaa, 0xaa),
            "white becomes its twin"
        );
        assert_eq!(p[11], Color::rgb(0xaa, 0x55, 0x00), "yellow becomes brown");
        for (i, &c) in p.iter().enumerate().skip(1) {
            assert!(contrast(c, white) >= MIN_CONTRAST, "{i}: {c:?}");
        }
    }

    #[test]
    fn wait_status_gives_the_exit_code() {
        assert_eq!(exit_code(0), 0);
        assert_eq!(exit_code(3 << 8), 3);
        assert_eq!(exit_code(libc::SIGKILL), 128 + 9);
        assert_eq!(exit_code(libc::SIGHUP), 128 + 1);
    }
}
