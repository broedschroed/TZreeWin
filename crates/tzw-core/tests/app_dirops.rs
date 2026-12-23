// SPDX-License-Identifier: GPL-3.0-or-later

//! Make, rename and delete of directories driven through the keys of the
//! Directory Window.

mod common;

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{symlink, PermissionsExt};

use common::*;
use tzw_core::app::{App, Effect, PromptKind, STALE_MSG};
use tzw_core::tree::Tree;

/// root/{a/{f.txt, sub/{g.txt}}, b/, c/{h.txt}}
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    make(
        t.path(),
        &["a/f.txt", "a/sub/g.txt", "b/", "c/h.txt", "r.txt"],
    );
    let app = app_on(t.path());
    (t, app)
}

fn kind(app: &App) -> Option<PromptKind> {
    app.prompt().map(|p| p.kind)
}

fn label(app: &App) -> String {
    app.prompt().map(|p| p.label()).unwrap_or_default()
}

fn message(app: &App) -> String {
    app.message().unwrap_or_default().to_string()
}

fn tag_all_in(app: &mut App, rel: &str) {
    let d = find(app, rel).unwrap();
    for i in 0..app.tree().files(d).len() {
        app.tree_mut().set_tag(d, i, true);
    }
}

fn tagged(app: &App, rel: &str) -> usize {
    let d = find(app, rel).unwrap();
    app.tree()
        .files(d)
        .iter()
        .filter(|f| app.tree().is_tagged(f))
        .count()
}

// -- make -----------------------------------------------------------------

#[test]
fn make_creates_every_level_with_both_separators() {
    let (t, mut app) = sample();
    let a = go(&mut app, "a");
    press(&mut app, "m");
    assert_eq!(kind(&app), Some(PromptKind::MakeDir));
    set_line(&mut app, "x\\y/z");
    act(&mut app, "Enter");
    assert!(t.path().join("a/x/y/z").is_dir());
    for d in ["a/x", "a/x/y", "a/x/y/z"] {
        let id = find(&app, d).unwrap_or_else(|| panic!("{d}: {:?}", listed(&app)));
        assert!(app.tree().is_logged(id), "{d} logged");
    }
    assert_eq!(app.cursor().dir, a, "the highlight stays");
    assert!(app.message().is_some());
}

#[test]
fn make_refuses_absolute_parent_and_empty_names() {
    let (t, mut app) = sample();
    go(&mut app, "a");
    let before = disk(t.path());
    let abs = t.path().join("zz").display().to_string();
    for text in [
        abs.as_str(),
        "\\zz",
        "..",
        "x/../y",
        "../zz",
        "~/zz",
        "  ",
        ".",
        "/",
    ] {
        press(&mut app, "m");
        set_line(&mut app, text);
        let fx = press(&mut app, "Enter");
        assert!(
            !fx.iter().any(|e| matches!(e, Effect::StartOp(_))),
            "{text:?}"
        );
        assert!(fx.contains(&Effect::Beep), "{text:?}");
        press(&mut app, "Esc");
    }
    assert_eq!(disk(t.path()), before);
}

#[test]
fn make_of_an_existing_name_changes_nothing() {
    let (t, mut app) = sample();
    go(&mut app, "a");
    let before = disk(t.path());
    for text in ["sub", "f.txt"] {
        press(&mut app, "m");
        set_line(&mut app, text);
        let fx = press(&mut app, "Enter");
        assert!(fx.contains(&Effect::Beep), "{text}");
        assert!(message(&app).contains("exists"), "{}", message(&app));
    }
    assert_eq!(disk(t.path()), before);
}

#[test]
fn make_below_an_unlogged_directory_logs_it_completely() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/f.txt", "a/sub/g.txt"]);
    let mut app = App::new(logged(t.path(), false));
    let a = go(&mut app, "a");
    assert!(!app.tree().is_logged(a));
    press(&mut app, "m");
    set_line(&mut app, "n");
    act(&mut app, "Enter");
    assert_eq!(listed(&app), ["a/", "a/f.txt", "a/n/", "a/sub+/"]);
}

#[test]
fn make_does_not_go_through_a_symlink() {
    let (t, mut app) = sample();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), t.path().join("a/link")).unwrap();
    go(&mut app, "a");
    press(&mut app, "m");
    set_line(&mut app, "link/new");
    act(&mut app, "Enter");
    assert!(disk(outside.path()).is_empty());
    assert!(message(&app).contains("1 failed"), "{}", message(&app));
}

#[test]
fn make_keeps_the_tags_of_the_current_directory() {
    let (_t, mut app) = sample();
    go(&mut app, "a");
    tag_all_in(&mut app, "a");
    press(&mut app, "m");
    set_line(&mut app, "sub/deeper");
    act(&mut app, "Enter");
    assert_eq!(tagged(&app, "a"), 1);
    assert!(find(&app, "a/sub/deeper").is_some());
}

// -- rename ---------------------------------------------------------------

