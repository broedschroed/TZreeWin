// SPDX-License-Identifier: GPL-3.0-or-later

//! F6 / F5: collapsing and expanding the directory tree. It only changes
//! what the Directory Window shows; nothing is released. Everything happens
//! in temporary directories.

mod common;

use std::fs;

use common::run_effects;
use tzw_core::app::{App, Effect};
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};

/// root: a/a1/a11, a/a2, b, one file in each directory but the root.
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir_all(p.join("a/a1/a11")).unwrap();
    fs::create_dir_all(p.join("a/a2")).unwrap();
    fs::create_dir(p.join("b")).unwrap();
    for n in ["a/fa", "a/a1/f1", "a/a1/a11/f11", "a/a2/f2", "b/fb"] {
        fs::write(p.join(n), n).unwrap();
    }
    let mut tree = Tree::new(p.to_path_buf());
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
    (t, App::new(tree))
}

fn press(app: &mut App, code: KeyCode) -> Vec<Effect> {
    app.handle_key(Key::plain(code))
}

fn ch(app: &mut App, c: char) -> Vec<Effect> {
    app.handle_key(Key::char(c))
}

/// Names of the shown directories below the root.
fn rows(app: &App) -> Vec<String> {
    app.dir_rows()[1..]
        .iter()
        .map(|&d| app.tree().dir_name(d).to_string_lossy().into_owned())
        .collect()
}

fn current(app: &App) -> String {
    let d = app.cursor().dir;
    app.tree().dir_name(d).to_string_lossy().into_owned()
}

/// Highlights the directory `name` (from the root downwards).
fn go_to(app: &mut App, name: &str) {
    press(app, KeyCode::Home);
    while current(app) != name {
        assert!(!press(app, KeyCode::Down).is_empty(), "no row {name}");
    }
}

fn listed(app: &App) -> Vec<String> {
    app.pane()
        .files
        .iter()
        .map(|r| {
            let f = &app.tree().files(r.dir)[r.idx];
            f.name.to_string_lossy().into_owned()
        })
        .collect()
}

const ALL: [&str; 5] = ["a", "a1", "a11", "a2", "b"];

#[test]
fn f6_hides_everything_below_and_brings_it_back() {
    let (_t, mut app) = sample();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::F(6));
    assert_eq!(rows(&app), ["a", "b"]);
    assert_eq!(current(&app), "a");
    press(&mut app, KeyCode::F(6));
    assert_eq!(rows(&app), ALL);
}

#[test]
fn f5_keeps_the_first_level() {
    let (_t, mut app) = sample();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::F(5));
    assert_eq!(rows(&app), ["a", "a1", "a2", "b"]);
    press(&mut app, KeyCode::F(5));
    assert_eq!(rows(&app), ALL);
}

#[test]
fn f5_opens_a_directory_collapsed_with_f6() {
    let (_t, mut app) = sample();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::F(6));
    press(&mut app, KeyCode::F(5));
    assert_eq!(rows(&app), ALL);
}

#[test]
fn collapsed_files_stay_listed_tagged_and_counted() {
    let (_t, mut app) = sample();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::F(6));
    ch(&mut app, 's');
    assert_eq!(listed(&app).len(), 5);
    press(&mut app, KeyCode::Esc);
    assert_eq!(rows(&app), ["a", "b"]);
    app.handle_key(Key::ctrl(KeyCode::Char('t')));
    assert_eq!(app.scope_stats().1.tagged, 5);
    ch(&mut app, 's');
    assert_eq!(listed(&app).len(), 5);
}

#[test]
fn a_jump_into_a_collapsed_branch_opens_it() {
    let (_t, mut app) = sample();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::F(6));
    ch(&mut app, 's');
    press(&mut app, KeyCode::Home);
    while listed(&app)[app.pane().file_row] != "f11" {
        assert!(!press(&mut app, KeyCode::Down).is_empty());
    }
    ch(&mut app, '\\');
    assert_eq!(current(&app), "a11");
    press(&mut app, KeyCode::Esc);
    assert!(rows(&app).contains(&"a11".to_string()), "{:?}", rows(&app));
    assert_eq!(current(&app), "a11");
}

#[test]
fn f3_keeps_the_branch_collapsed() {
    let (_t, mut app) = sample();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::F(6));
    let fx = press(&mut app, KeyCode::F(3));
    assert!(run_effects(&mut app, fx).is_some(), "no job ran");
    assert_eq!(rows(&app), ["a", "b"]);
}

#[test]
fn split_other_side_moves_to_the_collapsed_directory() {
    let (_t, mut app) = sample();
    go_to(&mut app, "a11");
    press(&mut app, KeyCode::F(8));
    press(&mut app, KeyCode::Tab);
    go_to(&mut app, "a");
    press(&mut app, KeyCode::F(6));
    assert_eq!(listed(&app), ["fa"]);
    press(&mut app, KeyCode::Tab);
    assert_eq!(current(&app), "a");
    assert_eq!(listed(&app), ["fa"]);
    assert_eq!(rows(&app), ["a", "b"]);
}

#[test]
fn split_other_side_in_a_file_window_stays() {
    let (_t, mut app) = sample();
    go_to(&mut app, "a11");
    press(&mut app, KeyCode::F(8));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Tab);
    go_to(&mut app, "a");
    press(&mut app, KeyCode::F(6));
    press(&mut app, KeyCode::Tab);
    assert_eq!(current(&app), "a11");
    assert_eq!(listed(&app), ["f11"]);
    assert_eq!(rows(&app), ["a", "b"]);
}

#[test]
fn f6_without_subdirectories_beeps() {
    let (_t, mut app) = sample();
    go_to(&mut app, "b");
    assert_eq!(press(&mut app, KeyCode::F(6)), [Effect::Beep]);
    assert_eq!(press(&mut app, KeyCode::F(5)), [Effect::Beep]);
}

