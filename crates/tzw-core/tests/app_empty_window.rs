// SPDX-License-Identifier: GPL-3.0-or-later

//! There is no empty file window: opening one stays in the Directory Window,
//! and a job that takes the last file away leads back to it.

mod common;

use common::{act, app_on, go, make, press, set_line};
use tzw_core::app::App;
use tzw_core::keys::Window;
use tzw_core::view::WindowKind;

fn assert_dir_window(app: &App) {
    assert_eq!(*app.window(), Window::Dir);
    assert!(!app.pane().tags_only);
    assert_eq!(app.pane().file_row, 0);
}

fn filter(app: &mut App, text: &str) {
    press(app, "f");
    set_line(app, text);
    press(app, "Enter");
}

#[test]
fn enter_on_an_empty_directory_stays() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["empty/", "a.txt"]);
    let mut app = app_on(t.path());
    let empty = go(&mut app, "empty");
    for k in ["Enter", "b"] {
        press(&mut app, k);
        assert_dir_window(&app);
        assert_eq!(app.cursor().dir, empty, "{k}");
        assert_eq!(app.message(), Some("No files"), "{k}");
    }
}

#[test]
fn enter_with_nothing_matching_says_so() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt"]);
    let mut app = app_on(t.path());
    filter(&mut app, "*.zzz");
    for k in ["Enter", "b", "s", "g"] {
        press(&mut app, k);
        assert_dir_window(&app);
        assert_eq!(app.message(), Some("No files match the filter"), "{k}");
    }
}

#[test]
fn deleting_the_last_file_returns_to_the_directory_window() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["one/a.txt", "b.txt"]);
    let mut app = app_on(t.path());
    let one = go(&mut app, "one");
    press(&mut app, "Enter");
    assert_eq!(*app.window(), Window::File(WindowKind::Normal));
    act(&mut app, "d y");
    assert!(!t.path().join("one/a.txt").exists());
    assert_dir_window(&app);
    assert_eq!(app.cursor().dir, one);
    assert!(app.visible_files().is_empty());
    // The result of the operation is still shown.
    assert!(app.message().is_some());
}

#[test]
fn moving_the_last_file_returns_from_showall() {
    let t = tempfile::tempdir().unwrap();
    let away = tempfile::tempdir().unwrap();
    make(t.path(), &["sub/a.txt"]);
    let mut app = app_on(t.path());
    press(&mut app, "s");
    assert_eq!(*app.window(), Window::File(WindowKind::Showall));
    press(&mut app, "m Enter");
    set_line(&mut app, &away.path().display().to_string());
    act(&mut app, "Enter");
    assert!(away.path().join("a.txt").exists());
    assert_dir_window(&app);
}

#[test]
fn the_other_split_side_leaves_too() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["one/a.txt", "two/b.txt"]);
    let mut app = app_on(t.path());
    go(&mut app, "one");
    // Both sides in the Branch window of `one`.
    press(&mut app, "b F8");
    act(&mut app, "d y");
    assert_dir_window(&app);
    let other = app.inactive_pane().unwrap();
    assert_eq!(other.window, Window::Dir);
    assert!(other.files.is_empty());
    press(&mut app, "Tab");
    assert_dir_window(&app);
}

#[test]
fn the_other_split_side_lists_its_directory_again() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt", "b.log"]);
    let mut app = app_on(t.path());
    // The other side lists only the tagged a.txt (Tags-Only).
    press(&mut app, "Enter t F8 Tab C-Enter Tab");
    assert_eq!(app.inactive_pane().unwrap().files.len(), 1);
    press(&mut app, "Home");
    act(&mut app, "d y");
    assert_eq!(*app.window(), Window::File(WindowKind::Normal));
    let other = app.inactive_pane().unwrap();
    assert_eq!(other.window, Window::Dir);
    assert!(!other.tags_only);
    // The small file window of its directory, not the empty Tags-Only list.
    assert_eq!(other.files.len(), 1);
}

#[test]
fn a_filter_change_stays_in_the_file_window() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter");
    filter(&mut app, "*.zzz");
    assert!(app.visible_files().is_empty());
    assert_eq!(*app.window(), Window::File(WindowKind::Normal));
}
