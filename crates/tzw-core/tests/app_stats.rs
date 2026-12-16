// SPDX-License-Identifier: GPL-3.0-or-later

//! `/` and `?`: the Extended Statistics window. Everything happens in
//! temporary directories; mounts are given as a list.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::*;
use tzw_core::app::{App, Effect, HelpTopic};
use tzw_core::keys::{Key, KeyCode, Window};
use tzw_core::mounts::Mounts;
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};
use tzw_core::view::Stats;

fn write(p: &Path, size: usize) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, vec![b'x'; size]).unwrap();
}

/// base/a/{1.txt(10), 2.bin(20), d/3.txt(30)} and base/b/4(5), with `a`
/// logged; the mounts are those of `points`.
fn sample_on(mounts: impl FnOnce(&Path) -> Mounts) -> (tempfile::TempDir, PathBuf, App) {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    write(&base.join("a/1.txt"), 10);
    write(&base.join("a/2.bin"), 20);
    write(&base.join("a/d/3.txt"), 30);
    write(&base.join("b/4"), 5);
    let mut tree = Tree::with_mounts(base.join("a"), mounts(&base));
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    (t, base, App::new(tree))
}

fn sample() -> (tempfile::TempDir, PathBuf, App) {
    sample_on(|_| Mounts::fixed(Vec::new()))
}

/// L, the path, Enter; reads one level as the session does.
fn log_path(app: &mut App, path: &Path) {
    press(app, "l");
    set_line(app, path.to_str().unwrap());
    for e in app.handle_key(key("Enter")) {
        if let Effect::LogDrive(d) = e {
            let mut sub = Tree::with_mounts(app.tree().path(d), app.tree().mounts().clone());
            let top = sub.root();
            log_dir(
                &mut sub,
                top,
                false,
                &LogOptions::default(),
                &CancelToken::default(),
                &mut |_| {},
            )
            .unwrap();
            app.install_level(d, sub);
        }
    }
}

fn shown_drive(app: &App) -> PathBuf {
    let s = app.statistics().expect("the statistics window");
    app.tree().path(s.drive)
}

fn counts(s: Stats) -> (usize, u64) {
    (s.files, s.bytes)
}

fn state(app: &App) -> (DirId, usize, Window, usize) {
    let t = app.tree();
    let tagged = t
        .attached_dirs()
        .into_iter()
        .flat_map(|d| t.files(d))
        .filter(|f| t.is_tagged(f))
        .count();
    (app.pane().dir, app.cursor().row, app.pane().window, tagged)
}

#[test]
fn opens_on_slash_and_question_mark_and_closes_on_esc_and_enter() {
    let (_t, base, mut app) = sample();
    assert!(app.statistics().is_none());
    for open in ["/", "?", "S-?", "S-/"] {
        for close in ["Esc", "Enter"] {
            assert_eq!(press(&mut app, open), vec![Effect::Redraw], "{open}");
            assert_eq!(shown_drive(&app), base.join("a"));
            assert_eq!(press(&mut app, close), vec![Effect::Redraw], "{close}");
            assert!(app.statistics().is_none());
            assert_eq!(*app.window(), Window::Dir, "{close} did nothing else");
        }
    }
    // Also in a file window, which stays open.
    press(&mut app, "Enter /");
    assert!(app.statistics().is_some());
    press(&mut app, "Esc");
    assert!(app.statistics().is_none());
    assert!(matches!(app.window(), Window::File(_)));
}

#[test]
fn counts_cover_the_drive() {
    let (_t, _base, mut app) = sample();
    // Tag 2.bin, filter on *.txt, stay in the directory window.
    press(&mut app, "Enter Down t Esc f");
    set_line(&mut app, "*.txt");
    press(&mut app, "Enter /");
    let s = app.statistics().unwrap();
    assert_eq!(counts(s.total), (3, 60));
    assert_eq!(counts(s.matching), (2, 40));
    assert_eq!((s.total.tagged, s.total.tagged_bytes), (1, 20));
    assert_eq!(s.logged_dirs, 2);
    // The list of the current window: the files of `a` that match.
    assert_eq!(counts(s.shown), (1, 10));
}

