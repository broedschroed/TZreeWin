// SPDX-License-Identifier: GPL-3.0-or-later

//! F3 / Shift-F3: reading directories again while keeping the tags.
//! Everything happens in temporary directories.

mod common;

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, PermissionsExt};

use common::*;
use tzw_core::app::{App, Effect};

fn tagged(app: &App) -> Vec<String> {
    let t = app.tree();
    let base = root_of(app);
    let mut out = Vec::new();
    for d in t.attached_dirs() {
        for f in t.files(d) {
            if t.is_tagged(f) {
                let p = t.path(d).join(&f.name);
                out.push(p.strip_prefix(&base).unwrap().display().to_string());
            }
        }
    }
    out.sort();
    out
}

fn current_name(app: &App) -> String {
    let r = app.cursor().file.expect("a highlighted file");
    app.tree().files(r.dir)[r.idx]
        .name
        .to_string_lossy()
        .into_owned()
}

fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    make(
        t.path(),
        &[
            "d/keep",
            "d/gone",
            "d/sub/s1",
            "d/sub/deep/dd1",
            "d/old/o1",
            "other/x",
        ],
    );
    let app = app_on(t.path());
    (t, app)
}

#[test]
fn f3_rereads_the_logged_branch_and_keeps_tags() {
    let (t, mut app) = sample();
    go(&mut app, "d");
    press(&mut app, "C-t");
    let r = t.path();
    fs::remove_file(r.join("d/gone")).unwrap();
    fs::remove_dir_all(r.join("d/old")).unwrap();
    make(r, &["d/new", "d/sub/deep/dd2", "d/added/inner"]);

    act(&mut app, "F3");

    assert_eq!(
        listed(&app),
        [
            "d/",
            "d/added+/",
            "d/keep",
            "d/new",
            "d/sub/",
            "d/sub/deep/",
            "d/sub/deep/dd1",
            "d/sub/deep/dd2",
            "d/sub/s1",
            "other/",
            "other/x",
        ]
    );
    assert_eq!(
        tagged(&app),
        ["d/keep", "d/sub/deep/dd1", "d/sub/s1", "other/x"]
    );
    assert_eq!(app.cursor().dir, find(&app, "d").unwrap());
    assert_eq!(app.message(), Some("Refreshed"));
}

#[test]
fn shift_f3_reads_only_the_directory_and_the_next_level() {
    let (t, mut app) = sample();
    go(&mut app, "d");
    make(t.path(), &["d/n0", "d/sub/n1", "d/sub/deep/n2"]);
    act(&mut app, "S-F3");
    let l = listed(&app);
    assert!(l.contains(&"d/n0".into()), "{l:?}");
    assert!(l.contains(&"d/sub/n1".into()), "{l:?}");
    assert!(!l.contains(&"d/sub/deep/n2".into()), "{l:?}");
    assert!(l.contains(&"d/sub/deep/dd1".into()), "{l:?}");
}

#[test]
fn f3_in_a_file_window_keeps_the_highlighted_file_and_the_subdirectories() {
    let (t, mut app) = sample();
    go(&mut app, "d");
    press(&mut app, "Enter Down t");
    assert_eq!(current_name(&app), "keep");
    make(t.path(), &["d/aaa", "d/bbb", "d/added/inner"]);
    fs::remove_dir_all(t.path().join("d/old")).unwrap();

    act(&mut app, "F3");

    assert_eq!(current_name(&app), "keep");
    assert_eq!(tagged(&app), ["d/keep"]);
    assert!(find(&app, "d/added").is_none(), "no subdirectory is added");
    assert!(find(&app, "d/old").is_some(), "no subdirectory is removed");
    let l = listed(&app);
    assert!(l.contains(&"d/aaa".into()), "{l:?}");
    // Only the listed directory is read.
    make(t.path(), &["d/sub/later"]);
    act(&mut app, "F3");
    assert!(!listed(&app).contains(&"d/sub/later".into()));
}

