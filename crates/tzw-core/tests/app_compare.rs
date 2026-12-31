// SPDX-License-Identifier: GPL-3.0-or-later

//! Comparing a directory (C) or a branch (Alt-C) of the Directory Window
//! with a second directory: the matching files are tagged. Everything
//! happens in temporary directories; no file is changed.

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, SystemTime};

use common::*;
use tzw_core::app::{run_request, App, Effect, OpRequest, PromptKind};
use tzw_core::compare::{
    matches, name_key, read_side, read_side_where, BinaryRule, Criteria, Identical, Item,
    SideError, SizeRule, Tolerance,
};
use tzw_core::ops::Phase;
use tzw_core::tree::CancelToken;

fn at(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
}

fn set_mtime(p: &Path, secs: u64) {
    let f = fs::OpenOptions::new().write(true).open(p).unwrap();
    f.set_modified(at(secs)).unwrap();
}

/// The tagged files of the tree, as paths below its root.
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

fn tag(app: &mut App, rel: &str) {
    let (dir, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    let d = find(app, dir).unwrap();
    let idx = (app.tree().files(d).iter())
        .position(|f| f.name == name)
        .unwrap();
    app.tree_mut().set_tag(d, idx, true);
}

fn label(app: &App) -> String {
    app.prompt().expect("a prompt").label()
}

fn criteria(app: &App) -> Criteria {
    match app.prompt().map(|p| p.kind) {
        Some(PromptKind::CompareOptions { criteria }) => criteria,
        other => panic!("not the options menu: {other:?}"),
    }
}

/// Opens the compare of `dir` (`alt`: its branch) with `dest`: the
/// options menu is open afterwards.
fn open_options(app: &mut App, dir: &str, alt: bool, dest: &Path) {
    go(app, dir);
    press(app, if alt { "A-c" } else { "c" });
    assert_eq!(app.prompt().map(|p| p.kind), Some(PromptKind::CompareDest));
    set_line(app, &dest.display().to_string());
    press(app, "Enter");
    criteria(app);
}

/// The request the Enter of the options menu starts.
fn start(app: &mut App) -> OpRequest {
    let fx = press(app, "Enter");
    let mut reqs = fx.into_iter().filter_map(|e| match e {
        Effect::StartOp(r) => Some(r),
        _ => None,
    });
    let req = reqs.next().expect("a job");
    assert!(matches!(req, OpRequest::Compare(_)), "{req:?}");
    req
}

/// Runs `req` as the session does, `cancel` set before if asked; the
/// number of files compared (progress events of files).
fn run(app: &mut App, req: OpRequest, cancel: bool) -> usize {
    let token = CancelToken::default();
    if cancel {
        token.cancel();
    }
    let mut tree = app.take_tree_for_job(&req);
    let mut events = 0;
    let report = run_request(&mut tree, &req, &token, &mut |p| {
        if matches!(p.phase, Phase::End { .. }) {
            events += 1;
        }
    });
    app.finish_job(tree, &report, cancel);
    events
}

/// A tree `root` with the first directory `a` and a second directory
/// outside of it.
fn dirs(first: &[&str], second: &[&str]) -> (tempfile::TempDir, tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("a")).unwrap();
    let a: Vec<String> = first.iter().map(|n| format!("a/{n}")).collect();
    make(t.path(), &a.iter().map(String::as_str).collect::<Vec<_>>());
    make(other.path(), second);
    let app = app_on(t.path());
    (t, other, app)
}

#[test]
fn c_asks_for_the_second_directory() {
    let (_t, _o, mut app) = dirs(&["x"], &["x"]);
    go(&mut app, "a");
    press(&mut app, "c");
    assert_eq!(label(&app), "Compare a with:");
    assert_eq!(app.input().unwrap().1.text, "");
    press(&mut app, "Esc");
    assert!(app.prompt().is_none());
    // In a file window C is still Copy.
    press(&mut app, "Enter c Enter");
    assert!(label(&app).starts_with("Copy x to:"), "{}", label(&app));
}

#[test]
fn the_default_is_the_other_sides_directory() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/x", "b/x"]);
    let other = tempfile::tempdir().unwrap();
    let mut app = app_on(t.path());
    // Without a Split Screen: the last compare destination.
    open_options(&mut app, "a", false, other.path());
    press(&mut app, "Esc");
    press(&mut app, "c");
    assert_eq!(
        app.input().unwrap().1.text,
        other.path().display().to_string()
    );
    press(&mut app, "Esc");
    // In a Split Screen: the other side's directory.
    go(&mut app, "b");
    press(&mut app, "F8 Tab");
    go(&mut app, "a");
    press(&mut app, "c");
    let b = t.path().join("b");
    assert_eq!(app.input().unwrap().1.text, b.display().to_string());
}