#[test]
fn rename_keeps_id_children_and_tags() {
    let (t, mut app) = sample();
    let a = go(&mut app, "a");
    let sub = find(&app, "a/sub").unwrap();
    tag_all_in(&mut app, "a/sub");
    press(&mut app, "r");
    assert_eq!(kind(&app), Some(PromptKind::DirRename));
    assert_eq!(app.input().unwrap().1.text, "a");
    set_line(&mut app, "z");
    act(&mut app, "Enter");
    assert!(t.path().join("z/sub/g.txt").exists());
    assert_eq!(find(&app, "z"), Some(a));
    assert_eq!(find(&app, "z/sub"), Some(sub));
    assert_eq!(tagged(&app, "z/sub"), 1);
    assert_eq!(app.cursor().dir, a);
    // Sorted again: z is after c.
    assert_eq!(app.tree().children(app.tree().root()).last(), Some(&a));
}

#[test]
fn rename_refuses_bad_names_and_never_replaces() {
    let (t, mut app) = sample();
    go(&mut app, "a");
    let before = disk(t.path());
    for text in ["x/y", ".", "..", "", "b", "c", "r.txt"] {
        press(&mut app, "r");
        set_line(&mut app, text);
        let fx = press(&mut app, "Enter");
        assert!(fx.contains(&Effect::Beep), "{text:?}");
        press(&mut app, "Esc");
    }
    assert_eq!(disk(t.path()), before);
}

#[test]
fn rename_does_not_replace_a_directory_that_appeared_after_the_prompt() {
    let (t, mut app) = sample();
    go(&mut app, "a");
    press(&mut app, "r");
    set_line(&mut app, "new");
    let fx = press(&mut app, "Enter");
    fs::create_dir(t.path().join("new")).unwrap();
    run_effects(&mut app, fx);
    assert!(t.path().join("a/f.txt").exists());
    assert!(t.path().join("new").is_dir());
    assert!(message(&app).contains("1 failed"), "{}", message(&app));
    assert!(find(&app, "a").is_some());
}

#[test]
fn rename_of_the_tree_root_is_refused() {
    let (_t, mut app) = sample();
    let fx = press(&mut app, "r");
    assert!(fx.contains(&Effect::Beep));
    assert_eq!(kind(&app), None);
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn rename_with_a_non_utf8_name() {
    let t = tempfile::tempdir().unwrap();
    let raw = OsString::from_vec(b"n\xff".to_vec());
    fs::create_dir(t.path().join(&raw)).unwrap();
    let mut app = app_on(t.path());
    press(&mut app, "Down r");
    // Confirming the shown name means "unchanged".
    let fx = press(&mut app, "Enter");
    assert!(!fx.iter().any(|e| matches!(e, Effect::StartOp(_))));
    assert!(t.path().join(&raw).is_dir());
    press(&mut app, "r");
    set_line(&mut app, "ok");
    act(&mut app, "Enter");
    assert!(t.path().join("ok").is_dir());
    assert!(!t.path().join(&raw).exists());
}

// -- delete ---------------------------------------------------------------

#[test]
fn delete_of_a_non_empty_directory_beeps_and_names_prune() {
    let (t, mut app) = sample();
    go(&mut app, "a");
    for k in ["d", "Delete"] {
        let fx = press(&mut app, k);
        assert!(fx.contains(&Effect::Beep));
        assert_eq!(kind(&app), None);
        assert!(message(&app).contains("Alt-P"), "{}", message(&app));
    }
    assert!(t.path().join("a/f.txt").exists());
}

#[test]
fn delete_judges_emptiness_by_the_disk_not_the_tree() {
    let (t, mut app) = sample();
    go(&mut app, "b");
    fs::write(t.path().join("b/unseen"), "x").unwrap();
    let fx = press(&mut app, "d");
    assert!(fx.contains(&Effect::Beep));
    fs::remove_file(t.path().join("b/unseen")).unwrap();
    // Filled after the question was asked.
    press(&mut app, "d");
    assert_eq!(kind(&app), Some(PromptKind::DirDelete));
    assert!(
        label(&app).contains("Delete directory b?"),
        "{}",
        label(&app)
    );
    fs::write(t.path().join("b/unseen"), "x").unwrap();
    act(&mut app, "y");
    assert!(t.path().join("b/unseen").exists());
    assert!(find(&app, "b").is_some());
}

#[test]
fn delete_highlights_next_then_previous_then_parent() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["p/x/", "p/y/", "p/z/"]);
    let mut app = app_on(t.path());
    go(&mut app, "p/y");
    act(&mut app, "d y");
    assert_eq!(Some(app.cursor().dir), find(&app, "p/z"), "next");
    act(&mut app, "d y");
    assert_eq!(Some(app.cursor().dir), find(&app, "p/x"), "previous");
    act(&mut app, "d y");
    assert_eq!(Some(app.cursor().dir), find(&app, "p"), "parent");
    assert_eq!(disk(t.path()), ["p/"]);
    assert_eq!(listed(&app), ["p/"]);
}