#[test]
fn what_is_shown_follows_the_current_window_and_hidden_files_do_not_count() {
    let (_t, base, mut app) = sample();
    write(&base.join("a/.f"), 100);
    let r = app.tree().root();
    log_dir(
        app.tree_mut(),
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    app.refresh();
    press(&mut app, "s /");
    let s = app.statistics().unwrap();
    assert_eq!(counts(s.total), (4, 160));
    assert_eq!(counts(s.shown), (4, 160));
    press(&mut app, "Esc C-h /");
    let s = app.statistics().unwrap();
    assert_eq!(counts(s.total), (3, 60));
    assert_eq!(counts(s.shown), (3, 60));
}

#[test]
fn other_keys_beep_and_change_nothing() {
    let (_t, _base, mut app) = sample();
    press(&mut app, "/");
    let before = state(&app);
    for k in [
        "Up", "Down", "t", "C-t", "f", "l", "q", "+", "-", "*", "/", "C-Enter", "A-r", "F8", "Tab",
        "C-F3",
    ] {
        assert_eq!(press(&mut app, k), vec![Effect::Beep], "{k}");
        assert!(app.statistics().is_some(), "{k}");
        assert_eq!(state(&app), before, "{k}");
        assert!(app.prompt().is_none(), "{k}");
    }
    assert_eq!(press(&mut app, "F3"), vec![Effect::Redraw]);
    assert!(app.statistics().is_some());
    assert_eq!(
        press(&mut app, "F1"),
        vec![Effect::OpenManual(HelpTopic::Statistics)]
    );
    assert!(app.statistics().is_some());
}

#[test]
fn drive_keys_look_without_moving() {
    let (_t, base, mut app) = sample();
    // One drive: nothing to look at.
    press(&mut app, "/ >");
    assert_eq!(shown_drive(&app), base.join("a"));
    press(&mut app, "Esc");
    log_path(&mut app, &base.join("b"));
    press(&mut app, "<");
    let dir = app.pane().dir;
    let root = app.tree().root();
    press(&mut app, "/");
    assert_eq!(shown_drive(&app), base.join("a"));
    for k in [">", ".", "<", ","] {
        let before = shown_drive(&app);
        assert_eq!(press(&mut app, k), vec![Effect::Redraw], "{k}");
        assert_ne!(shown_drive(&app), before, "{k}");
        assert_eq!(app.pane().dir, dir, "{k}");
        assert_eq!(app.tree().root(), root, "{k}");
    }
    press(&mut app, ">");
    let s = app.statistics().unwrap();
    assert_eq!(counts(s.total), (1, 5));
    assert_eq!(s.logged_dirs, 1);
    // The displayed files are those of the window, whatever is looked at.
    assert_eq!(counts(s.shown), (2, 30));
}

#[test]
fn opens_on_the_drive_of_the_highlighted_file() {
    let (_t, base, mut app) = sample();
    log_path(&mut app, &base.join("b"));
    press(&mut app, "<");
    // Global lists `a` first, `b` last.
    press(&mut app, "g");
    app.handle_key(Key::plain(KeyCode::End));
    press(&mut app, "/");
    assert_eq!(shown_drive(&app), base.join("b"));
}

#[test]
fn released_drive_falls_back() {
    let points = Arc::new(Mutex::new(Vec::new()));
    let source = points.clone();
    let (_t, base, mut app) = sample_on(|base| {
        source.lock().unwrap().push(base.join("b"));
        Mounts::from_source(Arc::new(move || source.lock().unwrap().clone()))
    });
    log_path(&mut app, &base.join("b"));
    press(&mut app, "< / >");
    assert_eq!(shown_drive(&app), base.join("b"));
    // Unmounted elsewhere: the drive on it is dropped.
    points.lock().unwrap().clear();
    app.mounts_changed_elsewhere();
    assert_eq!(app.tree().drives().len(), 1);
    assert_eq!(shown_drive(&app), base.join("a"));
    assert_eq!(app.statistics().unwrap().total.files, 3);
}

#[test]
fn an_internal_error_closes_the_window() {
    let (_t, _base, mut app) = sample();
    press(&mut app, "/");
    app.reset_after_error();
    assert!(app.statistics().is_none());
}

#[test]
fn the_figures_follow_the_tree_while_the_window_is_open() {
    let (_t, base, mut app) = sample();
    press(&mut app, "/");
    assert_eq!(app.statistics().unwrap().total.files, 3);
    write(&base.join("a/6"), 1);
    let r = app.tree().root();
    log_dir(
        app.tree_mut(),
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    app.refresh();
    let s = app.statistics().unwrap();
    assert_eq!(counts(s.total), (4, 61));
    assert_eq!(counts(s.shown), (3, 31));
}
