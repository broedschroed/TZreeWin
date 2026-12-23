// SPDX-License-Identifier: GPL-3.0-or-later

//! A mount list that cannot be read (no `/proc`) is not an empty list:
//! every writing command is refused, the reading ones still run.

mod common;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use common::*;
use tzw_core::app::{run_request, OpRequest};
use tzw_core::compare::{ComparePlan, Criteria, Tolerance};
use tzw_core::mounts::Mounts;
use tzw_core::ops::{Conflict, DestLayout, OpKind, OpPlan};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree, MOUNTS_UNREADABLE};
use tzw_core::view::FileRef;

/// `root` read with the mount list `mounts`.
fn logged_with(root: &Path, mounts: Mounts) -> Tree {
    let mut tree = Tree::with_mounts(root.to_path_buf(), mounts);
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

/// A mount list that can be read while `ok` is set; it lists nothing.
fn switchable(ok: &Arc<AtomicBool>) -> Mounts {
    let ok = ok.clone();
    Mounts::fallible(Arc::new(move || {
        if ok.load(Ordering::SeqCst) {
            Ok(Vec::new())
        } else {
            Err(io::Error::from(io::ErrorKind::NotFound))
        }
    }))
}

fn src_dir(tree: &Tree) -> tzw_core::tree::DirId {
    *tree
        .children(tree.root())
        .iter()
        .find(|c| tree.dir_name(**c) == "src")
        .unwrap()
}

fn copy(tree: &Tree, root: &Path) -> OpRequest {
    let src = src_dir(tree);
    let idx = tree
        .files(src)
        .iter()
        .position(|f| f.name == "a.txt")
        .unwrap();
    OpRequest::Files(OpPlan {
        kind: OpKind::Copy,
        items: vec![FileRef { dir: src, idx }],
        dest: root.join("dst"),
        layout: DestLayout::Flat,
        conflict: Conflict::Ask,
    })
}

fn run(tree: &mut Tree, req: &OpRequest) -> tzw_core::ops::OpReport {
    run_request(tree, req, &CancelToken::default(), &mut |_| {})
}

#[test]
fn a_copy_is_refused_while_the_mount_list_cannot_be_read() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["src/a.txt", "dst/"]);
    let ok = Arc::new(AtomicBool::new(false));
    let mut tree = logged_with(t.path(), switchable(&ok));
    assert!(!tree.mounts().readable());
    let req = copy(&tree, t.path());
    let r = run(&mut tree, &req);
    assert!(r.refused && r.done == 0, "{:?}", r.failed);
    assert_eq!(r.failed[0].1.to_string(), MOUNTS_UNREADABLE);
    assert!(!t.path().join("dst/a.txt").exists());
}

#[test]
fn an_empty_mount_list_that_was_read_is_no_refusal() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["src/a.txt", "dst/"]);
    let ok = Arc::new(AtomicBool::new(true));
    let mut tree = logged_with(t.path(), switchable(&ok));
    assert!(tree.mounts().readable());
    let req = copy(&tree, t.path());
    let r = run(&mut tree, &req);
    assert_eq!((r.done, r.refused), (1, false), "{:?}", r.failed);
    assert!(t.path().join("dst/a.txt").exists());
}

#[test]
fn a_mount_list_that_stops_being_readable_refuses_the_next_command() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["src/a.txt", "dst/"]);
    let ok = Arc::new(AtomicBool::new(true));
    let mut tree = logged_with(t.path(), switchable(&ok));
    let req = copy(&tree, t.path());
    ok.store(false, Ordering::SeqCst);
    let r = run(&mut tree, &req);
    assert!(r.refused, "{:?}", r.failed);
    assert_eq!(r.failed[0].1.to_string(), MOUNTS_UNREADABLE);
    assert!(!t.path().join("dst/a.txt").exists());
}

#[test]
fn a_delete_is_refused_while_the_mount_list_cannot_be_read() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["src/a.txt"]);
    let ok = Arc::new(AtomicBool::new(false));
    let mut tree = logged_with(t.path(), switchable(&ok));
    let src = src_dir(&tree);
    let req = OpRequest::Files(OpPlan {
        kind: OpKind::Delete,
        items: vec![FileRef { dir: src, idx: 0 }],
        dest: PathBuf::new(),
        layout: DestLayout::Flat,
        conflict: Conflict::Ask,
    });
    let r = run(&mut tree, &req);
    assert!(r.refused, "{:?}", r.failed);
    assert!(t.path().join("src/a.txt").exists());
}

#[test]
fn a_compare_still_runs_while_the_mount_list_cannot_be_read() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["src/a.txt", "dst/a.txt"]);
    let ok = Arc::new(AtomicBool::new(false));
    let mut tree = logged_with(t.path(), switchable(&ok));
    let src = src_dir(&tree);
    let req = OpRequest::Compare(ComparePlan {
        first: vec![(FileRef { dir: src, idx: 0 }, PathBuf::from("a.txt"))],
        second_dir: t.path().join("dst"),
        branch: false,
        criteria: Criteria {
            unique: true,
            ..Criteria::default()
        },
        tol: Tolerance::default(),
    });
    assert!(!req.writes());
    let r = run(&mut tree, &req);
    assert!(!r.refused, "{:?}", r.failed);
}
