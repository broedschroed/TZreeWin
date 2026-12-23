// SPDX-License-Identifier: GPL-3.0-or-later

//! Graft (Alt-G in the Directory Window): moving a branch, on the same
//! file system by renaming it, else by copying and deleting.

mod common;

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, SystemTime};

use common::*;
use tzw_core::app::{App, Effect, PromptKind};
use tzw_core::dirops::{self, DirAction, DirEnv, DirOp};
use tzw_core::ops::OpReport;
use tzw_core::tree::{CancelToken, DirId, Tree};

/// root/{dst/, keep/{k.txt}, p/{f.txt, q/{g.txt, r/}}}
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    make(
        t.path(),
        &["dst/", "keep/k.txt", "p/f.txt", "p/q/g.txt", "p/q/r/"],
    );
    let app = app_on(t.path());
    (t, app)
}

/// Alt-G with `text` as the destination; the effects of Enter.
fn graft(app: &mut App, text: &str) -> Vec<Effect> {
    press(app, "A-g");
    set_line(app, text);
    press(app, "Enter")
}

fn message(app: &App) -> String {
    app.message().unwrap_or_default().to_string()
}

fn tag_first(app: &mut App, rel: &str) {
    let d = find(app, rel).unwrap();
    app.tree_mut().set_tag(d, 0, true);
}

fn is_tagged(app: &App, rel: &str) -> bool {
    let d = find(app, rel).unwrap();
    app.tree().is_tagged(&app.tree().files(d)[0])
}

#[test]
fn graft_inside_the_tree_keeps_ids_and_tags() {
    let (t, mut app) = sample();
    let p = go(&mut app, "p");
    let q = find(&app, "p/q").unwrap();
    tag_first(&mut app, "p/q");
    tag_first(&mut app, "keep");
    press(&mut app, "A-g");
    assert_eq!(app.prompt().map(|p| p.kind), Some(PromptKind::GraftDest));
    assert!(app.prompt().unwrap().label().starts_with("Graft p to:"));
    set_line(&mut app, "../dst");
    let fx = press(&mut app, "Enter");
    run_effects(&mut app, fx);
    assert!(t.path().join("dst/p/q/g.txt").exists(), "{}", message(&app));
    assert!(!t.path().join("p").exists());
    assert_eq!(find(&app, "dst/p"), Some(p));
    assert_eq!(find(&app, "dst/p/q"), Some(q));
    assert!(is_tagged(&app, "dst/p/q"));
    assert!(is_tagged(&app, "keep"));
    assert_eq!(listed(&app), disk(t.path()));
    assert_eq!(app.cursor().dir, p, "the highlight follows");
    assert!(message(&app).contains("1 moved"), "{}", message(&app));
}

#[test]
fn graft_refuses_itself_its_parent_an_existing_name_and_the_root() {
    let (t, mut app) = sample();
    make(t.path(), &["keep/p/", "a/b/"]);
    fs::write(t.path().join("dst/p"), "a file").unwrap();
    symlink(t.path().join("p/q"), t.path().join("dst/into")).unwrap();
    symlink(t.path(), t.path().join("dst/up")).unwrap();
    let before = disk(t.path());
    let mut app2 = app_on(t.path());
    go(&mut app2, "p");
    for (text, why) in [
        (".", "inside"),
        ("q", "inside"),
        ("q/new/deeper", "inside"),
        ("../dst/into", "inside"),
        ("../dst/into/new", "inside"),
        ("..", "already"),
        ("../dst/up", "already"),
        ("../keep", "exists"),
        ("../dst", "exists"),
        ("../keep/k.txt", "not a directory"),
    ] {
        let fx = graft(&mut app2, text);
        assert!(
            !fx.iter().any(|e| matches!(e, Effect::StartOp(_))),
            "{text}"
        );
        assert!(app2.prompt().is_none(), "{text}");
        assert!(message(&app2).contains(why), "{text}: {}", message(&app2));
    }
    assert_eq!(disk(t.path()), before);
    press(&mut app, "A-g");
    assert!(app.prompt().is_none(), "the root");
}

#[test]
fn graft_refuses_the_home_directory_and_its_ancestors() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["users/me/", "other/"]);
    let mut app = app_on(t.path());
    app.set_home_dir(Some(t.path().join("users/me")));
    for dir in ["users", "users/me"] {
        go(&mut app, dir);
        let fx = press(&mut app, "A-g");
        assert!(fx.contains(&Effect::Beep), "{dir}");
        assert!(app.prompt().is_none(), "{dir}");
    }
}

