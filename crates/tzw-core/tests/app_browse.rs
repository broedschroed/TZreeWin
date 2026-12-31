// SPDX-License-Identifier: GPL-3.0-or-later

//! F2: browsing for the directory of an input line. Everything happens in
//! temporary directories.

mod common;

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use common::*;
use tzw_core::app::{App, Effect, STALE_MSG};
use tzw_core::tree::{DirId, Tree};

/// root: a/{a1,a2,sub/s} b/{b1/} c/ .h/{x/} f
fn sample() -> (tempfile::TempDir, PathBuf, App) {
    // `tempdir` names start with a dot, which would be a hidden directory.
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let root = fs::canonicalize(t.path()).unwrap().join("root");
    make(
        &root,
        &["a/a1", "a/a2", "a/sub/s", "b/b1/", "c/", ".h/x/", "f"],
    );
    let app = app_on(&root);
    (t, root, app)
}

fn line(app: &App) -> String {
    app.input().expect("an input line").1.text.clone()
}

fn at(app: &App) -> PathBuf {
    let b = app.browse().expect("the browse window");
    app.tree().path(b.dir)
}

fn names(app: &App) -> Vec<String> {
    let t = app.tree();
    app.browse_rows()
        .into_iter()
        .skip(1)
        .map(|d| t.dir_name(d).to_string_lossy().into_owned())
        .collect()
}

fn work(app: &mut App) {
    while app.browse_tick() {}
}

fn tags(app: &App) -> usize {
    let t = app.tree();
    t.attached_dirs()
        .into_iter()
        .flat_map(|d| t.files(d))
        .filter(|f| t.is_tagged(f))
        .count()
}

/// The main window: directory, row, rows and tags.
fn main_state(app: &App) -> (DirId, usize, Vec<DirId>, usize, PathBuf) {
    let t = app.tree();
    (
        app.cursor().dir,
        app.cursor().row,
        app.dir_rows(),
        tags(app),
        t.path(t.root()),
    )
}

fn shown(p: &Path) -> String {
    p.display().to_string()
}

#[test]
fn f2_browses_from_the_directory_in_the_line_and_enter_takes_the_choice() {
    let (_t, root, mut app) = sample();
    go(&mut app, "a");
    press(&mut app, "Enter C-t C-c Enter");
    let before = app.visible_files().to_vec();
    assert_eq!(line(&app), shown(&root.join("a")));
    press(&mut app, "F2");
    assert_eq!(at(&app), root.join("a"));
    press(&mut app, "Tab");
    assert_eq!(at(&app), root.join("b"));
    press(&mut app, "Enter");
    assert!(app.browse().is_none());
    assert_eq!(line(&app), shown(&root.join("b")));
    assert_eq!(app.visible_files(), before);
    assert_eq!(app.cursor().dir, find(&app, "a").unwrap());
    act(&mut app, "Enter n");
    assert!(root.join("b/a1").exists());
}

#[test]
fn esc_leaves_the_line_and_the_main_window_as_they_were() {
    let (_t, _root, mut app) = sample();
    go(&mut app, "a/sub");
    press(&mut app, "A-g");
    set_line(&mut app, "somewhere else");
    let before = main_state(&app);
    press(&mut app, "F2 Down Down");
    press(&mut app, "Esc");
    assert!(app.browse().is_none());
    assert_eq!(line(&app), "somewhere else");
    assert_eq!(main_state(&app), before);
}

#[test]
fn a_blank_line_starts_at_the_last_choice_and_f4_goes_to_the_current() {
    let (_t, root, mut app) = sample();
    go(&mut app, "a");
    press(&mut app, "A-m");
    set_line(&mut app, "");
    press(&mut app, "F2");
    assert_eq!(at(&app), root.join("a"), "no choice yet: the current one");
    press(&mut app, "Tab Enter Esc");

    press(&mut app, "A-m");
    set_line(&mut app, "");
    press(&mut app, "F2");
    assert_eq!(at(&app), root.join("b"));
    press(&mut app, "F4");
    assert_eq!(at(&app), root.join("a"));
    press(&mut app, "Esc");
    // A path in the line goes before the last choice.
    set_line(&mut app, "sub");
    press(&mut app, "F2");
    assert_eq!(at(&app), root.join("a/sub"));
    press(&mut app, "Esc");
    // A directory still to be made: the nearest one there is.
    set_line(&mut app, &shown(&root.join("c/new/deeper")));
    press(&mut app, "F2");
    assert_eq!(at(&app), root.join("c"));
}

#[test]
fn moving_around_works_as_in_the_directory_window() {
    let (_t, root, mut app) = sample();
    go(&mut app, "a");
    press(&mut app, "A-m F2 Home");
    assert_eq!(at(&app), root);
    press(&mut app, "End");
    assert_eq!(at(&app), root.join("c"));
    press(&mut app, "Up Up");
    assert_eq!(at(&app), root.join("b"));
    press(&mut app, "Right Left");
    assert_eq!(at(&app), root.join("b"));
    press(&mut app, "C-Home");
    assert_eq!(at(&app), root.join(".h"));
    press(&mut app, "C-End");
    assert_eq!(at(&app), root.join("c"));
    press(&mut app, "S-Tab");
    assert_eq!(at(&app), root.join("b"));
    press(&mut app, "Backspace");
    assert_eq!(at(&app), root);
    press(&mut app, "S-A");
    assert_eq!(at(&app), root.join("a"));
    press(&mut app, "PgDn");
    assert_eq!(at(&app), root.join("c"));
    press(&mut app, "PgUp");
    assert_eq!(at(&app), root);
}

