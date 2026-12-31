// SPDX-License-Identifier: GPL-3.0-or-later

//! Tree outlining (manual 1.1): only the first level is logged at first;
//! `+` / Enter expand one level, `*` the whole branch, `-` releases it.

use std::fs;

use tzw_core::app::{run_request, App, Effect};
use tzw_core::keys::{Key, KeyCode};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};

/// root/{r.txt, a/{a.txt, b/{b.txt, c/{c.txt}}}, d/}; only the root logged.
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir_all(p.join("a/b/c")).unwrap();
    fs::create_dir(p.join("d")).unwrap();
    for f in ["r.txt", "a/a.txt", "a/b/b.txt", "a/b/c/c.txt"] {
        fs::write(p.join(f), "x").unwrap();
    }
    let mut tree = Tree::new(p.to_path_buf());
    let root = tree.root();
    log_dir(
        &mut tree,
        root,
        false,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    (t, App::new(tree))
}

fn ch(app: &mut App, c: char) -> Vec<Effect> {
    app.handle_key(Key::char(c))
}

fn code(app: &mut App, c: KeyCode) -> Vec<Effect> {
    app.handle_key(Key::plain(c))
}

/// Directory rows as "name" plus "+" while unlogged.
fn rows(app: &App) -> Vec<String> {
    let t = app.tree();
    app.dir_rows()
        .into_iter()
        .skip(1)
        .map(|d| {
            let mark = if t.is_logged(d) { "" } else { "+" };
            format!("{}{mark}", t.dir_name(d).to_string_lossy())
        })
        .collect()
}

#[test]
fn start_shows_one_level_unlogged() {
    let (_t, app) = sample();
    assert!(app.tree().is_logged(app.tree().root()));
    assert_eq!(rows(&app), ["a+", "d+"]);
}

#[test]
fn plus_and_equals_expand_one_level() {
    let (_t, mut app) = sample();
    code(&mut app, KeyCode::Down);
    ch(&mut app, '+');
    assert_eq!(rows(&app), ["a", "b+", "d+"]);
    assert_eq!(app.visible_files().len(), 1);
    code(&mut app, KeyCode::Down);
    ch(&mut app, '=');
    assert_eq!(rows(&app), ["a", "b", "c+", "d+"]);
}

#[test]
fn plus_on_a_logged_directory_keeps_the_deeper_levels() {
    let (t, mut app) = sample();
    code(&mut app, KeyCode::Down);
    ch(&mut app, '+');
    code(&mut app, KeyCode::Down);
    ch(&mut app, '+');
    code(&mut app, KeyCode::Up);
    fs::write(t.path().join("a/new.txt"), "x").unwrap();
    ch(&mut app, '+');
    assert_eq!(rows(&app), ["a", "b", "c+", "d+"]);
    assert_eq!(app.visible_files().len(), 2);
}

#[test]
fn enter_expands_an_unlogged_directory_then_opens_its_files() {
    let (_t, mut app) = sample();
    code(&mut app, KeyCode::Down);
    code(&mut app, KeyCode::Enter);
    assert_eq!(rows(&app), ["a", "b+", "d+"]);
    assert_eq!(*app.window(), tzw_core::keys::Window::Dir);
    code(&mut app, KeyCode::Enter);
    assert!(matches!(app.window(), tzw_core::keys::Window::File(_)));
}

#[test]
fn star_still_requests_the_whole_branch() {
    let (_t, mut app) = sample();
    code(&mut app, KeyCode::Down);
    let d = app.cursor().dir;
    assert!(ch(&mut app, '*').contains(&Effect::StartLog(d)));
}

#[test]
fn minus_releases_the_branch_and_its_tags() {
    let (_t, mut app) = sample();
    code(&mut app, KeyCode::Down);
    ch(&mut app, '+');
    ch(&mut app, 't'); // tags a's files, highlight moves on
    while app.tree().dir_name(app.cursor().dir) != "a" {
        code(&mut app, KeyCode::Up);
    }
    code(&mut app, KeyCode::Down);
    ch(&mut app, '+');
    code(&mut app, KeyCode::Up);
    ch(&mut app, '-');
    assert_eq!(rows(&app), ["a+", "d+"]);
    assert!(app.visible_files().is_empty());
    ch(&mut app, '+');
    assert_eq!(rows(&app), ["a", "b+", "d+"]);
    let a = app.cursor().dir;
    assert!(app.tree().files(a).iter().all(|f| !app.tree().is_tagged(f)));
    ch(&mut app, '_');
    assert_eq!(rows(&app), ["a+", "d+"]);
}

#[test]
fn minus_on_the_root_releases_everything() {
    let (_t, mut app) = sample();
    ch(&mut app, '-');
    assert_eq!(rows(&app), Vec::<String>::new());
    assert!(!app.tree().is_logged(app.tree().root()));
    ch(&mut app, '+');
    assert_eq!(rows(&app), ["a+", "d+"]);
}

