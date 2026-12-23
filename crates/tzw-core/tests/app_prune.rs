// SPDX-License-Identifier: GPL-3.0-or-later

//! Prune (Alt-P in the Directory Window): the prompt and the recursive
//! delete.

mod common;

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;

use common::*;
use tzw_core::app::{App, Effect};
use tzw_core::dirops::{self, DirAction, DirEnv, DirOp};
use tzw_core::tree::{CancelToken, Tree};

/// root/{keep/{k.txt}, p/{f.txt, q/{g.txt, r/}}, z.txt}
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    make(
        t.path(),
        &["keep/k.txt", "p/f.txt", "p/q/g.txt", "p/q/r/", "z.txt"],
    );
    let app = app_on(t.path());
    (t, app)
}

fn prune(app: &mut App, word: &str) -> Vec<Effect> {
    press(app, "A-p");
    set_line(app, word);
    press(app, "Enter")
}

fn message(app: &App) -> String {
    app.message().unwrap_or_default().to_string()
}

fn label(app: &App) -> String {
    app.prompt().map(|p| p.label()).unwrap_or_default()
}

#[test]
fn prune_deletes_the_branch_after_the_word() {
    for word in ["prune", "PRUNE", "Prune"] {
        let (t, mut app) = sample();
        go(&mut app, "p");
        let fx = prune(&mut app, word);
        run_effects(&mut app, fx);
        assert_eq!(disk(t.path()), ["keep/", "keep/k.txt", "z.txt"], "{word}");
        assert_eq!(listed(&app), ["keep/", "keep/k.txt", "z.txt"]);
        assert_eq!(app.cursor().dir, find(&app, "keep").unwrap());
        assert!(message(&app).contains("deleted"), "{}", message(&app));
    }
}

#[test]
fn prune_is_cancelled_by_anything_else() {
    let (t, mut app) = sample();
    go(&mut app, "p");
    let before = disk(t.path());
    for word in ["", "y", "p", "prun", "prune ", "yes", "prunee"] {
        let fx = prune(&mut app, word);
        assert!(
            !fx.iter().any(|e| matches!(e, Effect::StartOp(_))),
            "{word:?}"
        );
        assert!(app.prompt().is_none(), "{word:?}");
    }
    press(&mut app, "A-p");
    set_line(&mut app, "prune");
    let fx = press(&mut app, "Esc");
    assert!(!fx.iter().any(|e| matches!(e, Effect::StartOp(_))));
    assert_eq!(disk(t.path()), before);
}

#[test]
fn prune_prompt_names_the_path_and_warns_about_unlogged_parts() {
    let (t, mut app) = sample();
    go(&mut app, "p");
    press(&mut app, "A-p");
    let path = t.path().join("p").display().to_string();
    assert!(label(&app).contains(&path), "{}", label(&app));
    assert!(!label(&app).contains("not fully logged"), "{}", label(&app));
    press(&mut app, "Esc");

    let mut app = App::new(logged(t.path(), false));
    go(&mut app, "p");
    press(&mut app, "A-p");
    assert!(
        label(&app).contains("not fully logged: unseen files are deleted too"),
        "{}",
        label(&app)
    );
}

#[test]
fn prune_of_an_unlogged_branch_deletes_everything() {
    let (t, _) = sample();
    let mut app = App::new(logged(t.path(), false));
    go(&mut app, "p");
    let fx = prune(&mut app, "prune");
    run_effects(&mut app, fx);
    assert!(!t.path().join("p").exists());
    assert!(find(&app, "p").is_none());
}

#[test]
fn prune_refuses_the_root_the_home_directory_and_its_ancestors() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["users/me/docs/a.txt", "users/other/"]);
    symlink(t.path().join("users/me"), t.path().join("homelink")).unwrap();
    let before = disk(t.path());
    for home in ["users/me", "homelink"] {
        let mut app = app_on(t.path());
        app.set_home_dir(Some(t.path().join(home)));
        for dir in ["", "users", "users/me"] {
            go(&mut app, dir);
            let fx = press(&mut app, "A-p");
            assert!(fx.contains(&Effect::Beep), "{home} {dir:?}");
            assert!(app.prompt().is_none(), "{home} {dir:?}");
            assert!(app.message().is_some());
        }
        // Below the home directory and beside it pruning is allowed.
        for dir in ["users/me/docs", "users/other"] {
            go(&mut app, dir);
            press(&mut app, "A-p");
            assert!(app.prompt().is_some(), "{dir}");
            press(&mut app, "Esc");
        }
    }
    assert_eq!(disk(t.path()), before);
}

