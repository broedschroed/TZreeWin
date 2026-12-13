// SPDX-License-Identifier: GPL-3.0-or-later

//! Ctrl-H: hidden files and directories (names starting with `.`).
//! Everything happens in temporary directories.

mod common;

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;

use common::*;
use tzw_core::app::{App, Effect, OpRequest};
use tzw_core::keys::{Key, KeyCode, Window};
use tzw_core::tree::Tree;

fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    make(
        t.path(),
        &[
            ".dot",
            "a",
            "b",
            "d/.env",
            "d/plain",
            "d/.git/config",
            "d/.git/objects/o1",
            "d/sub/s",
            "e/x",
        ],
    );
    let app = app_on(t.path());
    (t, app)
}

fn rows(app: &App) -> Vec<String> {
    let t = app.tree();
    app.dir_rows()
        .into_iter()
        .skip(1)
        .map(|d| t.dir_name(d).to_string_lossy().into_owned())
        .collect()
}

fn files(app: &App) -> Vec<String> {
    let t = app.tree();
    app.visible_files()
        .iter()
        .map(|r| t.files(r.dir)[r.idx].name.to_string_lossy().into_owned())
        .collect()
}

fn current_name(app: &App) -> String {
    let r = app.cursor().file.expect("a highlighted file");
    app.tree().files(r.dir)[r.idx]
        .name
        .to_string_lossy()
        .into_owned()
}

fn tagged(app: &App) -> Vec<String> {
    let t = app.tree();
    let mut out = Vec::new();
    for d in t.attached_dirs() {
        for f in t.files(d) {
            if t.is_tagged(f) {
                out.push(f.name.to_string_lossy().into_owned());
            }
        }
    }
    out.sort();
    out
}

const HIDE: &str = "C-h";

#[test]
fn hidden_entries_are_shown_by_default() {
    let (_t, app) = sample();
    assert!(app.tree().show_hidden());
    assert_eq!(rows(&app), ["d", ".git", "objects", "sub", "e"]);
    assert_eq!(files(&app), [".dot", "a", "b"]);
}

#[test]
fn ctrl_h_removes_hidden_entries_from_every_list_and_count() {
    let (_t, mut app) = sample();
    press(&mut app, HIDE);
    assert!(!app.tree().show_hidden());
    assert_eq!(rows(&app), ["d", "sub", "e"]);
    assert_eq!(files(&app), ["a", "b"]);
    assert_eq!(app.scope_stats().0.files, 5);
    press(&mut app, "s");
    assert_eq!(files(&app), ["a", "b", "plain", "s", "x"]);
    press(&mut app, "Esc");
    go(&mut app, "d");
    press(&mut app, "b");
    assert_eq!(files(&app), ["plain", "s"]);
    press(&mut app, "Esc");
    press(&mut app, HIDE);
    assert_eq!(rows(&app), ["d", ".git", "objects", "sub", "e"]);
}

#[test]
fn hidden_files_are_not_tagged_with_the_others_and_keep_their_tags() {
    let (_t, mut app) = sample();
    press(&mut app, HIDE);
    press(&mut app, "C-t");
    assert_eq!(tagged(&app), ["a", "b", "plain", "s", "x"]);
    press(&mut app, HIDE);
    press(&mut app, "C-t");
    press(&mut app, HIDE);
    press(&mut app, "C-u");
    assert_eq!(tagged(&app), [".dot", ".env", "config", "o1"]);
    // Inverting leaves them alone too.
    press(&mut app, "C-i t");
    assert_eq!(
        tagged(&app),
        [".dot", ".env", "a", "b", "config", "o1", "plain", "s", "x"]
    );
}

