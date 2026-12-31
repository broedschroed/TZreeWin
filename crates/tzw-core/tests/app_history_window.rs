// SPDX-License-Identifier: GPL-3.0-or-later

//! The history window of a command line (manual 3.6).

mod common;

use common::*;
use tzw_core::app::App;

fn files(app: &App) -> Vec<String> {
    let t = app.tree();
    (app.visible_files().iter())
        .map(|r| t.files(r.dir)[r.idx].name.to_string_lossy().into_owned())
        .collect()
}

fn line(app: &App) -> String {
    app.input().expect("a line").1.text.clone()
}

/// Texts of the open window and the highlighted one.
fn window(app: &App) -> (Vec<String>, String) {
    let (rows, sel) = app.history_window().expect("a history window");
    let texts: Vec<String> = rows.iter().map(|r| r.text.to_owned()).collect();
    let selected = texts[sel].clone();
    (texts, selected)
}

/// A file window with three filters in the history.
fn three_filters(t: &tempfile::TempDir) -> App {
    make(t.path(), &["a.c", "b.h", "c.o"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter");
    for f in ["*.c", "*.h", "*.o"] {
        press(&mut app, "f");
        set_line(&mut app, f);
        press(&mut app, "Enter");
    }
    app
}

#[test]
fn up_and_down_open_the_list_at_the_newest_and_oldest() {
    let t = tempfile::tempdir().unwrap();
    let mut app = three_filters(&t);
    press(&mut app, "f Up");
    assert_eq!(window(&app).0, ["*.c", "*.h", "*.o"]);
    assert_eq!(window(&app).1, "*.o");
    press(&mut app, "Up Enter");
    assert!(app.history_window().is_none());
    assert_eq!(line(&app), "*.h", "taken into the line, not performed");
    assert_eq!(files(&app), ["c.o"]);
    press(&mut app, "Enter");
    assert_eq!(files(&app), ["b.h"]);

    press(&mut app, "f Down");
    assert_eq!(window(&app).1, "*.c");
    press(&mut app, "End Home Esc");
    assert!(app.history_window().is_none());
    assert_eq!(line(&app), "", "Esc leaves the line as it was");
}

#[test]
fn delete_removes_unmarked_entries_only() {
    let t = tempfile::tempdir().unwrap();
    let mut app = three_filters(&t);
    press(&mut app, "f Up Insert Delete");
    assert_eq!(window(&app).0, ["*.c", "*.h", "*.o"], "marked stays");
    press(&mut app, "Up Delete");
    assert_eq!(window(&app).0, ["*.c", "*.o"]);
    press(&mut app, "Down Insert Delete");
    assert_eq!(window(&app).0, ["*.c"]);
    press(&mut app, "Delete");
    assert!(app.history_window().is_none(), "nothing left");
}

#[test]
fn a_bookmark_fetches_with_ctrl_and_performs_with_alt() {
    let t = tempfile::tempdir().unwrap();
    let mut app = three_filters(&t);
    // Bookmark *.c with "q".
    press(&mut app, "f Down C-q");
    let (rows, _) = app.history_window().unwrap();
    assert_eq!(rows[0].mark, Some(Some('q')));
    // A letter in use goes to its entry instead.
    press(&mut app, "End C-q");
    assert_eq!(window(&app).1, "*.c");
    press(&mut app, "Esc");

    press(&mut app, "C-q");
    assert_eq!(line(&app), "*.c");
    assert_eq!(files(&app), ["c.o"]);
    press(&mut app, "Esc f A-q");
    assert!(app.input().is_none(), "performed");
    assert_eq!(files(&app), ["a.c"]);
    // In the window the plain letter takes it.
    press(&mut app, "f Up q");
    assert_eq!(line(&app), "*.c");
}

#[test]
fn alt_up_saves_the_line_and_plus_appends() {
    let t = tempfile::tempdir().unwrap();
    let mut app = three_filters(&t);
    press(&mut app, "f");
    set_line(&mut app, "*.x");
    press(&mut app, "A-Up");
    assert_eq!(line(&app), "*.x", "editing goes on");
    press(&mut app, "Up");
    assert_eq!(window(&app).1, "*.x");
    press(&mut app, "Up +");
    assert_eq!(line(&app), "*.x,*.o");
    assert!(app.history_window().is_some());
}

#[test]
fn an_empty_history_has_no_window() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a"]);
    let mut app = app_on(t.path());
    press(&mut app, "f Up");
    assert!(app.history_window().is_none());
}

#[test]
fn leaving_the_line_closes_the_window() {
    let t = tempfile::tempdir().unwrap();
    let mut app = three_filters(&t);
    press(&mut app, "f Up");
    press(&mut app, "Esc Esc");
    assert!(app.input().is_none());
    press(&mut app, "f");
    assert!(app.history_window().is_none());
}

#[test]
fn the_as_prompt_has_its_own_history_window() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter r");
    set_line(&mut app, "ren.txt");
    press(&mut app, "Enter");
    press(&mut app, "c");
    set_line(&mut app, "copy.txt");
    press(&mut app, "Enter Esc");
    press(&mut app, "c Up");
    assert_eq!(window(&app).0, ["copy.txt"]);
}