#[test]
fn minus_only_collapses_the_view() {
    let (_t, root, mut app) = sample();
    go(&mut app, "c");
    press(&mut app, "C-t A-m");
    set_line(&mut app, &shown(&root.join("a")));
    let before = app.dir_rows();
    press(&mut app, "F2 -");
    assert_eq!(names(&app), [".h", "x", "a", "b", "b1", "c"]);
    press(&mut app, "Down");
    assert_eq!(at(&app), root.join("b"));
    press(&mut app, "Up +");
    assert_eq!(names(&app), [".h", "x", "a", "sub", "b", "b1", "c"]);
    press(&mut app, "- Esc");
    assert_eq!(app.dir_rows(), before);
    assert!(app.tree().is_logged(find(&app, "a/sub").unwrap()));
}

#[test]
fn plus_and_star_really_log_without_reading_anything_twice() {
    let t = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(t.path()).unwrap();
    make(&root, &["a/one/two/f", "b/x", "keep"]);
    let mut tree = Tree::new(root.clone());
    let r = tree.root();
    tzw_core::tree::log_dir(
        &mut tree,
        r,
        false,
        &Default::default(),
        &Default::default(),
        &mut |_| {},
    )
    .unwrap();
    let mut app = App::new(tree);
    press(&mut app, "C-t Down");
    assert!(!app.tree().is_logged(find(&app, "a").unwrap()));
    press(&mut app, "A-g");
    set_line(&mut app, "");
    press(&mut app, "F2 +");
    assert!(app.tree().is_logged(find(&app, "a").unwrap()));
    assert!(find(&app, "a/one").is_some());
    assert!(!app.tree().is_logged(find(&app, "a/one").unwrap()));

    press(&mut app, "Home *");
    work(&mut app);
    assert!(app.tree().is_logged(find(&app, "a/one/two").unwrap()));
    assert!(app.tree().is_logged(find(&app, "b").unwrap()));
    assert_eq!(tags(&app), 1, "the root is not read again");
    press(&mut app, "Esc");
    assert!(app.input().is_some());
}

#[test]
fn esc_first_stops_a_running_log() {
    let (_t, _root, mut app) = sample();
    go(&mut app, "a");
    press(&mut app, "-");
    press(&mut app, "A-g F2 *");
    press(&mut app, "Esc");
    assert!(app.browse().is_some());
    assert!(!app.browse_tick());
    press(&mut app, "Esc");
    assert!(app.browse().is_none());
}

#[test]
fn backspace_goes_above_the_start_of_the_tree_and_leaves_it_where_it_was() {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    make(&base, &["start/in/f", "beside/deep/"]);
    let mut app = app_on(&base.join("start"));
    press(&mut app, "C-t Down Enter C-c Enter F2 Home");
    let before_root = base.join("start");
    assert_eq!(at(&app), before_root);
    press(&mut app, "Backspace");
    assert_eq!(at(&app), base);
    press(&mut app, "S-B +");
    press(&mut app, "Down");
    assert_eq!(at(&app), base.join("beside/deep"));
    press(&mut app, "Enter");
    assert_eq!(line(&app), shown(&base.join("beside/deep")));
    assert_eq!(app.tree().path(app.tree().root()), before_root);
    assert_eq!(app.dir_rows().len(), 2);
    assert_eq!(tags(&app), 1);
    act(&mut app, "Enter n");
    assert!(base.join("beside/deep/f").exists());
}

#[test]
fn a_line_outside_the_tree_is_browsed_from_there() {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    make(&base, &["start/x/", "other/sub/f"]);
    let mut app = app_on(&base.join("start"));
    press(&mut app, "Down A-g");
    set_line(&mut app, &shown(&base.join("other/sub")));
    press(&mut app, "F2");
    assert_eq!(at(&app), base.join("other/sub"));
    press(&mut app, "Enter");
    assert_eq!(app.tree().path(app.tree().root()), base.join("start"));
    act(&mut app, "Enter");
    assert!(base.join("other/sub/x").is_dir());
}

#[test]
fn f2_in_a_treespec_takes_the_directory_and_esc_still_returns() {
    let (_t, root, mut app) = sample();
    go(&mut app, "c");
    press(&mut app, "\\ F2");
    assert_eq!(at(&app), root.join("c"));
    press(&mut app, "Home Down Down Down");
    assert_eq!(at(&app), root.join("a"));
    assert_eq!(app.cursor().dir, find(&app, "c").unwrap());
    press(&mut app, "Enter");
    assert_eq!(line(&app), format!("{}/", shown(&root.join("a"))));
    assert_eq!(app.cursor().dir, find(&app, "a").unwrap());
    press(&mut app, "Esc");
    assert_eq!(app.cursor().dir, find(&app, "c").unwrap());
}

