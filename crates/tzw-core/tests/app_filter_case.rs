// SPDX-License-Identifier: GPL-3.0-or-later

//! The case option of the file filter: F2 in the filter line.

mod common;

use common::*;
use tzw_core::app::App;

fn names(app: &App) -> Vec<String> {
    let t = app.tree();
    (app.visible_files().iter())
        .map(|r| t.files(r.dir)[r.idx].name.to_string_lossy().into_owned())
        .collect()
}

fn label(app: &App) -> String {
    app.input().expect("a line").0
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive by default; Abc.txt and abc.txt are the same file
fn f2_makes_the_filter_case_sensitive() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["Abc.txt", "abc.txt", "ABD.TXT"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter");
    press(&mut app, "f");
    assert_eq!(label(&app), "Filter:");
    set_line(&mut app, "ab*.txt");
    press(&mut app, "Enter");
    assert_eq!(names(&app).len(), 3, "not case sensitive by default");
    assert!(!app.pane().filter.case_sensitive());

    press(&mut app, "f F2");
    assert_eq!(label(&app), "Filter (case sensitive):");
    set_line(&mut app, "ab*.txt");
    press(&mut app, "Enter");
    assert_eq!(names(&app), ["abc.txt"]);
    assert!(app.pane().filter.case_sensitive());
    assert!(app.filter_case());

    // Kept for the next filter; F2 again takes it back.
    press(&mut app, "f");
    assert_eq!(label(&app), "Filter (case sensitive):");
    set_line(&mut app, "AB*.[S-U]XT");
    press(&mut app, "Enter");
    assert_eq!(names(&app), ["ABD.TXT"]);
    press(&mut app, "f F2 Esc f");
    assert_eq!(label(&app), "Filter (case sensitive):", "Esc keeps it");
}

#[test]
fn the_previous_filter_comes_back_with_its_case_setting() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["Abc", "abc", "xyz"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter");
    press(&mut app, "f F2");
    set_line(&mut app, "A*");
    press(&mut app, "Enter");
    press(&mut app, "f F2");
    set_line(&mut app, "x*");
    press(&mut app, "Enter");
    assert_eq!(names(&app), ["xyz"]);
    press(&mut app, "C-f");
    assert_eq!(names(&app), ["Abc"]);
    assert!(app.pane().filter.case_sensitive());
}
