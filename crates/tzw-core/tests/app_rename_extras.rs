// SPDX-License-Identifier: GPL-3.0-or-later

//! Rename with sequential numbers (manual 3.3.1).

mod common;

use common::*;
use tzw_core::app::Effect;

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
fn a_reset_leaves_no_case_state_for_a_tagged_rename() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt", "b.txt"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter r");
    app.reset_after_error();
    assert!(app.prompt().is_none());
    press(&mut app, "C-t C-r");
    set_line(&mut app, "x*.txt");
    press(&mut app, "Tab");
    assert_eq!(line(&app), "x*.txt");
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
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
    press(&mut app, "End x");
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

fn label(app: &tzw_core::app::App) -> String {
    app.prompt().expect("prompt open").label()
}

fn has(t: &tempfile::TempDir, n: &str) -> bool {
    t.path().join(n).exists()
}

#[test]
fn f4_previews_each_rename() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt", "b.txt"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t C-r");
    set_line(&mut app, "*.dat");
    press(&mut app, "F4");
    assert!(label(&app).contains("Preview"), "{}", label(&app));
    let fx = press(&mut app, "Enter");
    assert!(fx.iter().all(|e| !matches!(e, Effect::StartOp(_))));
    let q = label(&app);
    assert!(q.contains("a.txt") && q.contains("a.dat"), "{q}");
    press(&mut app, "y");
    let q = label(&app);
    assert!(q.contains("b.txt") && q.contains("b.dat"), "{q}");
    act(&mut app, "n");
    assert!(has(&t, "a.dat") && !has(&t, "a.txt"));
    assert!(has(&t, "b.txt") && !has(&t, "b.dat"));
}

#[test]
fn a_rename_that_changes_nothing_is_not_asked() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt", "b.dat"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t C-r");
    set_line(&mut app, "*.dat");
    press(&mut app, "F4 Enter");
    assert!(label(&app).contains("a.txt"), "{}", label(&app));
    act(&mut app, "y");
    assert!(app.prompt().is_none());
    assert!(has(&t, "a.dat") && has(&t, "b.dat") && !has(&t, "a.txt"));
}

#[test]
fn esc_leaves_every_name() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt", "b.txt"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t C-r");
    set_line(&mut app, "*.dat");
    press(&mut app, "F4 Enter y");
    let fx = press(&mut app, "Esc");
    assert!(fx.iter().all(|e| !matches!(e, Effect::StartOp(_))));
    assert!(app.prompt().is_none());
    assert!(has(&t, "a.txt") && has(&t, "b.txt") && !has(&t, "a.dat"));
}

#[test]
fn preview_works_for_a_template_with_numbers() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.jpg", "b.jpg", "c.jpg"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t C-r");
    set_line(&mut app, "shot:01:.*");
    press(&mut app, "F4 Enter");
    assert!(label(&app).contains("shot01.jpg"), "{}", label(&app));
    press(&mut app, "n");
    assert!(label(&app).contains("shot02.jpg"), "{}", label(&app));
    press(&mut app, "y");
    assert!(label(&app).contains("shot03.jpg"), "{}", label(&app));
    act(&mut app, "y");
    assert!(has(&t, "a.jpg") && !has(&t, "shot01.jpg"));
    assert!(has(&t, "shot02.jpg") && has(&t, "shot03.jpg"));
}

#[test]
fn the_preview_is_off_again_for_the_next_rename() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt", "b.txt"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t C-r");
    press(&mut app, "F4");
    assert!(label(&app).contains("Preview"));
    press(&mut app, "Esc C-r");
    assert!(!label(&app).contains("Preview"), "{}", label(&app));
    set_line(&mut app, "*.dat");
    act(&mut app, "Enter");
    assert!(has(&t, "a.dat") && has(&t, "b.dat"));
}