#[test]
fn a_missing_directory_gives_a_message_and_no_job() {
    let (t, _o, mut app) = dirs(&["x"], &[]);
    go(&mut app, "a");
    press(&mut app, "c");
    let missing = t.path().join("nothing/here");
    set_line(&mut app, &missing.display().to_string());
    let fx = press(&mut app, "Enter");
    assert_eq!(fx, [Effect::Beep]);
    assert!(app.prompt().is_none());
    let msg = app.message().unwrap_or_default().to_owned();
    assert!(msg.contains("nothing/here"), "{msg}");
    // A file is no directory.
    press(&mut app, "c");
    set_line(&mut app, &t.path().join("a/x").display().to_string());
    let fx = press(&mut app, "Enter");
    assert_eq!(fx, [Effect::Beep]);
    assert!(app.prompt().is_none());
    assert!(app.message().unwrap().contains("not a directory"));
    // A directory that goes before the job reads it: the job ends with
    // the reason and tags nothing.
    let gone = tempfile::tempdir().unwrap();
    let gone_path = gone.path().to_path_buf();
    open_options(&mut app, "a", false, &gone_path);
    press(&mut app, "u");
    drop(gone);
    let req = start(&mut app);
    run(&mut app, req, false);
    assert!(tagged(&app).is_empty());
    let msg = app.message().unwrap_or_default();
    assert!(msg.starts_with("Nothing tagged - "), "{msg}");
    assert!(msg.contains(&gone_path.display().to_string()), "{msg}");
}

#[test]
fn options_menu_keys_change_the_state_and_label() {
    let (_t, o, mut app) = dirs(&["x"], &["x"]);
    open_options(&mut app, "a", false, o.path());
    assert_eq!(criteria(&app), Criteria::default());
    assert!(
        label(&app).starts_with("Nothing to compare"),
        "{}",
        label(&app)
    );
    let ident = |app: &App| criteria(app).identical;
    press(&mut app, "i");
    assert_eq!(ident(&app), Some(Identical::Name));
    assert_eq!(label(&app), "Identical name");
    press(&mut app, "i");
    assert_eq!(ident(&app), Some(Identical::NameSize));
    press(&mut app, "i");
    assert_eq!(ident(&app), Some(Identical::NameDate));
    press(&mut app, "i");
    assert_eq!(ident(&app), Some(Identical::NameSizeDate));
    assert_eq!(label(&app), "Identical name+size+date");
    press(&mut app, "i");
    assert_eq!(ident(&app), None);
    press(&mut app, "u n o");
    let c = criteria(&app);
    assert!(c.unique && c.newer && c.older);
    assert_eq!(label(&app), "Unique  Newer  Older");
    press(&mut app, "n o");
    let sizes: Vec<_> = (0..4)
        .map(|_| {
            press(&mut app, "s");
            criteria(&app).size
        })
        .collect();
    assert_eq!(
        sizes,
        [
            Some(SizeRule::Smaller),
            Some(SizeRule::Larger),
            Some(SizeRule::Differ),
            None
        ]
    );
    press(&mut app, "b");
    assert_eq!(criteria(&app).binary, Some(BinaryRule::Same));
    press(&mut app, "b");
    assert_eq!(criteria(&app).binary, Some(BinaryRule::Different));
    assert_eq!(label(&app), "Unique  Binary different");
    press(&mut app, "b");
    assert_eq!(criteria(&app).binary, None);
    assert!(criteria(&app).case_sensitive);
    press(&mut app, "c");
    assert!(!criteria(&app).case_sensitive);
    // Every criterion at once fits a line of 80 columns.
    press(&mut app, "i i i i n o s s s b b");
    assert!(label(&app).chars().count() <= 80, "{}", label(&app));
    let fx = press(&mut app, "z");
    assert_eq!(fx, [Effect::Beep]);
    press(&mut app, "Esc");
    assert!(app.prompt().is_none());
}