#[test]
fn releasing_under_the_other_split_side_moves_it_up() {
    let (_t, mut app) = sample();
    code(&mut app, KeyCode::Down);
    ch(&mut app, '+');
    code(&mut app, KeyCode::Down); // on b
    code(&mut app, KeyCode::F(8));
    code(&mut app, KeyCode::Up); // left side on a
    ch(&mut app, '-');
    code(&mut app, KeyCode::Tab);
    let t = app.tree();
    assert_eq!(t.dir_name(app.cursor().dir), "a");
}

#[test]
fn treespec_logs_the_levels_it_walks_through() {
    let (_t, mut app) = sample();
    ch(&mut app, '\\');
    ch(&mut app, 'a');
    ch(&mut app, '\\');
    ch(&mut app, 'b');
    ch(&mut app, '\\');
    code(&mut app, KeyCode::Enter);
    assert_eq!(app.tree().dir_name(app.cursor().dir), "b");
    assert_eq!(rows(&app), ["a", "b", "c+", "d+"]);
}

#[test]
fn treespec_opened_on_an_unlogged_directory_logs_it() {
    let (_t, mut app) = sample();
    code(&mut app, KeyCode::Down);
    ch(&mut app, '\\');
    ch(&mut app, 'b');
    code(&mut app, KeyCode::Enter);
    assert_eq!(app.tree().dir_name(app.cursor().dir), "b");
}

#[test]
fn copying_into_an_unlogged_directory_does_not_list_it_partially() {
    let (t, mut app) = sample();
    code(&mut app, KeyCode::Enter); // root files
    ch(&mut app, 'c');
    code(&mut app, KeyCode::Enter);
    code(&mut app, KeyCode::End);
    for _ in 0..500 {
        code(&mut app, KeyCode::Backspace);
    }
    for c in t.path().join("d").to_str().unwrap().chars() {
        ch(&mut app, c);
    }
    let req = code(&mut app, KeyCode::Enter)
        .into_iter()
        .find_map(|e| match e {
            Effect::StartOp(r) => Some(r),
            _ => None,
        })
        .expect("copy request");
    let mut tree = app.take_tree_for_job(&req);
    let cancel = CancelToken::default();
    let report = run_request(&mut tree, &req, &cancel, &mut |_| {});
    app.finish_job(tree, &report, false);
    assert!(t.path().join("d/r.txt").exists());
    let d = app.tree().find_dir(&t.path().join("d")).unwrap();
    assert!(!app.tree().is_logged(d));
    assert!(app.tree().files(d).is_empty());
}

/// top/{start/{s.txt, sub/}, other/{o.txt}}; the tree starts at top/start.
fn below_top() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir_all(p.join("start/sub")).unwrap();
    fs::create_dir(p.join("other")).unwrap();
    fs::write(p.join("start/s.txt"), "x").unwrap();
    fs::write(p.join("other/o.txt"), "x").unwrap();
    let mut tree = Tree::new(p.join("start"));
    let root = tree.root();
    log_dir(
        &mut tree,
        root,
        false,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    (t, App::new(tree))
}

/// Opens Treespec and deletes the last component ("start/").
fn treespec_up(app: &mut App) {
    ch(app, '\\');
    for _ in 0.."start/".len() {
        code(app, KeyCode::Backspace);
    }
}

fn current(app: &App) -> std::path::PathBuf {
    app.tree().path(app.cursor().dir)
}

#[test]
fn treespec_climbs_above_the_start_directory() {
    let (t, mut app) = below_top();
    ch(&mut app, 't'); // tag the files of the start directory
    code(&mut app, KeyCode::Home);
    let start = app.tree().root();
    treespec_up(&mut app);
    code(&mut app, KeyCode::Enter);
    assert_eq!(current(&app), t.path());
    assert_eq!(app.tree().path(app.tree().root()), t.path());
    assert_eq!(rows(&app), ["other+", "start", "sub+"]);
    // The old branch keeps its id, files and tags.
    assert_eq!(app.tree().path(start), t.path().join("start"));
    assert!(app.tree().is_attached(start));
    let f = &app.tree().files(start)[0];
    assert!(app.tree().is_tagged(f));
}

#[test]
fn treespec_reaches_a_sibling_of_the_start_directory() {
    let (t, mut app) = below_top();
    treespec_up(&mut app);
    ch(&mut app, 'o');
    ch(&mut app, '\\');
    code(&mut app, KeyCode::Enter);
    assert_eq!(current(&app), t.path().join("other"));
    assert_eq!(app.visible_files().len(), 1);
}

#[test]
fn escape_after_climbing_returns_to_where_treespec_started() {
    let (t, mut app) = below_top();
    treespec_up(&mut app);
    code(&mut app, KeyCode::Esc);
    assert_eq!(current(&app), t.path().join("start"));
}