#[test]
fn delete_is_cancelled_by_n_and_esc_and_refused_for_the_root() {
    let (t, mut app) = sample();
    go(&mut app, "b");
    for k in ["n", "Esc"] {
        press(&mut app, "d");
        let fx = press(&mut app, k);
        assert!(!fx.iter().any(|e| matches!(e, Effect::StartOp(_))));
        assert_eq!(kind(&app), None);
    }
    assert!(t.path().join("b").is_dir());
    let empty = tempfile::tempdir().unwrap();
    let mut app = app_on(empty.path());
    let fx = press(&mut app, "d");
    assert!(fx.contains(&Effect::Beep));
    assert_eq!(kind(&app), None);
}

#[test]
fn delete_of_a_directory_replaced_by_a_symlink_is_refused() {
    let (t, mut app) = sample();
    let outside = tempfile::tempdir().unwrap();
    go(&mut app, "b");
    press(&mut app, "d");
    fs::remove_dir(t.path().join("b")).unwrap();
    symlink(outside.path(), t.path().join("b")).unwrap();
    let fx = press(&mut app, "y");
    run_effects(&mut app, fx);
    assert!(outside.path().is_dir());
    assert!(fs::symlink_metadata(t.path().join("b")).is_ok());
}

// -- stale prompts --------------------------------------------------------

#[test]
fn a_relog_while_a_prompt_is_open_cancels_it() {
    let (t, mut app) = sample();
    go(&mut app, "b");
    for k in ["m", "r", "d"] {
        press(&mut app, k);
        assert!(app.prompt().is_some(), "{k}");
        let at = find(&app, "a").unwrap();
        let sub: Tree = logged(&t.path().join("a"), true);
        app.install_log(at, sub);
        assert_eq!(kind(&app), None, "{k}");
        assert_eq!(message(&app), STALE_MSG);
    }
}

#[test]
fn a_tree_change_behind_an_open_prompt_is_refused() {
    let (t, mut app) = sample();
    go(&mut app, "b");
    press(&mut app, "d");
    let c = find(&app, "c").unwrap();
    app.tree_mut().rename_dir(c, "cc".into());
    let fx = press(&mut app, "y");
    assert!(!fx.iter().any(|e| matches!(e, Effect::StartOp(_))));
    assert_eq!(message(&app), STALE_MSG);
    assert!(t.path().join("b").is_dir());
}

#[test]
fn another_directory_of_the_same_name_on_disk_is_refused() {
    let (t, mut app) = sample();
    go(&mut app, "b");
    press(&mut app, "r");
    set_line(&mut app, "new");
    // Swapped on disk, the tree does not know.
    fs::rename(t.path().join("b"), t.path().join("old-b")).unwrap();
    fs::create_dir(t.path().join("b")).unwrap();
    let fx = press(&mut app, "Enter");
    run_effects(&mut app, fx);
    assert!(!t.path().join("new").exists());
    assert!(t.path().join("b").is_dir());
}

// -- split screen ---------------------------------------------------------

#[test]
fn the_other_side_leaves_a_deleted_directory() {
    let (_t, mut app) = sample();
    go(&mut app, "b");
    press(&mut app, "F8");
    act(&mut app, "d y");
    let other = app.inactive_pane().unwrap().dir;
    assert!(app.tree().is_attached(other));
    press(&mut app, "Tab");
    assert!(app.tree().is_attached(app.cursor().dir));
}

#[test]
fn rename_and_make_over_what_is_gone_from_the_disk() {
    let (t, mut app) = sample();
    fs::remove_dir(t.path().join("b")).unwrap();
    go(&mut app, "a");
    press(&mut app, "r");
    set_line(&mut app, "b");
    act(&mut app, "Enter");
    assert_eq!(listed(&app), disk(t.path()));

    fs::remove_dir_all(t.path().join("c")).unwrap();
    go(&mut app, "b");
    press(&mut app, "m");
    set_line(&mut app, "sub");
    act(&mut app, "Enter");
    // "c" again, while the tree still shows the old one with its file.
    go(&mut app, "");
    press(&mut app, "m");
    set_line(&mut app, "c");
    act(&mut app, "Enter");
    let c = find(&app, "c").unwrap();
    assert!(app.tree().is_logged(c));
    assert!(app.tree().files(c).is_empty());
}

#[test]
#[cfg(target_os = "linux")] // macOS requires read+execute to resolve ".." through a parent directory
fn an_execute_only_directory_above_the_tree_is_no_obstacle() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["locked/root/a/", "locked/root/dst/"]);
    let locked = t.path().join("locked");
    let mut app = app_on(&locked.join("root"));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o100)).unwrap();
    go(&mut app, "a");
    press(&mut app, "A-g");
    set_line(&mut app, "../dst");
    act(&mut app, "Enter");
    let moved = locked.join("root/dst/a").is_dir();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(moved, "{}", message(&app));
}