#[test]
fn hidden_directories_follow_the_setting_and_a_hidden_start_shows_them_there() {
    let (_t, root, mut app) = sample();
    press(&mut app, "C-h");
    go(&mut app, "a");
    press(&mut app, "A-g F2");
    assert!(!names(&app).contains(&".h".to_string()));
    press(&mut app, "C-h");
    assert!(names(&app).contains(&".h".to_string()));
    press(&mut app, "C-h Esc");
    set_line(&mut app, &shown(&root.join(".h/x")));
    press(&mut app, "F2");
    assert_eq!(at(&app), root.join(".h/x"));
    press(&mut app, "Enter");
    assert!(!app.tree().show_hidden(), "the main window is as before");
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn a_chosen_name_that_is_not_utf8_stays_that_directory() {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    let odd = OsStr::from_bytes(b"caf\xe9");
    fs::create_dir(base.join(odd)).unwrap();
    fs::write(base.join("f"), "x").unwrap();
    let mut app = app_on(&base);
    press(&mut app, "Enter c Enter F2 Down Enter");
    assert!(line(&app).contains('\u{fffd}'));
    act(&mut app, "Enter");
    assert!(base.join(odd).join("f").exists());
}

#[test]
fn f2_elsewhere_does_nothing() {
    let (_t, _root, mut app) = sample();
    press(&mut app, "f F2");
    assert!(app.browse().is_none());
    press(&mut app, "Esc F2");
    assert!(app.browse().is_none());
}

#[test]
fn a_relog_while_browsing_cancels_the_command() {
    let (_t, root, mut app) = sample();
    press(&mut app, "Enter c F2");
    let fresh = logged(&root, true);
    let r = app.tree().root();
    app.install_log(r, fresh);
    assert!(app.browse().is_none());
    assert!(app.input().is_none());
    assert_eq!(app.message(), Some(STALE_MSG));
}

#[test]
fn a_split_screen_keeps_both_sides_while_browsing() {
    let (_t, root, mut app) = sample();
    go(&mut app, "a");
    press(&mut app, "F8 Tab");
    go(&mut app, "b");
    press(&mut app, "Tab Enter c Enter");
    assert_eq!(line(&app), shown(&root.join("b")));
    let fx = press(&mut app, "F2 Down Enter");
    assert!(!fx.iter().any(|e| matches!(e, Effect::StartOp(_))));
    assert_eq!(line(&app), shown(&root.join("b/b1")));
    assert!(app.is_split());
}

#[test]
fn an_unreadable_parent_does_not_take_the_tree_and_its_tags_away() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap().join("locked");
    make(&base, &["start/f", "other/"]);
    let mut app = app_on(&base.join("start"));
    press(&mut app, "C-t");
    let mode = |m| fs::set_permissions(&base, fs::Permissions::from_mode(m)).unwrap();
    // It can be passed through but not listed.
    mode(0o100);
    press(&mut app, "Enter c Enter F2 Backspace +");
    press(&mut app, "*");
    work(&mut app);
    let before = names(&app);
    press(&mut app, "Esc");
    set_line(&mut app, &shown(&base.join("other")));
    press(&mut app, "F2");
    let at_other = at(&app);
    press(&mut app, "Esc Esc");
    mode(0o700);
    assert_eq!(before, ["start"]);
    assert_eq!(at_other, base.join("other"));
    assert_eq!(tags(&app), 1);
    assert_eq!(app.tree().path(app.tree().root()), base.join("start"));
}

/// Two directories whose lossy names are the same.
fn twins() -> (tempfile::TempDir, PathBuf, App) {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    for n in [b"a\xfe", b"a\xff"] {
        fs::create_dir_all(base.join(OsStr::from_bytes(n)).join("in")).unwrap();
    }
    let app = app_on(&base);
    (t, base, app)
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn a_treespec_takes_exactly_the_directory_picked_among_equal_lossy_names() {
    let (_t, base, mut app) = twins();
    let second = base.join(OsStr::from_bytes(b"a\xff"));
    press(&mut app, "\\ F2 Down Tab Enter");
    assert_eq!(app.tree().path(app.cursor().dir), second);
    // Typing below the picked directory stays below it.
    press(&mut app, "i");
    assert_eq!(app.tree().path(app.cursor().dir), second.join("in"));
    press(&mut app, "Enter");
    assert_eq!(app.tree().path(app.cursor().dir), second.join("in"));
    // So does taking it from the history.
    press(&mut app, "Home \\ Up Enter");
    assert_eq!(app.tree().path(app.cursor().dir), second.join("in"));
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn a_typed_lossy_name_that_fits_two_directories_leads_nowhere() {
    let (_t, _base, mut app) = twins();
    press(&mut app, "\\ a");
    let fx = app.handle_key(tzw_core::keys::Key::char('\u{fffd}'));
    assert_eq!(fx, [Effect::Beep]);
}
