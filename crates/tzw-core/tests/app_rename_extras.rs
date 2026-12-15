// SPDX-License-Identifier: GPL-3.0-or-later

//! Rename with sequential numbers (manual 3.3.1).

mod common;

use common::*;

#[test]
fn tagged_files_are_numbered_in_list_order() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["b.jpg", "a.jpg", "c.jpg"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t C-r");
    set_line(&mut app, "shot:01:.*");
    act(&mut app, "Enter");
    for name in ["shot01.jpg", "shot02.jpg", "shot03.jpg"] {
        assert!(t.path().join(name).exists(), "{name}");
    }
    // `make` puts the name into the file: the first of the list was a.jpg.
    assert_eq!(
        std::fs::read(t.path().join("shot01.jpg")).unwrap(),
        b"a.jpg"
    );
}

#[test]
fn a_name_that_has_colons_is_edited_as_it_is() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["at 10:30:00.log"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter r");
    set_line(&mut app, "was 10:30:00.log");
    act(&mut app, "Enter");
    assert!(t.path().join("was 10:30:00.log").exists());
}

fn line(app: &tzw_core::app::App) -> String {
    app.prompt().unwrap().line.text.clone()
}

#[test]
fn tab_cycles_the_case_of_the_name() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["Foo bar.TXT"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter r");
    press(&mut app, "Tab");
    assert_eq!(line(&app), "FOO BAR.TXT");
    press(&mut app, "Tab");
    assert_eq!(line(&app), "foo bar.txt");
    press(&mut app, "Tab");
    assert_eq!(line(&app), "Foo Bar.Txt");
    press(&mut app, "Tab");
    assert_eq!(line(&app), "Foo bar.TXT");
}

#[test]
fn ctrl_tab_changes_the_extension_only() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["Foo bar.TXT"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter r");
    press(&mut app, "C-Tab");
    assert_eq!(line(&app), "Foo bar.TXT");
    press(&mut app, "C-Tab");
    assert_eq!(line(&app), "Foo bar.txt");
    press(&mut app, "C-Tab");
    assert_eq!(line(&app), "Foo bar.Txt");
    press(&mut app, "C-Tab");
    assert_eq!(line(&app), "Foo bar.TXT");
}

#[test]
fn tab_does_nothing_for_tagged_files() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt", "b.txt"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t C-r");
    set_line(&mut app, "x:01:.*");
    press(&mut app, "Tab");
    assert_eq!(line(&app), "x:01:.*");
}

#[test]
fn tab_beeps_on_a_non_utf8_name() {
    use std::os::unix::ffi::OsStrExt;
    let t = tempfile::tempdir().unwrap();
    let odd = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
    std::fs::write(t.path().join(odd), b"x").unwrap();
    let mut app = app_on(t.path());
    press(&mut app, "Enter r");
    let before = line(&app);
    let fx = press(&mut app, "Tab");
    assert_eq!(fx, [tzw_core::app::Effect::Beep]);
    assert_eq!(line(&app), before);
}

#[test]
fn typing_after_tab_starts_from_the_typed_text() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["Foo.TXT"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter r");
    press(&mut app, "Tab");
    assert_eq!(line(&app), "FOO.TXT");
    press(&mut app, "x");
    assert_eq!(line(&app), "FOO.TXTx");
    press(&mut app, "Tab");
    assert_eq!(line(&app), "FOO.TXTX");
    press(&mut app, "Tab");
    assert_eq!(line(&app), "foo.txtx");
    press(&mut app, "Tab Tab");
    assert_eq!(line(&app), "FOO.TXTx");
}

#[test]
fn tab_in_the_directory_rename_prompt() {
    let t = tempfile::tempdir().unwrap();
    std::fs::create_dir(t.path().join("My dir")).unwrap();
    let mut app = app_on(t.path());
    go(&mut app, "My dir");
    press(&mut app, "r");
    press(&mut app, "Tab");
    assert_eq!(line(&app), "MY DIR");
    press(&mut app, "Tab Tab");
    assert_eq!(line(&app), "My Dir");
    press(&mut app, "Tab");
    assert_eq!(line(&app), "My dir");
}
