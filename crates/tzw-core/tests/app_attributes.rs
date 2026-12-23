// SPDX-License-Identifier: GPL-3.0-or-later

//! Changing attributes (A, Ctrl-A, Alt-A). Symbolic links are never
//! followed. Everything happens in temporary directories.

mod common;

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;

use common::*;
use tzw_core::app::{App, Effect, STALE_MSG};
use tzw_core::keys::Window;

fn set(p: &Path, mode: u32) {
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
}

fn mode(p: &Path) -> u32 {
    fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
}

fn label(app: &App) -> String {
    app.input().expect("a prompt").0
}

fn current_name(app: &App) -> String {
    let r = app.cursor().file.expect("a highlighted file");
    app.tree().files(r.dir)[r.idx]
        .name
        .to_string_lossy()
        .into_owned()
}

/// Highlights `name` in the open file window.
fn on(app: &mut App, name: &str) {
    press(app, "Home");
    for _ in 0..app.visible_files().len() {
        if current_name(app) == name {
            return;
        }
        press(app, "Down");
    }
    panic!("no {name}");
}

fn tree_mode(app: &App, name: &str) -> u32 {
    let r = *app
        .visible_files()
        .iter()
        .find(|r| app.tree().files(r.dir)[r.idx].name == name)
        .unwrap();
    app.tree().files(r.dir)[r.idx].mode & 0o7777
}

fn tagged(app: &App) -> Vec<String> {
    let t = app.tree();
    app.visible_files()
        .iter()
        .filter(|r| t.is_tagged(&t.files(r.dir)[r.idx]))
        .map(|r| t.files(r.dir)[r.idx].name.to_string_lossy().into_owned())
        .collect()
}

/// `a` (640), `b` (600), a link `l` to a file outside the tree (600) and a
/// directory `d` (750).
fn sample() -> (tempfile::TempDir, tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    make(t.path(), &["a", "b", "d/inner"]);
    make(out.path(), &["secret"]);
    set(&out.path().join("secret"), 0o600);
    set(&t.path().join("a"), 0o640);
    set(&t.path().join("b"), 0o600);
    set(&t.path().join("d/inner"), 0o600);
    set(&t.path().join("d"), 0o750);
    symlink(out.path().join("secret"), t.path().join("l")).unwrap();
    let app = app_on(t.path());
    (t, out, app)
}

#[test]
fn a_changes_the_highlighted_file() {
    let (t, _o, mut app) = sample();
    press(&mut app, "Enter");
    on(&mut app, "a");
    press(&mut app, "a");
    assert_eq!(label(&app), "Attributes of a (-rw-r----- 640):");
    assert_eq!(app.input().unwrap().1.text, "");
    set_line(&mut app, "u+x,o+r");
    act(&mut app, "Enter");
    assert_eq!(mode(&t.path().join("a")), 0o744);
    assert_eq!(mode(&t.path().join("b")), 0o600);
    assert_eq!(tree_mode(&app, "a"), 0o744);
    assert_eq!(current_name(&app), "a");
    assert_eq!(app.message(), Some("1 changed"));
}

#[test]
fn invalid_input_changes_nothing() {
    let (t, _o, mut app) = sample();
    press(&mut app, "Enter a");
    set_line(&mut app, "u+q");
    let fx = press(&mut app, "Enter");
    assert_eq!(fx, [Effect::Beep]);
    assert!(label(&app).starts_with("Error"), "{}", label(&app));
    press(&mut app, "Esc");
    assert!(app.input().is_none());
    assert_eq!(mode(&t.path().join("a")), 0o640);
}

#[test]
fn an_empty_line_changes_nothing() {
    let (t, _o, mut app) = sample();
    press(&mut app, "Enter a");
    let fx = press(&mut app, "Enter");
    assert!(!fx.iter().any(|e| matches!(e, Effect::StartOp(_))));
    assert!(app.input().is_none());
    assert_eq!(mode(&t.path().join("a")), 0o640);
}

#[test]
fn a_on_a_link_is_refused_and_its_target_left_alone() {
    let (_t, o, mut app) = sample();
    press(&mut app, "Enter");
    on(&mut app, "l");
    let fx = press(&mut app, "a");
    assert_eq!(fx, [Effect::Beep]);
    assert!(app.input().is_none());
    assert!(app.message().unwrap().contains("ymbolic link"));
    assert_eq!(mode(&o.path().join("secret")), 0o600);
}

#[test]
fn ctrl_a_changes_the_tagged_files_and_skips_links() {
    let (t, o, mut app) = sample();
    press(&mut app, "Enter C-t C-a");
    assert_eq!(label(&app), "Attributes of 3 tagged files:");
    set_line(&mut app, "664");
    act(&mut app, "Enter");
    assert_eq!(mode(&t.path().join("a")), 0o664);
    assert_eq!(mode(&t.path().join("b")), 0o664);
    assert_eq!(mode(&o.path().join("secret")), 0o600);
    assert_eq!(mode(&t.path().join("d/inner")), 0o600, "not recursive");
    assert_eq!(tagged(&app), ["l"]);
    assert_eq!(
        app.message(),
        Some("2 changed, 1 skipped (1 symbolic link not changed)")
    );
}

#[test]
fn ctrl_a_shows_a_mode_all_tagged_files_share() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["x", "y"]);
    set(&t.path().join("x"), 0o600);
    set(&t.path().join("y"), 0o600);
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t C-a");
    assert_eq!(
        label(&app),
        "Attributes of 2 tagged files (-rw------- 600):"
    );
}

