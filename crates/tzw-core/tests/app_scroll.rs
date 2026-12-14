// SPDX-License-Identifier: GPL-3.0-or-later

//! Jumps to logged and unlogged directories, the scroll keys, centering and
//! the jumps to tenths of a list. Everything happens in temporary
//! directories.

mod common;

use std::fs;

use common::press;
use tzw_core::app::{App, Effect};
use tzw_core::keys::{Key, KeyCode, Window};
use tzw_core::mounts::Mounts;
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};

/// Logs one level of `tree`.
fn one_level(mut tree: Tree) -> App {
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        false,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    App::new(tree)
}

/// root: the directories a, b, c and the files f00..f49; only the root is
/// logged.
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    for d in ["a", "b", "c"] {
        fs::create_dir(t.path().join(d)).unwrap();
    }
    for i in 0..50 {
        fs::write(t.path().join(format!("f{i:02}")), "x").unwrap();
    }
    let mut app = one_level(Tree::new(t.path().to_path_buf()));
    app.set_page_rows(10);
    (t, app)
}

/// [`sample`] in the file window at row 20, scroll 15.
fn files() -> (tempfile::TempDir, App) {
    let (t, mut app) = sample();
    press(&mut app, "Enter");
    for _ in 0..24 {
        press(&mut app, "Down");
    }
    for _ in 0..4 {
        press(&mut app, "Up");
    }
    assert_eq!(at(&app), (20, 15));
    (t, app)
}

fn at(app: &App) -> (usize, usize) {
    (app.pane().file_row, app.pane().scroll)
}

fn current(app: &App) -> String {
    let d = app.cursor().dir;
    if app.tree().parent(d).is_none() {
        return ".".into();
    }
    app.tree().dir_name(d).to_string_lossy().into_owned()
}

fn center(app: &mut App) -> Vec<Effect> {
    app.handle_key(Key::plain(KeyCode::Center))
}

#[test]
fn ctrl_up_and_down_scroll_and_keep_the_entry() {
    let (_t, mut app) = files();
    assert_eq!(press(&mut app, "C-Up"), [Effect::Redraw]);
    assert_eq!(at(&app), (20, 16));
    let (_t, mut app) = files();
    press(&mut app, "C-Down");
    assert_eq!(at(&app), (20, 14));
}

#[test]
fn ctrl_up_and_down_keep_the_highlight_at_the_edge() {
    let (_t, mut app) = files();
    for _ in 0..5 {
        press(&mut app, "C-Up");
    }
    assert_eq!(at(&app), (20, 20));
    press(&mut app, "C-Up");
    assert_eq!(at(&app), (21, 21));

    let (_t, mut app) = files();
    for _ in 0..4 {
        press(&mut app, "C-Down");
    }
    assert_eq!(at(&app), (20, 11));
    press(&mut app, "C-Down");
    assert_eq!(at(&app), (19, 10));
}

#[test]
fn ctrl_up_and_down_do_nothing_at_the_end_of_the_list() {
    let (_t, mut app) = files();
    press(&mut app, "End");
    assert_eq!(at(&app), (49, 40));
    assert!(press(&mut app, "C-Up").is_empty());
    assert_eq!(at(&app), (49, 40));
    press(&mut app, "Home");
    assert!(press(&mut app, "C-Down").is_empty());
    assert_eq!(at(&app), (0, 0));
}

#[test]
fn ctrl_pgup_moves_the_entry_to_the_bottom_then_pages() {
    let (_t, mut app) = files();
    press(&mut app, "C-PgUp");
    assert_eq!(at(&app), (20, 11));
    press(&mut app, "C-PgUp");
    assert_eq!(at(&app), (10, 1));
}

#[test]
fn ctrl_pgdn_moves_the_entry_to_the_top_then_pages() {
    let (_t, mut app) = files();
    press(&mut app, "C-PgDn");
    assert_eq!(at(&app), (20, 20));
    press(&mut app, "C-PgDn");
    assert_eq!(at(&app), (30, 30));
}

#[test]
fn ctrl_paging_reaches_both_ends() {
    let (_t, mut app) = files();
    for _ in 0..10 {
        press(&mut app, "C-PgUp");
    }
    assert_eq!(at(&app), (0, 0));
    assert!(press(&mut app, "C-PgUp").is_empty());
    for _ in 0..10 {
        press(&mut app, "C-PgDn");
    }
    assert_eq!(at(&app), (49, 40));
    assert!(press(&mut app, "C-PgDn").is_empty());
}

#[test]
fn center_puts_the_entry_in_the_middle() {
    let (_t, mut app) = files();
    press(&mut app, "C-Up");
    assert_eq!(center(&mut app), [Effect::Redraw]);
    assert_eq!(at(&app), (20, 15));
    assert!(center(&mut app).is_empty());
    press(&mut app, "Home");
    assert!(center(&mut app).is_empty());
    assert_eq!(at(&app), (0, 0));
    press(&mut app, "End");
    center(&mut app);
    assert_eq!(at(&app), (49, 40));
}