#[test]
fn commands_on_tagged_files_leave_hidden_ones_out() {
    let (t, mut app) = sample();
    press(&mut app, "C-t");
    press(&mut app, HIDE);
    press(&mut app, "s C-d");
    let fx = press(&mut app, "y");
    let Some(Effect::StartOp(OpRequest::Files(plan))) =
        fx.iter().find(|e| matches!(e, Effect::StartOp(_)))
    else {
        panic!("no request: {fx:?}");
    };
    assert_eq!(plan.items.len(), 5);
    run_effects(&mut app, fx);
    assert!(t.path().join(".dot").exists());
    assert!(t.path().join("d/.env").exists());
    assert!(t.path().join("d/.git/config").exists());
    assert!(!t.path().join("a").exists());
}

#[test]
fn a_highlighted_directory_that_vanishes_gives_way_to_its_ancestor() {
    let (_t, mut app) = sample();
    go(&mut app, "d/.git/objects");
    press(&mut app, HIDE);
    assert_eq!(app.cursor().dir, find(&app, "d").unwrap());
    assert_eq!(files(&app), ["plain"]);
}

#[test]
fn a_file_window_of_a_hidden_directory_closes() {
    let (_t, mut app) = sample();
    go(&mut app, "d/.git");
    press(&mut app, "Enter");
    press(&mut app, HIDE);
    assert_eq!(*app.window(), Window::Dir);
    assert_eq!(app.cursor().dir, find(&app, "d").unwrap());
}

#[test]
fn a_highlighted_hidden_file_passes_the_highlight_to_the_next_one() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &[".a", ".b", "c", "d", ".e", "f"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter");
    // Name order: .a .b .e c d f, or with the dot ignored; go to `d`.
    while current_name(&app) != "d" {
        press(&mut app, "Down");
    }
    press(&mut app, HIDE);
    assert_eq!(current_name(&app), "d");
    press(&mut app, HIDE);
    while current_name(&app) != ".b" {
        press(&mut app, "Up");
    }
    let before = files(&app);
    let at = app.cursor().row;
    let next = before[at..].iter().find(|n| !n.starts_with('.')).cloned();
    press(&mut app, HIDE);
    assert_eq!(Some(current_name(&app)), next);
}

#[test]
fn directory_keys_skip_hidden_directories() {
    let (_t, mut app) = sample();
    press(&mut app, HIDE);
    go(&mut app, "d");
    press(&mut app, "Right");
    assert_eq!(app.cursor().dir, find(&app, "d/sub").unwrap());
    press(&mut app, "C-Home");
    assert_eq!(app.cursor().dir, find(&app, "d/sub").unwrap());
}

#[test]
fn a_treespec_into_a_hidden_directory_shows_hidden_entries_again() {
    let (t, mut app) = sample();
    press(&mut app, HIDE);
    press(&mut app, "\\");
    set_line(&mut app, &format!("{}/d/", t.path().display()));
    assert!(!app.tree().show_hidden());
    app.handle_key(Key::char('.'));
    assert!(app.tree().show_hidden());
    assert_eq!(app.cursor().dir, find(&app, "d/.git").unwrap());
    assert!(
        app.message().unwrap().contains("Hidden"),
        "{:?}",
        app.message()
    );
    // Cancelling puts everything back.
    press(&mut app, "Esc");
    assert!(!app.tree().show_hidden());
    assert_eq!(app.cursor().dir, app.tree().root());

    press(&mut app, "\\");
    set_line(&mut app, &format!("{}/d/.git/", t.path().display()));
    press(&mut app, "Enter");
    assert!(app.tree().show_hidden());
    assert_eq!(app.cursor().dir, find(&app, "d/.git").unwrap());
    // The preference itself only changes with Ctrl-H.
    assert!(!app.hidden_preference());
}

#[test]
fn tab_in_a_treespec_cycles_through_visible_directories_only() {
    let (t, mut app) = sample();
    press(&mut app, HIDE);
    press(&mut app, "\\");
    set_line(&mut app, &format!("{}/d/", t.path().display()));
    press(&mut app, "Tab");
    assert_eq!(app.cursor().dir, find(&app, "d/sub").unwrap());
    press(&mut app, "Tab");
    assert_eq!(app.cursor().dir, find(&app, "d/sub").unwrap());
    assert!(!app.tree().show_hidden());
}