#[test]
fn graft_asks_before_making_the_destination() {
    let (t, mut app) = sample();
    go(&mut app, "p");
    graft(&mut app, "../dst/new/er");
    assert_eq!(app.prompt().map(|p| p.kind), Some(PromptKind::MakePath));
    press(&mut app, "n");
    assert!(!t.path().join("dst/new").exists());
    assert!(t.path().join("p").exists());

    let p = find(&app, "p").unwrap();
    tag_first(&mut app, "p");
    graft(&mut app, "../dst/new/er");
    act(&mut app, "y");
    assert!(t.path().join("dst/new/er/p/q/g.txt").exists());
    assert_eq!(find(&app, "dst/new/er/p"), Some(p), "{:?}", listed(&app));
    assert!(is_tagged(&app, "dst/new/er/p"));
    assert_eq!(listed(&app), disk(t.path()));
}

#[test]
fn graft_into_a_new_sibling_keeps_the_tags() {
    // The destination's parent is the source's parent: reading it again
    // must not lose the branch that is being moved.
    let (t, mut app) = sample();
    let p = go(&mut app, "p");
    tag_first(&mut app, "p/q");
    graft(&mut app, "../fresh");
    act(&mut app, "y");
    assert_eq!(find(&app, "fresh/p"), Some(p));
    assert!(is_tagged(&app, "fresh/p/q"));
    assert_eq!(listed(&app), disk(t.path()));
}

#[test]
fn graft_into_an_unlogged_directory_logs_it() {
    let (t, _) = sample();
    make(t.path(), &["dst/other.txt", "dst/sub/s.txt"]);
    let mut app = App::new(logged(t.path(), false));
    let p = go(&mut app, "p");
    press(&mut app, "+");
    tag_first(&mut app, "p");
    let fx = graft(&mut app, "../dst");
    run_effects(&mut app, fx);
    assert_eq!(find(&app, "dst/p"), Some(p), "{:?}", listed(&app));
    assert!(is_tagged(&app, "dst/p"));
    assert_eq!(
        listed(&app),
        [
            "dst/",
            "dst/other.txt",
            "dst/p/",
            "dst/p/f.txt",
            "dst/p/q+/",
            "dst/sub+/",
            "keep+/",
        ]
    );
    assert!(t.path().join("dst/p/q/g.txt").exists());
}

#[test]
fn graft_out_of_the_tree_removes_the_branch() {
    let (t, mut app) = sample();
    let outside = tempfile::tempdir().unwrap();
    go(&mut app, "p/q");
    let fx = graft(&mut app, &outside.path().display().to_string());
    run_effects(&mut app, fx);
    assert!(outside.path().join("q/g.txt").exists(), "{}", message(&app));
    assert!(find(&app, "p/q").is_none());
    assert_eq!(listed(&app), disk(t.path()));
    assert_eq!(app.cursor().dir, find(&app, "p").unwrap());
}

#[test]
fn graft_does_not_replace_what_appeared_after_the_prompt() {
    let (t, mut app) = sample();
    go(&mut app, "p");
    let fx = graft(&mut app, "../dst");
    make(t.path(), &["dst/p/"]);
    run_effects(&mut app, fx);
    assert!(t.path().join("p/f.txt").exists());
    assert_eq!(disk(&t.path().join("dst")), ["p/"]);
    assert!(message(&app).contains("1 failed"), "{}", message(&app));
}