#[test]
fn no_criterion_beeps() {
    let (_t, o, mut app) = dirs(&["x"], &["x"]);
    open_options(&mut app, "a", false, o.path());
    // Case alone is no criterion.
    press(&mut app, "c");
    let fx = press(&mut app, "Enter");
    assert_eq!(fx, [Effect::Beep]);
    assert_eq!(app.message(), Some("Nothing to compare"));
    criteria(&app);
    assert!(tagged(&app).is_empty());
}

#[test]
fn unique_tags_the_files_missing_from_the_second_directory() {
    let (t, o, _) = dirs(
        &["x", "y", "z", "l", "sub/deep"],
        &["y", "sub/deep", "sub/l"],
    );
    // A link of the same name is no partner, nor is a directory; a link in
    // the first directory is never compared.
    symlink(o.path().join("y"), o.path().join("l")).unwrap();
    fs::create_dir(o.path().join("z")).unwrap();
    symlink(t.path().join("a/x"), t.path().join("a/m")).unwrap();
    let mut app = app_on(t.path());
    let before = listed(&app);
    open_options(&mut app, "a", false, o.path());
    press(&mut app, "u");
    let req = start(&mut app);
    assert_eq!(req.activity(), "Comparing");
    assert_eq!(req.verb(), "compared");
    run(&mut app, req, false);
    // Only the directory itself, not its subdirectory.
    assert_eq!(tagged(&app), ["a/l", "a/x", "a/z"]);
    assert_eq!(app.message(), Some("3 files tagged"));
    // The second directory was not logged into the tree, nothing changed.
    assert_eq!(listed(&app), before);
    assert_eq!(fs::read_to_string(t.path().join("a/x")).unwrap(), "a/x");
}

#[test]
fn newer_tags_only_newer_files() {
    let (t, o, _) = dirs(&["p", "q", "r", "s"], &["p", "q", "r"]);
    let a = t.path().join("a");
    for (n, first, second) in [("p", 2000, 1000), ("q", 1000, 2000), ("r", 1000, 1000)] {
        set_mtime(&a.join(n), first);
        set_mtime(&o.path().join(n), second);
    }
    let mut app = app_on(t.path());
    open_options(&mut app, "a", false, o.path());
    press(&mut app, "n");
    let req = start(&mut app);
    run(&mut app, req, false);
    assert_eq!(tagged(&app), ["a/p"]);
    assert_eq!(app.message(), Some("1 file tagged"));
    // Nothing newer: nothing tagged.
    let (_t2, o2, mut app2) = dirs(&["p"], &["p"]);
    open_options(&mut app2, "a", false, o2.path());
    press(&mut app2, "n");
    let req = start(&mut app2);
    run(&mut app2, req, false);
    assert!(tagged(&app2).is_empty());
    assert_eq!(app2.message(), Some("No file matches"));
}

#[test]
fn binary_runs_as_a_job_and_tags_the_equal_files() {
    let (t, o, _) = dirs(&[], &[]);
    let a = t.path().join("a");
    for (n, c) in [("same", "x"), ("diff", "1"), ("only", "x")] {
        fs::write(a.join(n), c).unwrap();
    }
    for (n, c) in [("same", "x"), ("diff", "2")] {
        fs::write(o.path().join(n), c).unwrap();
    }
    let mut app = app_on(t.path());
    open_options(&mut app, "a", false, o.path());
    press(&mut app, "b");
    let req = start(&mut app);
    assert!(app.prompt().is_none());
    // One event per file of the first directory.
    assert_eq!(run(&mut app, req, false), 3);
    assert_eq!(tagged(&app), ["a/same"]);
    assert_eq!(app.message(), Some("1 file tagged"));
}

#[test]
fn existing_tags_stay() {
    let (_t, o, mut app) = dirs(&["x", "y", "z"], &["y", "z"]);
    tag(&mut app, "a/z");
    open_options(&mut app, "a", false, o.path());
    press(&mut app, "u");
    let req = start(&mut app);
    run(&mut app, req, false);
    // y is not unique and stays untagged, z is not unique and stays tagged.
    assert_eq!(tagged(&app), ["a/x", "a/z"]);
}

#[test]
fn esc_aborts_without_touching_tags() {
    let (_t, o, mut app) = dirs(&["x", "y", "z"], &["x", "y"]);
    tag(&mut app, "a/y");
    let before = tagged(&app);
    open_options(&mut app, "a", false, o.path());
    press(&mut app, "u b");
    let req = start(&mut app);
    run(&mut app, req, true);
    assert_eq!(tagged(&app), before);
    let msg = app.message().unwrap_or_default();
    assert!(msg.contains("aborted"), "{msg}");
    assert!(!app.is_busy());
}

