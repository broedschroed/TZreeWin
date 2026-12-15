// SPDX-License-Identifier: GPL-3.0-or-later

//! The questions of Ctrl-D where one entry changed behind a draft that was
//! carried over a refresh (the generation fits, the names do not).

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