#[test]
fn graft_prompt_offers_the_history_and_tab() {
    let (t, mut app) = sample();
    go(&mut app, "p/q");
    let fx = graft(&mut app, "../../dst");
    run_effects(&mut app, fx);
    go(&mut app, "keep");
    press(&mut app, "A-g");
    assert_eq!(app.input().unwrap().1.text, "../../dst");
    set_line(&mut app, "");
    press(&mut app, "Tab");
    assert_eq!(
        app.input().unwrap().1.text,
        t.path().join("keep").display().to_string()
    );
    press(&mut app, "F3");
    assert_eq!(app.input().unwrap().1.text, "../../dst");
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn graft_moves_non_utf8_names() {
    let t = tempfile::tempdir().unwrap();
    let name = OsString::from_vec(b"d\xfe".to_vec());
    fs::create_dir_all(t.path().join(&name)).unwrap();
    fs::create_dir(t.path().join("z")).unwrap();
    let mut app = app_on(t.path());
    press(&mut app, "Down");
    let fx = graft(&mut app, "../z");
    run_effects(&mut app, fx);
    assert!(t.path().join("z").join(&name).is_dir(), "{}", message(&app));
}

#[test]
fn split_screen_sides_follow_a_grafted_branch() {
    let (_t, mut app) = sample();
    go(&mut app, "p/q");
    press(&mut app, "F8 Tab");
    go(&mut app, "p");
    let fx = graft(&mut app, "../dst");
    run_effects(&mut app, fx);
    let other = app.inactive_pane().unwrap().dir;
    assert_eq!(Some(other), find(&app, "dst/p/q"));
}

// -- across file systems (the rename is made to fail) ------------------------

fn dir_of(tree: &Tree, name: &str) -> DirId {
    *tree
        .children(tree.root())
        .iter()
        .find(|c| tree.dir_name(**c) == name)
        .unwrap()
}

fn graft_op(tree: &Tree, name: &str, dest: &Path) -> DirOp {
    let dir = dir_of(tree, name);
    DirOp {
        dir,
        name: name.into(),
        ident: dirops::ident_at(&tree.path(dir)).unwrap(),
        action: DirAction::Graft {
            dest: dest.to_path_buf(),
            home: None,
        },
    }
}

fn copy_graft(tree: &mut Tree, dest: &Path, env: &mut DirEnv) -> OpReport {
    let op = graft_op(tree, "p", dest);
    env.force_copy = true;
    dirops::run_with(tree, &op, &CancelToken::default(), &mut |_| {}, env)
}

fn errors(r: &OpReport) -> String {
    r.failed
        .iter()
        .map(|(p, e)| format!("{}: {e}", p.display()))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Everything of the branch is still there.
fn source_intact(t: &Path) {
    for f in ["p/f.txt", "p/q/g.txt", "p/q/r"] {
        assert!(t.join(f).exists(), "{f}");
    }
}

#[test]
fn a_copying_graft_keeps_content_times_modes_and_links() {
    let (t, _) = sample();
    let outside = tempfile::tempdir().unwrap();
    make(outside.path(), &["precious.txt"]);
    symlink(outside.path(), t.path().join("p/dirlink")).unwrap();
    symlink("../nowhere", t.path().join("p/q/dangling")).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::File::open(t.path().join("p/q/g.txt"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    fs::set_permissions(t.path().join("p/q/r"), fs::Permissions::from_mode(0o750)).unwrap();
    fs::File::open(t.path().join("p/q/r"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let before = disk(&t.path().join("p"));

    let mut tree = logged(t.path(), true);
    let p = dir_of(&tree, "p");
    tree.set_tag(p, 1, true); // p/f.txt (after dirlink)
    let report = copy_graft(&mut tree, &t.path().join("dst"), &mut DirEnv::default());
    assert!(report.failed.is_empty(), "{}", errors(&report));
    assert!(!t.path().join("p").exists());
    let moved = t.path().join("dst/p");
    assert_eq!(disk(&moved), before);
    assert_eq!(
        fs::read_to_string(moved.join("q/g.txt")).unwrap(),
        "p/q/g.txt"
    );
    assert_eq!(
        fs::metadata(moved.join("q/g.txt"))
            .unwrap()
            .modified()
            .unwrap(),
        old
    );
    let r = fs::metadata(moved.join("q/r")).unwrap();
    assert_eq!(r.mode() & 0o7777, 0o750);
    assert_eq!(r.modified().unwrap(), old);
    assert_eq!(
        fs::read_link(moved.join("dirlink")).unwrap(),
        outside.path()
    );
    assert_eq!(disk(outside.path()), ["precious.txt"]);
    // The tree moved the branch, with its tag.
    let dst = dir_of(&tree, "dst");
    assert_eq!(tree.children(dst), [p]);
    assert!(tree.is_tagged(&tree.files(p)[1]));
}

#[test]
fn a_special_file_keeps_the_whole_source() {
    let (t, _) = sample();
    let fifo = std::ffi::CString::new(
        t.path()
            .join("p/q/pipe")
            .into_os_string()
            .into_encoded_bytes(),
    )
    .unwrap();
    // SAFETY: a live NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let mut tree = logged(t.path(), true);
    let report = copy_graft(&mut tree, &t.path().join("dst"), &mut DirEnv::default());
    assert!(!report.failed.is_empty());
    assert_eq!(report.done, 0);
    assert!(
        errors(&report).contains("NOT deleted"),
        "{}",
        errors(&report)
    );
    source_intact(t.path());
    // The partial copy is shown, not hidden.
    assert!(t.path().join("dst/p/f.txt").exists());
    let dst = dir_of(&tree, "dst");
    assert_eq!(tree.children(dst).len(), 1);
}

#[test]
fn an_unreadable_file_keeps_the_whole_source() {
    let (t, _) = sample();
    fs::set_permissions(
        t.path().join("p/q/g.txt"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let mut tree = logged(t.path(), true);
    let report = copy_graft(&mut tree, &t.path().join("dst"), &mut DirEnv::default());
    assert!(errors(&report).contains("g.txt"), "{}", errors(&report));
    source_intact(t.path());
}

#[test]
fn an_abort_keeps_the_whole_source_and_leaves_no_partial_file() {
    let (t, _) = sample();
    let mut tree = logged(t.path(), true);
    let op = graft_op(&tree, "p", &t.path().join("dst"));
    let cancel = CancelToken::default();
    let mut env = DirEnv {
        force_copy: true,
        ..DirEnv::default()
    };
    dirops::run_with(&mut tree, &op, &cancel, &mut |_| cancel.cancel(), &mut env);
    source_intact(t.path());
    let copied = disk(&t.path().join("dst"));
    assert!(
        copied.iter().all(|n| !n.contains(".tzw-copy")),
        "{copied:?}"
    );
    assert!(!t.path().join("dst/p/q/g.txt").exists());
}

#[test]
fn what_changed_or_appeared_after_it_was_copied_is_not_deleted() {
    let (t, _) = sample();
    let base = t.path().to_path_buf();
    let mut tree = logged(t.path(), true);
    let mut change = |_: &Path| {
        fs::write(base.join("p/f.txt"), "changed after the copy").unwrap();
        fs::write(base.join("p/q/new.txt"), "new").unwrap();
    };
    let mut env = DirEnv {
        before_delete: Some(&mut change),
        ..DirEnv::default()
    };
    let report = copy_graft(&mut tree, &base.join("dst"), &mut env);
    assert_eq!(
        fs::read_to_string(base.join("p/f.txt")).unwrap(),
        "changed after the copy"
    );
    assert!(base.join("p/q/new.txt").exists());
    assert!(!base.join("p/q/g.txt").exists(), "unchanged: moved");
    assert!(base.join("dst/p/q/g.txt").exists());
    assert!(report.failed.len() >= 2, "{}", errors(&report));
}

#[test]
fn a_damaged_copy_keeps_the_whole_source() {
    let (t, _) = sample();
    let base = t.path().to_path_buf();
    let mut tree = logged(t.path(), true);
    let mut damage = |_: &Path| {
        fs::write(base.join("dst/p/q/g.txt"), "x").unwrap();
    };
    let mut env = DirEnv {
        before_verify: Some(&mut damage),
        ..DirEnv::default()
    };
    let report = copy_graft(&mut tree, &base.join("dst"), &mut env);
    assert!(!report.failed.is_empty());
    source_intact(&base);
}

#[test]
fn a_directory_swapped_for_a_symlink_is_neither_copied_nor_deleted() {
    let (t, _) = sample();
    let outside = tempfile::tempdir().unwrap();
    make(outside.path(), &["secret.txt"]);
    let base = t.path().to_path_buf();
    let q = base.join("p/q");
    let mut tree = logged(t.path(), true);
    let mut swap = |p: &Path| {
        if p == q {
            fs::rename(&q, base.join("moved-q")).unwrap();
            symlink(outside.path(), &q).unwrap();
        }
    };
    let mut env = DirEnv {
        before_enter: Some(&mut swap),
        ..DirEnv::default()
    };
    let report = copy_graft(&mut tree, &base.join("dst"), &mut env);
    assert!(!report.failed.is_empty());
    assert_eq!(disk(outside.path()), ["secret.txt"]);
    assert!(!base.join("dst/p/q/secret.txt").exists());
    assert!(base.join("p/f.txt").exists());
}

/// A real second file system, where there is one (`/dev/shm`).
#[test]
fn a_graft_to_another_file_system() {
    let (t, _) = sample();
    let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
        return;
    };
    if fs::metadata(other.path()).unwrap().dev() == fs::metadata(t.path()).unwrap().dev() {
        return;
    }
    let mut app = app_on(t.path());
    go(&mut app, "p");
    let fx = graft(&mut app, &other.path().display().to_string());
    run_effects(&mut app, fx);
    assert_eq!(
        disk(other.path()),
        ["p/", "p/f.txt", "p/q/", "p/q/g.txt", "p/q/r/"],
        "{}",
        message(&app)
    );
    assert!(!t.path().join("p").exists());
    assert_eq!(listed(&app), disk(t.path()));
}

/// Creating the levels before a `..` that follows a missing one would leave
/// stray directories, here inside the branch.
#[test]
fn dot_dot_after_a_missing_level_is_refused_and_nothing_is_made() {
    let (t, mut app) = sample();
    let before = disk(t.path());
    let text = "nonexist/../p/new/../../out";

    let mut tree = logged(t.path(), true);
    let op = graft_op(&tree, "p", &t.path().join(text));
    let report = dirops::run(&mut tree, &op, &CancelToken::default(), &mut |_| {});
    assert!(errors(&report).contains(".."), "{}", errors(&report));
    assert_eq!(disk(t.path()), before);

    go(&mut app, "p");
    let fx = graft(&mut app, &format!("../{text}"));
    assert!(fx.contains(&Effect::Beep), "{fx:?}");
    assert!(app.prompt().is_none());
    assert!(message(&app).contains(".."), "{}", message(&app));
    assert_eq!(disk(t.path()), before);
}