#[test]
fn alt_c_compares_the_branch() {
    let (_t, o, mut app) = dirs(&["x", "w", "sub/y", "sub/z"], &["x", "sub/w", "sub/y"]);
    go(&mut app, "a");
    press(&mut app, "A-c");
    assert_eq!(label(&app), "Compare branch a with:");
    press(&mut app, "Esc");
    open_options(&mut app, "a", true, o.path());
    press(&mut app, "u");
    let req = start(&mut app);
    run(&mut app, req, false);
    // Partners by the path within the branch.
    assert_eq!(tagged(&app), ["a/sub/z", "a/w"]);
    assert_eq!(app.message(), Some("2 files tagged"));
}

#[test]
fn settings_are_remembered_in_the_session_and_f12_resets() {
    let (_t, o, mut app) = dirs(&["x"], &["x"]);
    open_options(&mut app, "a", false, o.path());
    press(&mut app, "u n");
    let req = start(&mut app);
    run(&mut app, req, false);
    let chosen = Criteria {
        unique: true,
        newer: true,
        ..Criteria::default()
    };
    open_options(&mut app, "a", false, o.path());
    assert_eq!(criteria(&app), chosen);
    press(&mut app, "Esc");
    // The branch compare has settings of its own.
    open_options(&mut app, "a", true, o.path());
    assert_eq!(criteria(&app), Criteria::default());
    press(&mut app, "Esc");
    open_options(&mut app, "a", false, o.path());
    press(&mut app, "F12");
    assert_eq!(criteria(&app), Criteria::default());
}

#[test]
fn the_tolerance_of_the_app_goes_into_the_plan() {
    let (_t, o, mut app) = dirs(&["x"], &["x"]);
    let tol = Tolerance {
        two_seconds: true,
        one_hour: false,
    };
    app.set_compare_tolerance(tol);
    assert_eq!(app.compare_tolerance(), tol);
    open_options(&mut app, "a", false, o.path());
    press(&mut app, "i");
    match start(&mut app) {
        OpRequest::Compare(plan) => {
            assert_eq!(plan.tol, tol);
            assert_eq!(plan.first.len(), 1);
            assert_eq!(plan.second_dir, o.path());
            assert!(!plan.branch);
        }
        other => panic!("{other:?}"),
    }
}

/// Runs `req`, cancelling when `stop` says so for a progress event.
fn run_cancelling(app: &mut App, req: OpRequest, stop: impl Fn(Phase) -> bool) {
    let token = CancelToken::default();
    let inner = token.clone();
    let mut tree = app.take_tree_for_job(&req);
    let report = run_request(&mut tree, &req, &token, &mut |p| {
        if stop(p.phase) {
            inner.cancel();
        }
    });
    app.finish_job(tree, &report, token.is_cancelled());
}

#[test]
fn esc_after_the_first_file_leaves_the_tags_as_before() {
    let (_t, o, mut app) = dirs(&["x", "y", "z"], &["y"]);
    tag(&mut app, "a/y");
    let before = tagged(&app);
    open_options(&mut app, "a", false, o.path());
    press(&mut app, "u");
    let req = start(&mut app);
    run_cancelling(&mut app, req, |p| matches!(p, Phase::End { .. }));
    assert_eq!(tagged(&app), before);
    let msg = app.message().unwrap_or_default();
    assert!(msg.contains("aborted"), "{msg}");
}

#[test]
fn esc_while_the_second_branch_is_read_leaves_the_tags_as_before() {
    let (_t, o, mut app) = dirs(&["x", "sub/y"], &["sub/y", "more/z"]);
    tag(&mut app, "a/sub/y");
    let before = tagged(&app);
    open_options(&mut app, "a", true, o.path());
    press(&mut app, "u");
    let req = start(&mut app);
    run_cancelling(&mut app, req, |p| p == Phase::Start);
    assert_eq!(tagged(&app), before);
    assert!(app.message().unwrap_or_default().contains("aborted"));
    // A cancelled token: nothing read, nothing tagged.
    let token = CancelToken::default();
    token.cancel();
    let r = read_side(o.path(), true, &token, &mut |_| {});
    assert!(matches!(r, Err(SideError::Aborted)));
}