#[test]
fn starting_inside_a_hidden_directory_shows_hidden_entries() {
    // `tempdir` names start with a dot themselves.
    let plain = || tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let t = plain();
    make(t.path(), &[".conf/x/.y"]);
    let mut app = App::new(Tree::new(t.path().join(".conf/x")));
    assert!(app.set_hidden_preference(false));
    assert!(app.tree().show_hidden());
    assert!(!app.hidden_preference());

    let t2 = plain();
    make(t2.path(), &["sub/.y"]);
    let mut app = app_on(t2.path());
    assert!(!app.set_hidden_preference(false));
    assert!(!app.tree().show_hidden());
}

#[test]
fn a_directory_with_only_hidden_files_is_not_empty() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["d/.keep"]);
    let mut app = app_on(t.path());
    press(&mut app, HIDE);
    go(&mut app, "d");
    let fx = press(&mut app, "d");
    assert_eq!(fx, [Effect::Beep]);
    assert!(app.message().unwrap().contains("not empty"));
}

#[test]
fn mirror_graft_rename_and_prune_take_hidden_entries_along() {
    let (t, mut app) = sample();
    let out = tempfile::tempdir().unwrap();
    press(&mut app, HIDE);
    go(&mut app, "d");
    press(&mut app, "A-m");
    set_line(&mut app, &out.path().display().to_string());
    act(&mut app, "Enter Enter");
    assert!(out.path().join("d/.env").exists());
    assert!(out.path().join("d/.git/objects/o1").exists());

    go(&mut app, "d");
    press(&mut app, "r");
    set_line(&mut app, "moved");
    act(&mut app, "Enter");
    assert!(t.path().join("moved/.git/config").exists());

    go(&mut app, "moved");
    press(&mut app, "A-g");
    set_line(&mut app, &t.path().join("e").display().to_string());
    act(&mut app, "Enter");
    assert!(t.path().join("e/moved/.git/config").exists());

    go(&mut app, "e/moved");
    press(&mut app, "A-p p r u n e");
    act(&mut app, "Enter");
    assert!(!t.path().join("e/moved").exists());
    assert!(!app.tree().show_hidden());
}

#[test]
fn a_directory_renamed_to_a_hidden_name_leaves_the_highlight_on_its_parent() {
    let (_t, mut app) = sample();
    press(&mut app, HIDE);
    go(&mut app, "d/sub");
    press(&mut app, "r");
    set_line(&mut app, ".sub");
    act(&mut app, "Enter");
    assert_eq!(app.cursor().dir, find(&app, "d").unwrap());
}

#[test]
fn hiding_applies_to_both_sides_of_a_split_screen() {
    let (_t, mut app) = sample();
    go(&mut app, "d/.git");
    press(&mut app, "F8 Tab");
    press(&mut app, HIDE);
    assert_eq!(app.cursor().dir, find(&app, "d").unwrap());
    let other = app.inactive_pane().unwrap();
    assert_eq!(other.dir, find(&app, "d").unwrap());
    assert_eq!(other.files.len(), 1);
}

#[test]
fn a_refresh_keeps_the_tags_of_hidden_files() {
    let (_t, mut app) = sample();
    press(&mut app, "C-t");
    press(&mut app, HIDE);
    act(&mut app, "F3");
    press(&mut app, HIDE);
    assert_eq!(tagged(&app).len(), 9);
}

#[test]
fn hidden_names_need_not_be_utf8() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join(OsStr::from_bytes(b".caf\xe9")), "x").unwrap();
    fs::write(t.path().join(OsStr::from_bytes(b"caf\xe9")), "x").unwrap();
    let mut app = app_on(t.path());
    press(&mut app, HIDE);
    assert_eq!(app.visible_files().len(), 1);
}

#[test]
fn ctrl_h_in_an_input_line_does_nothing() {
    let (_t, mut app) = sample();
    press(&mut app, "f");
    app.handle_key(Key::ctrl(KeyCode::Char('h')));
    assert!(app.tree().show_hidden());
}