#[test]
fn shift_digit_jumps_to_tenths() {
    let (_t, mut app) = files();
    press(&mut app, "S-5");
    assert_eq!(app.pane().file_row, 24);
    press(&mut app, "S-9");
    assert_eq!(app.pane().file_row, 44);
    press(&mut app, "S-1");
    assert_eq!(app.pane().file_row, 4);
}

#[test]
fn plain_digit_still_spell_jumps() {
    let t = tempfile::tempdir().unwrap();
    for n in ["1a", "2b", "9zz"] {
        fs::write(t.path().join(n), n).unwrap();
    }
    let mut app = one_level(Tree::new(t.path().to_path_buf()));
    press(&mut app, "Enter 9");
    assert_eq!(app.pane().file_row, 2);
}

#[test]
fn scroll_keys_work_in_the_directory_window() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..49 {
        fs::create_dir(t.path().join(format!("d{i:02}"))).unwrap();
    }
    let mut app = one_level(Tree::new(t.path().to_path_buf()));
    app.set_page_rows(10);
    press(&mut app, "S-5");
    assert_eq!(current(&app), "d23");
    center(&mut app);
    assert_eq!(app.pane().scroll, 19);
    press(&mut app, "C-Up");
    assert_eq!((current(&app).as_str(), app.pane().scroll), ("d23", 20));
    press(&mut app, "C-PgDn");
    assert_eq!((current(&app).as_str(), app.pane().scroll), ("d23", 24));
    press(&mut app, "C-PgDn");
    assert_eq!((current(&app).as_str(), app.pane().scroll), ("d33", 34));
}

/// [`sample`] with a and c logged too.
fn logged_and_unlogged() -> (tempfile::TempDir, App) {
    let (t, mut app) = sample();
    press(&mut app, "Down + Down Down + Home");
    (t, app)
}

#[test]
fn shift_up_down_go_to_logged_and_pgup_pgdn_to_unlogged() {
    let (_t, mut app) = logged_and_unlogged();
    press(&mut app, "S-Down");
    assert_eq!(current(&app), "a");
    press(&mut app, "S-Down");
    assert_eq!(current(&app), "c");
    press(&mut app, "S-Up");
    assert_eq!(current(&app), "a");
    press(&mut app, "S-PgDn");
    assert_eq!(current(&app), "b");
    press(&mut app, "End S-PgUp");
    assert_eq!(current(&app), "b");
}

#[test]
fn jump_without_target_beeps() {
    let (_t, mut app) = logged_and_unlogged();
    assert_eq!(press(&mut app, "S-Up"), [Effect::Beep]);
    assert_eq!(press(&mut app, "S-PgUp"), [Effect::Beep]);
    assert_eq!(current(&app), ".");
    press(&mut app, "End");
    assert_eq!(press(&mut app, "S-Down"), [Effect::Beep]);
    assert_eq!(press(&mut app, "S-PgDn"), [Effect::Beep]);
    assert_eq!(current(&app), "c");
}

#[test]
fn a_mount_point_counts_as_unlogged() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    for d in ["a", "m"] {
        fs::create_dir(base.join(d)).unwrap();
    }
    let mounts = Mounts::fixed(vec![base.join("m")]);
    let mut app = one_level(Tree::with_mounts(base, mounts));
    press(&mut app, "Down + Home S-PgDn");
    assert_eq!(current(&app), "m");
    assert_eq!(
        press(&mut app, "Home S-Down S-Down"),
        [Effect::Redraw, Effect::Redraw, Effect::Beep]
    );
    assert_eq!(current(&app), "a");
}

#[test]
fn shift_up_down_do_nothing_in_a_file_window() {
    let (_t, mut app) = files();
    assert!(press(&mut app, "S-Down").is_empty());
    assert_eq!(
        app.window(),
        &Window::File(tzw_core::view::WindowKind::Normal)
    );
    assert_eq!(at(&app), (20, 15));
}

#[test]
fn scroll_keys_on_an_empty_list_do_nothing() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("e")).unwrap();
    fs::write(t.path().join("e/x"), "x").unwrap();
    let mut app = one_level(Tree::new(t.path().to_path_buf()));
    // Only a filter change leaves a file window without files.
    press(&mut app, "Down + Enter f * . z Enter");
    assert!(app.pane().files.is_empty());
    for k in ["C-Up", "C-Down", "C-PgUp", "C-PgDn", "S-1", "S-9"] {
        assert!(press(&mut app, k).is_empty(), "{k}");
    }
    assert!(center(&mut app).is_empty());
    assert_eq!(at(&app), (0, 0));
}