#[test]
fn f5_without_a_second_level_beeps() {
    let (_t, mut app) = sample();
    go_to(&mut app, "a1");
    assert_eq!(press(&mut app, KeyCode::F(5)), [Effect::Beep]);
    assert_eq!(rows(&app), ALL);
}

#[test]
fn plus_opens_the_current_directory_only() {
    let (_t, mut app) = sample();
    go_to(&mut app, "a1");
    press(&mut app, KeyCode::F(6));
    go_to(&mut app, "a");
    press(&mut app, KeyCode::F(6));
    ch(&mut app, '+');
    assert_eq!(rows(&app), ["a", "a1", "a2", "b"]);
}

#[test]
fn star_opens_the_whole_branch() {
    let (_t, mut app) = sample();
    go_to(&mut app, "a1");
    press(&mut app, KeyCode::F(6));
    go_to(&mut app, "a");
    press(&mut app, KeyCode::F(6));
    ch(&mut app, '*');
    assert_eq!(rows(&app), ALL);
}

#[test]
fn release_clears_the_mark() {
    let (_t, mut app) = sample();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::F(6));
    let d = app.cursor().dir;
    assert!(app.tree().is_collapsed(d));
    ch(&mut app, '-');
    assert!(!app.tree().is_collapsed(d));
}

#[test]
fn collapsing_releases_nothing() {
    let (_t, mut app) = sample();
    press(&mut app, KeyCode::Down);
    let generation = app.tree().generation();
    press(&mut app, KeyCode::F(6));
    assert_eq!(app.tree().generation(), generation);
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    assert!(app.handle_key(Key::new(KeyCode::F(6), shift)).is_empty());
    assert_eq!(app.tree().attached_dirs().len(), 6);
}

#[test]
fn make_opens_the_collapsed_directory_and_the_levels_below() {
    let (_t, mut app) = sample();
    go_to(&mut app, "a1");
    press(&mut app, KeyCode::F(6));
    go_to(&mut app, "a");
    press(&mut app, KeyCode::F(6));
    ch(&mut app, 'm');
    for c in "a1/z".chars() {
        ch(&mut app, c);
    }
    let fx = press(&mut app, KeyCode::Enter);
    assert!(run_effects(&mut app, fx).is_some(), "no job ran");
    assert_eq!(rows(&app), ["a", "a1", "a11", "z", "a2", "b"]);
}

#[test]
fn a_directory_that_loses_its_subdirectories_is_no_longer_collapsed() {
    let (t, mut app) = sample();
    go_to(&mut app, "a");
    press(&mut app, KeyCode::F(6));
    fs::remove_dir_all(t.path().join("a/a1")).unwrap();
    fs::remove_dir_all(t.path().join("a/a2")).unwrap();
    let fx = press(&mut app, KeyCode::F(3));
    assert!(run_effects(&mut app, fx).is_some(), "no job ran");
    fs::create_dir(t.path().join("a/new")).unwrap();
    let fx = press(&mut app, KeyCode::F(3));
    assert!(run_effects(&mut app, fx).is_some(), "no job ran");
    assert_eq!(rows(&app), ["a", "new", "b"]);
}

/// Collapses `a`, returns to the root and types a Treespec into `a/a1/a11`.
fn treespec_into_collapsed(app: &mut App) {
    go_to(app, "a");
    press(app, KeyCode::F(6));
    press(app, KeyCode::Home);
    ch(app, '\\');
    for c in "a/a1/a11".chars() {
        ch(app, c);
    }
    assert_eq!(current(app), "a11");
    assert_eq!(rows(app), ALL);
}

#[test]
fn esc_in_the_treespec_collapses_what_typing_opened() {
    let (_t, mut app) = sample();
    let root = app.cursor().dir;
    treespec_into_collapsed(&mut app);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.cursor().dir, root);
    assert_eq!(rows(&app), ["a", "b"]);
}

#[test]
fn enter_and_shift_esc_keep_the_branch_open() {
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    for key in [Key::plain(KeyCode::Enter), Key::new(KeyCode::Esc, shift)] {
        let (_t, mut app) = sample();
        treespec_into_collapsed(&mut app);
        app.handle_key(key);
        assert_eq!(current(&app), "a11");
        assert_eq!(rows(&app), ALL);
    }
}

#[test]
fn esc_in_the_treespec_from_a_file_window_collapses_again() {
    let (_t, mut app) = sample();
    go_to(&mut app, "b");
    go_to(&mut app, "a");
    press(&mut app, KeyCode::F(6));
    go_to(&mut app, "b");
    press(&mut app, KeyCode::Enter);
    ch(&mut app, '\\');
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Backspace);
    for c in "a/a1".chars() {
        ch(&mut app, c);
    }
    assert_eq!(current(&app), "a1");
    press(&mut app, KeyCode::Esc);
    assert_eq!(current(&app), "b");
    assert_eq!(listed(&app), ["fb"]);
    assert_eq!(rows(&app), ["a", "b"]);
}

#[test]
fn esc_in_the_treespec_leaves_both_split_sides_consistent() {
    let (_t, mut app) = sample();
    go_to(&mut app, "a");
    press(&mut app, KeyCode::F(6));
    press(&mut app, KeyCode::F(8));
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Home);
    ch(&mut app, '\\');
    for c in "a/a1".chars() {
        ch(&mut app, c);
    }
    press(&mut app, KeyCode::Esc);
    assert_eq!(rows(&app), ["a", "b"]);
    press(&mut app, KeyCode::Tab);
    assert_eq!(current(&app), "a");
    assert_eq!(rows(&app), ["a", "b"]);
}
