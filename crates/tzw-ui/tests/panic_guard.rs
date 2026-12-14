// SPDX-License-Identifier: GPL-3.0-or-later

//! Final review I4: a panic on the UI thread (key handling, polling,
//! rendering) is caught, the App is put into a safe state and the session
//! keeps running; the crash log is written with mode 0600.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use tzw_core::app::{App, Effect};
use tzw_core::keys::{Key, KeyCode};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_ui::grid::{default_palette, Grid};
use tzw_ui::render::RenderCtx;
use tzw_ui::session::Session;

fn logged(path: &Path) -> Tree {
    let mut t = Tree::new(path.to_path_buf());
    let root = t.root();
    log_dir(
        &mut t,
        root,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    t
}

fn wait_idle(s: &mut Session) {
    let start = Instant::now();
    while s.busy() {
        s.poll_guarded();
        assert!(start.elapsed() < Duration::from_secs(10), "job hangs");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn message(s: &Session) -> String {
    s.app().message().unwrap_or("").to_string()
}

fn sample() -> (tempfile::TempDir, Session) {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "x").unwrap();
    fs::write(tmp.path().join("b.txt"), "x").unwrap();
    let mut app = App::new(logged(tmp.path()));
    // The tests look for whole names.
    app.set_ext_width(0);
    let s = Session::new(app);
    (tmp, s)
}

#[test]
fn a_panicking_key_is_contained_and_the_state_is_reset() {
    let (_tmp, mut s) = sample();
    // Normal File Window, rename prompt open.
    s.handle_key_guarded(Key::plain(KeyCode::Enter));
    s.handle_key_guarded(Key::char('r'));
    assert!(s.app().prompt().is_some());
    s.set_fault_hook(Some(Box::new(|_app, key| {
        if key == Some(Key::char('x')) {
            panic!("injected key fault");
        }
    })));
    let fx = s.handle_key_guarded(Key::char('x'));
    assert_eq!(fx, vec![Effect::Redraw]);
    let m = message(&s);
    assert!(m.starts_with("Internal error"), "{m}");
    assert!(m.contains("injected key fault"), "{m}");
    assert!(s.app().prompt().is_none(), "prompt not reset");
    // The tree is relogged; afterwards the session works as before.
    wait_idle(&mut s);
    s.set_fault_hook(None);
    s.handle_key_guarded(Key::plain(KeyCode::Down));
    assert_eq!(s.app().visible_files().len(), 2);
    assert_eq!(s.app().pane().file_row, 1);
}

#[test]
fn a_panicking_poll_is_contained() {
    let (_tmp, mut s) = sample();
    s.set_fault_hook(Some(Box::new(|_app, key| {
        if key.is_none() {
            panic!("injected poll fault");
        }
    })));
    assert!(s.poll_guarded());
    assert!(message(&s).starts_with("Internal error"), "{}", message(&s));
    s.set_fault_hook(None);
    wait_idle(&mut s);
    assert_eq!(s.app().visible_files().len(), 2);
}

#[test]
fn the_viewer_is_closed_after_a_panic() {
    let (tmp, mut s) = sample();
    s.handle_key_guarded(Key::plain(KeyCode::Enter));
    let fx = s.app_mut().open_viewer(&tmp.path().join("a.txt"));
    assert!(!fx.contains(&Effect::Beep));
    assert!(s.app().viewer().is_some());
    s.set_fault_hook(Some(Box::new(|_, _| panic!("boom"))));
    s.handle_key_guarded(Key::char('x'));
    s.set_fault_hook(None);
    assert!(s.app().viewer().is_none());
    wait_idle(&mut s);
}

#[test]
fn a_panicking_render_falls_back_to_an_error_grid() {
    let (_tmp, mut s) = sample();
    let ctx = RenderCtx::default();
    let g = s.render_guarded_with(100, 30, &ctx, &mut |_, _, _, _| panic!("render fault"));
    assert_eq!((g.cols, g.rows), (100, 30));
    let text: String = (0..g.rows).map(|r| g.text_of_row(r)).collect();
    assert!(text.contains("Internal error"), "{text}");
    // A render that panics once only: the retry after the reset draws.
    let mut first = true;
    let g = s.render_guarded_with(100, 30, &ctx, &mut |app, cols, rows, ctx| {
        if std::mem::take(&mut first) {
            panic!("once");
        }
        tzw_ui::render::render_with(app, cols, rows, ctx)
    });
    let text: String = (0..g.rows).map(|r| g.text_of_row(r)).collect();
    assert!(text.contains("a.txt"), "{text}");
    // The normal path renders as before.
    let g: Grid = s.render_guarded(100, 30, &ctx);
    assert!((0..g.rows).any(|r| g.text_of_row(r).contains("a.txt")));
    let _ = default_palette();
}

#[test]
fn the_crash_log_is_appended_with_mode_0600() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let path = tzw_ui::crash::crash_log_path(Some(tmp.path().as_os_str().into()), None).unwrap();
    assert_eq!(path, tmp.path().join("tzreewin/crash.log"));
    tzw_ui::crash::append_crash_log(&path, "first panic").unwrap();
    tzw_ui::crash::append_crash_log(&path, "second panic").unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("first panic") && text.contains("second panic"));
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    // Without XDG_STATE_HOME: ~/.local/state.
    assert_eq!(
        tzw_ui::crash::crash_log_path(None, Some("/home/u".into())),
        Some(Path::new("/home/u/.local/state/tzreewin/crash.log").to_path_buf())
    );
    // A relative XDG_STATE_HOME is ignored (XDG base directory spec).
    assert_eq!(
        tzw_ui::crash::crash_log_path(Some("rel".into()), Some("/h".into())),
        Some(Path::new("/h/.local/state/tzreewin/crash.log").to_path_buf())
    );
}
