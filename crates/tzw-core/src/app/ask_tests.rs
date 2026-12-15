// SPDX-License-Identifier: GPL-3.0-or-later

//! The questions of Ctrl-D and of the rename preview where one entry
//! changed behind a draft that was carried over a refresh (the generation
//! fits, the names do not).

use std::fs;

use super::*;
use crate::keys::{Key, KeyCode};
use crate::tree::{log_dir, CancelToken, LogOptions};

fn logged(root: &std::path::Path) -> Tree {
    let mut tree = Tree::new(root.to_path_buf());
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    tree
}

fn press(app: &mut App, keys: &str) -> Vec<Effect> {
    keys.chars()
        .flat_map(|c| {
            let k = match c {
                '^' => Key::plain(KeyCode::Enter),
                'D' => Key::ctrl(KeyCode::Char('d')),
                c => Key::char(c),
            };
            app.handle_key(k)
        })
        .collect()
}

#[test]
fn a_changed_entry_is_skipped_and_the_rest_runs_with_a_note() {
    let t = tempfile::tempdir().unwrap();
    for n in ["a.txt", "b.txt", "c.bin"] {
        fs::write(t.path().join(n), n).unwrap();
    }
    let mut app = App::new(logged(t.path()));
    press(&mut app, "^ttt");
    press(&mut app, "Dyyn");
    // Only c.bin changes (same index, other name); the draft is carried
    // over the refresh as the Browse Window does.
    fs::rename(t.path().join("c.bin"), t.path().join("c.dat")).unwrap();
    let sub = logged(t.path());
    let root = app.tree().root();
    app.tree_mut().graft(root, sub);
    let g = app.tree.structure_generation();
    app.keep_drafts_fresh(true, false, g);
    let fx = press(&mut app, "y");
    let req = fx
        .iter()
        .find_map(|e| match e {
            Effect::StartOp(r) => Some(r.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the rest runs: {fx:?} {:?}", app.message()));
    match &req {
        OpRequest::Files(p) => {
            let r = FileRef {
                dir: app.tree().root(),
                idx: 0,
            };
            assert_eq!(p.items, vec![r]);
        }
        other => panic!("{other:?}"),
    }
    let mut tree = app.take_tree_for_job(&req);
    let report = run_request(&mut tree, &req, &CancelToken::default(), &mut |_| {});
    app.finish_job(tree, &report, false);
    let m = app.message().unwrap_or("").to_owned();
    assert!(m.contains("1 file skipped"), "{m}");
    assert!(!t.path().join("a.txt").exists());
    assert!(t.path().join("b.txt").exists());
    assert!(t.path().join("c.dat").exists());
}

/// Tags b.txt and c.txt, asks `*.dat` with the F4 preview and approves
/// b.txt.
fn preview_and_approve_the_first(root: &std::path::Path) -> App {
    for n in ["b.txt", "c.txt"] {
        fs::write(root.join(n), n).unwrap();
    }
    let mut app = App::new(logged(root));
    press(&mut app, "^tt");
    app.handle_key(Key::ctrl(KeyCode::Char('r')));
    press(&mut app, "*.dat");
    app.handle_key(Key::plain(KeyCode::F(4)));
    press(&mut app, "^");
    assert!(app.ask.is_some(), "the preview asks");
    press(&mut app, "y");
    app
}

/// The draft is carried over a refresh as the Browse Window does.
fn carry_over_a_refresh(app: &mut App, root: &std::path::Path) {
    let sub = logged(root);
    let r = app.tree().root();
    app.tree_mut().graft(r, sub);
    let g = app.tree.structure_generation();
    app.keep_drafts_fresh(true, false, g);
}

#[test]
fn a_rename_approved_earlier_is_checked_again_at_the_end() {
    let t = tempfile::tempdir().unwrap();
    let mut app = preview_and_approve_the_first(t.path());
    // The approved b.txt goes; a.txt takes its place in the list.
    fs::rename(t.path().join("b.txt"), t.path().join("a.txt")).unwrap();
    carry_over_a_refresh(&mut app, t.path());
    let fx = press(&mut app, "a");
    assert!(
        fx.iter().all(|e| !matches!(e, Effect::StartOp(_))),
        "nothing runs: {fx:?}"
    );
    assert_eq!(app.message(), Some(STALE_MSG));
    assert!(app.prompt().is_none());
    assert!(t.path().join("a.txt").exists());
    assert!(!t.path().join("b.dat").exists());
}

#[test]
fn a_changed_rename_not_yet_approved_is_skipped_with_a_note() {
    let t = tempfile::tempdir().unwrap();
    let mut app = preview_and_approve_the_first(t.path());
    fs::rename(t.path().join("c.txt"), t.path().join("c.bin")).unwrap();
    carry_over_a_refresh(&mut app, t.path());
    let fx = press(&mut app, "a");
    let req = fx
        .iter()
        .find_map(|e| match e {
            Effect::StartOp(r) => Some(r.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the rest runs: {fx:?} {:?}", app.message()));
    let mut tree = app.take_tree_for_job(&req);
    let report = run_request(&mut tree, &req, &CancelToken::default(), &mut |_| {});
    app.finish_job(tree, &report, false);
    let m = app.message().unwrap_or("").to_owned();
    assert!(m.contains("1 file skipped"), "{m}");
    assert!(t.path().join("b.dat").exists());
    assert!(t.path().join("c.bin").exists());
    assert!(!t.path().join("c.dat").exists());
}

#[test]
fn a_note_of_a_job_that_never_ran_is_not_shown_after_the_next_one() {
    let t = tempfile::tempdir().unwrap();
    let mut app = preview_and_approve_the_first(t.path());
    fs::rename(t.path().join("c.txt"), t.path().join("c.bin")).unwrap();
    carry_over_a_refresh(&mut app, t.path());
    let fx = press(&mut app, "a");
    // The front end refuses the job (it never starts).
    assert!(fx.iter().any(|e| matches!(e, Effect::StartOp(_))));
    // The refresh lost the tags: tag both again.
    app.handle_key(Key::ctrl(KeyCode::Char('t')));
    app.handle_key(Key::ctrl(KeyCode::Char('r')));
    app.handle_key(Key::plain(KeyCode::Esc));
    app.handle_key(Key::ctrl(KeyCode::Char('r')));
    let fx = press(&mut app, "*.dat^");
    let req = fx
        .iter()
        .find_map(|e| match e {
            Effect::StartOp(r) => Some(r.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("runs: {fx:?} {:?}", app.message()));
    let mut tree = app.take_tree_for_job(&req);
    let report = run_request(&mut tree, &req, &CancelToken::default(), &mut |_| {});
    app.finish_job(tree, &report, false);
    let m = app.message().unwrap_or("").to_owned();
    assert!(!m.contains("skipped"), "{m}");
    assert!(t.path().join("b.dat").exists() && t.path().join("c.dat").exists());
}