#[test]
fn the_operation_itself_refuses_the_home_directory_too() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["users/me/a.txt"]);
    let mut tree = logged(t.path(), true);
    let users = tree.children(tree.root())[0];
    let op = DirOp {
        dir: users,
        name: "users".into(),
        ident: dirops::ident_at(&t.path().join("users")).unwrap(),
        action: DirAction::Prune {
            home: Some(t.path().join("users/me")),
        },
    };
    let report = dirops::run(&mut tree, &op, &CancelToken::default(), &mut |_| {});
    assert_eq!(report.failed.len(), 1);
    assert!(t.path().join("users/me/a.txt").exists());
}

#[test]
fn prune_removes_links_and_never_what_they_point_to() {
    let (t, _) = sample();
    let outside = tempfile::tempdir().unwrap();
    make(outside.path(), &["precious.txt", "d/more.txt"]);
    symlink(outside.path(), t.path().join("p/dirlink")).unwrap();
    symlink(
        outside.path().join("precious.txt"),
        t.path().join("p/q/filelink"),
    )
    .unwrap();
    symlink("..", t.path().join("p/q/up")).unwrap();
    symlink("/nowhere", t.path().join("p/dangling")).unwrap();
    let before = disk(outside.path());
    let mut app = app_on(t.path());
    go(&mut app, "p");
    let fx = prune(&mut app, "prune");
    run_effects(&mut app, fx);
    assert!(!t.path().join("p").exists(), "{}", message(&app));
    assert_eq!(disk(outside.path()), before);
    assert!(t.path().join("z.txt").exists());
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn prune_handles_non_utf8_names() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join(OsString::from_vec(b"d\xfe".to_vec()));
    let sub = d.join(OsString::from_vec(b"s\xff".to_vec()));
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join(OsString::from_vec(b"f\x80".to_vec())), "x").unwrap();
    let mut app = app_on(t.path());
    press(&mut app, "Down");
    let fx = prune(&mut app, "prune");
    run_effects(&mut app, fx);
    assert!(!d.exists(), "{}", message(&app));
    assert!(app.tree().children(app.tree().root()).is_empty());
}

#[test]
fn a_partial_prune_leaves_a_true_tree_and_the_other_tags() {
    let (t, mut app) = sample();
    let locked = t.path().join("p/q");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    let keep = find(&app, "keep").unwrap();
    app.tree_mut().set_tag(keep, 0, true);
    let root = app.tree().root();
    app.tree_mut().set_tag(root, 0, true);
    go(&mut app, "p");
    let fx = prune(&mut app, "prune");
    let report = run_effects(&mut app, fx).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

    assert!(!report.failed.is_empty());
    assert!(t.path().join("p/q/g.txt").exists());
    assert!(!t.path().join("p/f.txt").exists());
    assert_eq!(listed(&app), disk(t.path()));
    assert!(app.tree().is_tagged(&app.tree().files(keep)[0]));
    assert!(app.tree().is_tagged(&app.tree().files(root)[0]));
    assert_eq!(app.cursor().dir, find(&app, "p").unwrap());
}

#[test]
fn a_partial_prune_of_an_unlogged_branch_keeps_it_unlogged() {
    let (t, _) = sample();
    let locked = t.path().join("p/q");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    let mut app = App::new(logged(t.path(), false));
    go(&mut app, "p");
    let fx = prune(&mut app, "prune");
    run_effects(&mut app, fx);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    let p = find(&app, "p").unwrap();
    assert!(!app.tree().is_logged(p));
    assert!(app.tree().files(p).is_empty());
}

#[test]
fn both_sides_of_a_split_screen_leave_the_pruned_branch() {
    let (_t, mut app) = sample();
    go(&mut app, "p/q");
    press(&mut app, "F8 Enter Tab");
    go(&mut app, "p");
    let fx = prune(&mut app, "prune");
    run_effects(&mut app, fx);
    let other = app.inactive_pane().unwrap().dir;
    assert!(app.tree().is_attached(other));
    press(&mut app, "Tab");
    assert!(app.tree().is_attached(app.cursor().dir));
}

// -- the walk itself ------------------------------------------------------

fn prune_op(tree: &Tree, name: &str) -> DirOp {
    let dir = *tree
        .children(tree.root())
        .iter()
        .find(|c| tree.dir_name(**c) == name)
        .unwrap();
    DirOp {
        dir,
        name: name.into(),
        ident: dirops::ident_at(&tree.path(dir)).unwrap(),
        action: DirAction::Prune { home: None },
    }
}