#[test]
fn the_branch_walk_stays_on_its_file_system() {
    use std::os::unix::fs::MetadataExt;
    // /dev/shm is a file system of its own below /dev on most Linux
    // systems; without one there is nothing to check.
    let shm = Path::new("/dev/shm");
    let dev = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
    if dev(shm).is_none() || dev(shm) == dev(Path::new("/dev")) {
        eprintln!("no separate /dev/shm: skipped");
        return;
    }
    let Ok(mine) = tempfile::Builder::new()
        .prefix("tzw-compare")
        .tempfile_in(shm)
    else {
        eprintln!("/dev/shm not writable: skipped");
        return;
    };
    let name = mine.path().file_name().unwrap().to_owned();
    let items = read_side(
        Path::new("/dev"),
        true,
        &CancelToken::default(),
        &mut |_| {},
    )
    .ok()
    .unwrap();
    assert!(
        !items.iter().any(|i| i.path.file_name() == Some(&name)),
        "the walk entered /dev/shm"
    );
    // A link to a directory there is not followed either.
    let links = tempfile::tempdir().unwrap();
    symlink(shm, links.path().join("shm")).unwrap();
    let items = read_side(links.path(), true, &CancelToken::default(), &mut |_| {})
        .ok()
        .unwrap();
    assert!(items.is_empty(), "{items:?}");
    // Read directly it is found.
    let items = read_side(shm, false, &CancelToken::default(), &mut |_| {})
        .ok()
        .unwrap();
    assert!(items.iter().any(|i| i.path.file_name() == Some(&name)));
}

#[test]
fn esc_inside_a_large_directory_stops_the_read() {
    let big = tempfile::tempdir().unwrap();
    for i in 0..300 {
        fs::write(big.path().join(format!("f{i}")), "x").unwrap();
    }
    // Cancelled after the check before the directory: only the check
    // between its entries can see it.
    let token = CancelToken::default();
    let inner = token.clone();
    let r = read_side(big.path(), false, &token, &mut |_| inner.cancel());
    assert!(matches!(r, Err(SideError::Aborted)), "{r:?}");
    // Not cancelled: all of them.
    let r = read_side(big.path(), false, &CancelToken::default(), &mut |_| {});
    assert_eq!(r.ok().unwrap().len(), 300);
}

#[test]
fn the_second_side_keeps_only_names_of_the_first_and_matches_the_same() {
    let first_dir = tempfile::tempdir().unwrap();
    let second_dir = tempfile::tempdir().unwrap();
    for (name, content) in [("a", "1"), ("B", "22"), ("sub/c", "3"), ("only1", "4")] {
        let p = first_dir.path().join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }
    for (name, content) in [
        ("a", "1"),
        ("b", "2"),
        ("sub/c", "33"),
        ("sub/C", "3"),
        ("extra", "x"),
        ("sub/extra", "y"),
        ("deep/a", "1"),
    ] {
        let p = second_dir.path().join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }
    let token = CancelToken::default();
    let first: Vec<Item> = read_side(first_dir.path(), true, &token, &mut |_| {}).unwrap();
    let full = read_side(second_dir.path(), true, &token, &mut |_| {}).unwrap();
    let tol = Tolerance::default();
    for case_sensitive in [true, false] {
        let keys: std::collections::HashSet<Vec<u8>> = (first.iter())
            .map(|i| name_key(&i.name, case_sensitive))
            .collect();
        let kept = read_side_where(second_dir.path(), true, &token, &mut |_| {}, &|n| {
            keys.contains(&name_key(n, case_sensitive))
        })
        .unwrap();
        assert!(kept.len() < full.len());
        assert!(kept
            .iter()
            .all(|i| keys.contains(&name_key(&i.name, case_sensitive))));
        let rules = [
            Criteria {
                identical: Some(Identical::Name),
                ..Criteria::default()
            },
            Criteria {
                identical: Some(Identical::NameSize),
                ..Criteria::default()
            },
            Criteria {
                unique: true,
                ..Criteria::default()
            },
            Criteria {
                size: Some(SizeRule::Differ),
                ..Criteria::default()
            },
            Criteria {
                binary: Some(BinaryRule::Same),
                unique: true,
                ..Criteria::default()
            },
        ];
        for c in rules {
            let c = Criteria {
                case_sensitive,
                ..c
            };
            let all = matches(&first, &full, &c, tol, &token, &mut |_| {}).unwrap();
            let few = matches(&first, &kept, &c, tol, &token, &mut |_| {}).unwrap();
            assert_eq!(all, few, "{c:?}");
        }
    }
}