#[test]
fn f3_in_a_branch_window_rereads_every_listed_directory() {
    let (t, mut app) = sample();
    go(&mut app, "d");
    press(&mut app, "b");
    make(t.path(), &["d/sub/deep/zz", "other/new"]);
    act(&mut app, "F3");
    let l = listed(&app);
    assert!(l.contains(&"d/sub/deep/zz".into()), "{l:?}");
    assert!(!l.contains(&"other/new".into()), "{l:?}");
}

#[test]
fn f3_on_a_vanished_directory_goes_to_the_parent() {
    let (t, mut app) = sample();
    go(&mut app, "d/sub");
    fs::remove_dir_all(t.path().join("d/sub")).unwrap();
    make(t.path(), &["d/new"]);
    act(&mut app, "F3");
    assert_eq!(app.cursor().dir, find(&app, "d").unwrap());
    assert!(find(&app, "d/sub").is_none());
    assert!(listed(&app).contains(&"d/new".into()));
}

#[test]
fn f3_never_reads_through_a_directory_that_became_a_link() {
    let (t, mut app) = sample();
    go(&mut app, "d/sub");
    fs::remove_dir_all(t.path().join("d/sub")).unwrap();
    symlink(t.path().join("other"), t.path().join("d/sub")).unwrap();
    act(&mut app, "F3");
    assert!(find(&app, "d/sub").is_none());
    assert!(listed(&app).contains(&"d/sub@".into()));
}

#[test]
fn f3_in_a_split_screen_brings_both_sides_up_to_date() {
    let (t, mut app) = sample();
    go(&mut app, "d");
    press(&mut app, "F8 Tab");
    go(&mut app, "other");
    press(&mut app, "Enter t Tab");
    press(&mut app, "Enter Down");
    assert_eq!(current_name(&app), "keep");
    make(t.path(), &["d/aaa", "other/a"]);
    act(&mut app, "F3");
    assert_eq!(current_name(&app), "keep");
    press(&mut app, "Tab");
    // The tag stayed, the new file is listed, the highlight kept its row
    // or file.
    assert_eq!(app.visible_files().len(), 2);
    assert_eq!(current_name(&app), "x");
    assert_eq!(tagged(&app), ["other/x"]);
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn f3_keeps_names_that_are_not_utf8() {
    let t = tempfile::tempdir().unwrap();
    let odd = OsStr::from_bytes(b"caf\xe9");
    fs::create_dir(t.path().join(odd)).unwrap();
    fs::write(t.path().join(odd).join(odd), "x").unwrap();
    let mut app = app_on(t.path());
    press(&mut app, "Down C-t");
    fs::write(t.path().join(odd).join("new"), "n").unwrap();
    act(&mut app, "F3");
    let d = app.cursor().dir;
    assert_eq!(app.tree().dir_name(d), odd);
    let e = app.tree().files(d).iter().find(|f| f.name == odd).unwrap();
    assert!(app.tree().is_tagged(e));
    assert_eq!(app.tree().files(d).len(), 2);
}

#[test]
fn f3_on_an_unlogged_directory_does_not_log_it() {
    let (_t, mut app) = sample();
    go(&mut app, "d");
    press(&mut app, "-");
    let fx = press(&mut app, "F3");
    assert_eq!(fx, [Effect::Beep]);
    assert!(!app.tree().is_logged(app.cursor().dir));
}

#[test]
fn f3_in_an_input_line_stays_the_history() {
    let (_t, mut app) = sample();
    press(&mut app, "f a Enter f");
    let fx = press(&mut app, "F3");
    assert!(!fx.iter().any(|e| matches!(e, Effect::StartOp(_))));
    assert_eq!(app.input().unwrap().1.text, "a");
}

fn chmod(p: &std::path::Path, mode: u32) {
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
}

/// `d` cannot be listed with `mode` while F3 runs; nothing of it is lost.
#[track_caller]
fn unlistable_keeps_everything(mode: u32, keys: &str) {
    let (t, mut app) = sample();
    go(&mut app, "d");
    press(&mut app, "C-t");
    let tags = tagged(&app);
    let before = listed(&app);
    press(&mut app, keys);
    chmod(&t.path().join("d"), mode);
    act(&mut app, "F3");
    chmod(&t.path().join("d"), 0o755);
    assert_eq!(listed(&app), before, "mode {mode:o} {keys}");
    assert_eq!(tagged(&app), tags, "mode {mode:o} {keys}");
    assert!(app.tree().is_logged(find(&app, "d").unwrap()));
    let m = app.message().unwrap();
    assert!(m.contains("could not be read"), "{m}");
}

#[test]
fn f3_keeps_what_it_knows_of_a_directory_that_cannot_be_listed() {
    // Written to but not read, not even searched, listed but not examined.
    for mode in [0o311, 0o000, 0o600] {
        unlistable_keeps_everything(mode, "");
        unlistable_keeps_everything(mode, "Enter");
    }
}

#[test]
fn f3_goes_on_below_a_directory_that_cannot_be_listed() {
    let (t, mut app) = sample();
    go(&mut app, "d");
    press(&mut app, "C-t");
    make(t.path(), &["d/sub/s2"]);
    fs::remove_dir_all(t.path().join("d/old")).unwrap();
    chmod(&t.path().join("d"), 0o311);
    act(&mut app, "F3");
    chmod(&t.path().join("d"), 0o755);
    let now = listed(&app);
    assert!(now.contains(&"d/sub/s2".into()), "{now:?}");
    assert!(now.contains(&"d/keep".into()), "{now:?}");
    // What really vanished still goes.
    assert!(find(&app, "d/old").is_none(), "{now:?}");
    assert!(tagged(&app).contains(&"d/sub/s1".into()));
}

#[test]
fn logging_an_unlistable_parent_above_a_raised_root_keeps_the_tree() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["locked/start/sub/f"]);
    let base = fs::canonicalize(t.path()).unwrap().join("locked");
    let mut app = app_on(&base.join("start"));
    press(&mut app, "C-t");
    chmod(&base, 0o100);
    // Treespec: delete the last name, the root is raised to the parent.
    press(
        &mut app,
        "\\ Backspace Backspace Backspace Backspace Backspace Backspace",
    );
    let parent = app.tree().root();
    assert_eq!(app.tree().path(parent), base);
    // Enter logs it.
    press(&mut app, "Enter");
    chmod(&base, 0o700);
    assert!(find(&app, "start/sub").is_some());
    assert_eq!(tagged(&app), ["start/sub/f"]);
    assert_eq!(app.message(), Some("Cannot read this directory"));
}