#[test]
fn a_and_alt_a_change_the_current_directory_only() {
    let (t, _o, mut app) = sample();
    go(&mut app, "d");
    press(&mut app, "a");
    assert_eq!(label(&app), "Attributes of directory d (drwxr-x--- 750):");
    set_line(&mut app, "g+w");
    act(&mut app, "Enter");
    assert_eq!(mode(&t.path().join("d")), 0o770);
    assert_eq!(mode(&t.path().join("d/inner")), 0o600);
    assert_eq!(app.tree().dir_mode(app.cursor().dir) & 0o7777, 0o770);
    assert_eq!(*app.window(), Window::Dir);
    press(&mut app, "A-a");
    set_line(&mut app, "700");
    act(&mut app, "Enter");
    assert_eq!(mode(&t.path().join("d")), 0o700);
}

#[test]
fn a_file_swapped_for_a_link_after_the_prompt_is_not_followed() {
    let (t, o, mut app) = sample();
    press(&mut app, "Enter");
    on(&mut app, "a");
    press(&mut app, "a");
    set_line(&mut app, "777");
    let fx = press(&mut app, "Enter");
    // Between the request and the change.
    fs::remove_file(t.path().join("a")).unwrap();
    symlink(o.path().join("secret"), t.path().join("a")).unwrap();
    let report = run_effects(&mut app, fx).unwrap();
    assert_eq!(report.done, 0);
    assert_eq!(mode(&o.path().join("secret")), 0o600);
}

#[test]
fn a_directory_on_the_way_swapped_for_a_link_is_not_followed() {
    let (t, o, mut app) = sample();
    make(o.path(), &["inner"]);
    set(&o.path().join("inner"), 0o600);
    go(&mut app, "d");
    press(&mut app, "Enter a");
    set_line(&mut app, "777");
    let fx = press(&mut app, "Enter");
    fs::rename(t.path().join("d"), t.path().join("away")).unwrap();
    symlink(o.path(), t.path().join("d")).unwrap();
    let report = run_effects(&mut app, fx).unwrap();
    assert_eq!(report.done, 0);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(mode(&o.path().join("inner")), 0o600);
    assert_eq!(mode(&t.path().join("away/inner")), 0o600);
}

#[test]
fn another_file_of_the_same_name_is_not_changed() {
    let (t, _o, mut app) = sample();
    press(&mut app, "Enter");
    on(&mut app, "a");
    press(&mut app, "a");
    set_line(&mut app, "777");
    let fx = press(&mut app, "Enter");
    fs::rename(t.path().join("a"), t.path().join("old")).unwrap();
    fs::write(t.path().join("a"), "new").unwrap();
    set(&t.path().join("a"), 0o600);
    let report = run_effects(&mut app, fx).unwrap();
    assert_eq!(report.failed.len(), 1);
    assert_eq!(mode(&t.path().join("a")), 0o600);
    assert_eq!(mode(&t.path().join("old")), 0o640);
}

#[test]
fn failures_are_reported_and_stay_tagged() {
    let (t, _o, mut app) = sample();
    press(&mut app, "Enter C-t C-a");
    set_line(&mut app, "660");
    fs::remove_file(t.path().join("b")).unwrap();
    act(&mut app, "Enter");
    assert_eq!(mode(&t.path().join("a")), 0o660);
    assert!(
        tagged(&app).contains(&"b".to_string()),
        "{:?}",
        tagged(&app)
    );
    let m = app.message().unwrap();
    assert!(m.starts_with("1 changed, 1 skipped"), "{m}");
    assert!(m.contains("1 failed"), "{m}");
}

#[test]
fn a_relog_while_the_prompt_is_open_cancels_it() {
    let (t, _o, mut app) = sample();
    press(&mut app, "Enter a");
    let fresh = logged(t.path(), true);
    let root = app.tree().root();
    app.install_log(root, fresh);
    assert!(app.input().is_none());
    assert_eq!(app.message(), Some(STALE_MSG));
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn names_that_are_not_utf8_can_be_changed() {
    let t = tempfile::tempdir().unwrap();
    let odd = OsStr::from_bytes(b"caf\xe9");
    fs::create_dir(t.path().join(odd)).unwrap();
    fs::write(t.path().join(odd).join(odd), "x").unwrap();
    let mut app = app_on(t.path());
    press(&mut app, "Down Enter a");
    set_line(&mut app, "751");
    act(&mut app, "Enter");
    assert_eq!(mode(&t.path().join(odd).join(odd)), 0o751);
}

#[test]
fn a_file_without_any_permission_can_be_given_some() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["x"]);
    set(&t.path().join("x"), 0o000);
    let mut app = app_on(t.path());
    press(&mut app, "Enter a");
    set_line(&mut app, "u+rw");
    act(&mut app, "Enter");
    assert_eq!(mode(&t.path().join("x")), 0o600);
}

#[test]
fn entries_keep_their_own_history() {
    let (_t, _o, mut app) = sample();
    press(&mut app, "Enter a");
    set_line(&mut app, "640");
    act(&mut app, "Enter");
    press(&mut app, "a Up Enter");
    assert_eq!(app.input().unwrap().1.text, "640");
    assert_eq!(app.histories().attributes.entries(), ["640"]);
    assert!(app.histories().filter.entries().is_empty());
}