/// Runs a prune of `p`, calling `hook` before a subdirectory is entered.
fn prune_with_hook(root: &Path, hook: &mut dyn FnMut(&Path)) -> tzw_core::ops::OpReport {
    let mut tree = logged(root, true);
    let op = prune_op(&tree, "p");
    let mut env = DirEnv {
        before_enter: Some(hook),
        ..DirEnv::default()
    };
    dirops::run_with(
        &mut tree,
        &op,
        &CancelToken::default(),
        &mut |_| {},
        &mut env,
    )
}

#[test]
fn a_directory_swapped_for_a_symlink_during_the_walk_is_not_entered() {
    let (t, _) = sample();
    let outside = tempfile::tempdir().unwrap();
    make(outside.path(), &["g.txt", "r/"]);
    let q = t.path().join("p/q");
    let report = prune_with_hook(t.path(), &mut |p| {
        if p == q {
            fs::rename(&q, t.path().join("moved-q")).unwrap();
            symlink(outside.path(), &q).unwrap();
        }
    });
    assert_eq!(disk(outside.path()), ["g.txt", "r/"]);
    assert!(t.path().join("moved-q/g.txt").exists());
    assert!(!report.failed.is_empty());
}

#[test]
fn a_directory_swapped_for_another_one_during_the_walk_is_left() {
    let (t, _) = sample();
    make(t.path(), &["precious/data.txt"]);
    let q = t.path().join("p/q");
    let report = prune_with_hook(t.path(), &mut |p| {
        if p == q {
            fs::rename(&q, t.path().join("moved-q")).unwrap();
            fs::rename(t.path().join("precious"), &q).unwrap();
        }
    });
    assert!(q.join("data.txt").exists());
    assert!(!report.failed.is_empty());
}

#[test]
fn prune_stops_between_files_when_cancelled() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["p/a", "p/b", "p/c", "p/d"]);
    let mut tree = logged(t.path(), true);
    let op = prune_op(&tree, "p");
    let cancel = CancelToken::default();
    let report = dirops::run(&mut tree, &op, &cancel, &mut |_| cancel.cancel());
    assert_eq!(report.done, 1);
    assert!(report.failed.is_empty());
    let p = tree.children(tree.root())[0];
    assert_eq!(tree.files(p).len(), 3);
    assert_eq!(disk(t.path()).len(), 4);
}

#[test]
fn a_very_deep_branch_is_reported_not_crashed_on() {
    let t = tempfile::tempdir().unwrap();
    let deep = "p/".to_string() + &"d/".repeat(300);
    let deep = deep.as_str();
    make(t.path(), &[deep]);
    fs::write(t.path().join("p/d/f"), "x").unwrap();
    let mut tree = logged(t.path(), true);
    let op = prune_op(&tree, "p");
    let report = dirops::run(&mut tree, &op, &CancelToken::default(), &mut |_| {});
    assert_eq!(report.failed.len(), 1);
    assert!(!t.path().join("p/d/f").exists());
    assert!(t.path().join(deep).exists());

    // A copying graft of it keeps the source.
    let op = DirOp {
        action: DirAction::Graft {
            dest: t.path().join("dst"),
            home: None,
        },
        ..op
    };
    let mut env = DirEnv {
        force_copy: true,
        ..DirEnv::default()
    };
    let cancel = CancelToken::default();
    let report = dirops::run_with(&mut tree, &op, &cancel, &mut |_| {}, &mut env);
    assert_eq!(report.done, 0);
    assert!(!report.failed.is_empty());
    assert!(t.path().join(deep).exists());
}

/// The path names something harmless, the remembered directory is the home
/// directory (it was moved since): the protection goes by identity too.
#[test]
fn the_protected_list_is_checked_against_the_identity_too() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["me/a.txt", "other/b.txt", "dst/"]);
    let mut tree = logged(t.path(), true);
    let other = *tree
        .children(tree.root())
        .iter()
        .find(|c| tree.dir_name(**c) == "other")
        .unwrap();
    let home = Some(t.path().join("me"));
    for action in [
        DirAction::Prune { home: home.clone() },
        DirAction::Graft {
            dest: t.path().join("dst"),
            home: home.clone(),
        },
    ] {
        let op = DirOp {
            dir: other,
            name: "other".into(),
            ident: dirops::ident_at(&t.path().join("me")).unwrap(),
            action,
        };
        let report = dirops::run(&mut tree, &op, &CancelToken::default(), &mut |_| {});
        assert_eq!(report.failed.len(), 1);
        let why = report.failed[0].1.to_string();
        assert!(why.contains("home directory"), "{why}");
        assert!(t.path().join("me/a.txt").exists());
        assert!(t.path().join("other/b.txt").exists());
    }
}