#[test]
fn a_log_result_does_not_empty_a_directory_that_cannot_be_listed() {
    let (t, mut app) = sample();
    go(&mut app, "d");
    press(&mut app, "C-t");
    let tags = tagged(&app);
    let before = listed(&app);
    let d = app.cursor().dir;
    chmod(&t.path().join("d"), 0o000);
    let fresh = logged(&t.path().join("d"), true);
    app.install_log(d, fresh);
    chmod(&t.path().join("d"), 0o755);
    assert_eq!(listed(&app), before);
    assert_eq!(tagged(&app), tags);
}

#[test]
fn file_window_f3_drops_a_subdirectory_replaced_by_a_file() {
    let (t, mut app) = sample();
    go(&mut app, "d");
    press(&mut app, "Enter");
    fs::remove_dir_all(t.path().join("d/sub")).unwrap();
    make(t.path(), &["d/sub"]);
    act(&mut app, "F3");
    assert!(find(&app, "d/sub").is_none());
    assert!(listed(&app).contains(&"d/sub".into()));
    assert!(find(&app, "d/old").is_some());
}

#[test]
fn f3_brings_an_inactive_directory_window_up_to_date() {
    let (t, mut app) = sample();
    // The other side stays a Directory Window on the root.
    press(&mut app, "F8 Tab");
    let there = app.cursor().dir;
    assert_eq!(there, app.tree().root());
    press(&mut app, "Tab");
    go(&mut app, "d");
    press(&mut app, "Enter");
    make(t.path(), &["d/new_dir/", "beside/"]);
    fs::remove_dir_all(t.path().join("d/old")).unwrap();
    act(&mut app, "F3");
    assert!(find(&app, "d/new_dir").is_some());
    assert!(find(&app, "beside").is_some());
    assert!(find(&app, "d/old").is_none());
}
