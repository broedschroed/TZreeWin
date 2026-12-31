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
        target_names: Vec::new(),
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
        target_names: Vec::new(),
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

/// One request of every kind, made on `tree` (rooted at `root`, with
/// `src/a.txt`), each with whether it writes.
fn every_request(tree: &Tree, root: &Path) -> Vec<(&'static str, OpRequest, bool)> {
    use tzw_core::app::{ExtractPlan, ExtractPurpose, RenameSpec};
    use tzw_core::chmod::{ChmodPlan, ModeSpec, Target};
    use tzw_core::dirops::{DirAction, DirOp};
    use tzw_core::newdate::{DatePlan, DateSpec, Which};
    use tzw_core::refresh::RefreshPlan;
    use tzw_core::search_tagged::SearchScope;
    use tzw_core::viewer::{SearchKind, SearchSpec};
    let src = src_dir(tree);
    let file = FileRef { dir: src, idx: 0 };
    let files = |kind| {
        OpRequest::Files(OpPlan {
            kind,
            items: vec![file],
            dest: root.join("dst"),
            layout: DestLayout::Flat,
            conflict: Conflict::Ask,
            target_names: Vec::new(),
        })
    };
    let dir = |action| {
        OpRequest::Dir(DirOp {
            dir: src,
            name: "src".into(),
            ident: (0, 0),
            action,
        })
    };
    let target = Target {
        dir: src,
        name: Some("a.txt".into()),
        ident: None,
    };
    let extract = |purpose| {
        OpRequest::Extract(ExtractPlan {
            archive: root.join("pack.zip"),
            picks: Vec::new(),
            dest: root.join("dst"),
            conflict: Conflict::Ask,
            files: Some(0),
            purpose,
            max_bytes: None,
            same_name: Vec::new(),
        })
    };
    vec![
        ("copy", files(OpKind::Copy), true),
        ("move", files(OpKind::Move), true),
        ("delete", files(OpKind::Delete), true),
        (
            "rename",
            OpRequest::Rename {
                items: vec![file],
                spec: RenameSpec::Mask("b.txt".into()),
            },
            true,
        ),
        (
            "pack",
            OpRequest::Pack {
                items: vec![file],
                sources: vec![(root.join("src/a.txt"), "a.txt".into())],
                out: root.join("dst/p.zip"),
                format: tzw_archive::Format::Zip,
                overwrite: false,
            },
            true,
        ),
        (
            "make directory",
            dir(DirAction::Make(vec!["n".into()])),
            true,
        ),
        ("rename directory", dir(DirAction::Rename("n".into())), true),
        ("delete directory", dir(DirAction::Delete), true),
        ("prune", dir(DirAction::Prune { home: None }), true),
        (
            "graft",
            dir(DirAction::Graft {
                dest: root.join("dst"),
                home: None,
            }),
            true,
        ),
        (
            "mirror",
            dir(DirAction::Mirror {
                dest: root.join("dst"),
                below: Vec::new(),
                replace: Conflict::Ask,
            }),
            true,
        ),
        (
            "attributes",
            OpRequest::Chmod(ChmodPlan {
                targets: vec![target.clone()],
                spec: ModeSpec::Octal {
                    bits: 0o600,
                    full: true,
                },
                untag: false,
            }),
            true,
        ),
        (
            "date",
            OpRequest::Date(DatePlan {
                targets: vec![target],
                spec: DateSpec::Set {
                    date: None,
                    time: None,
                },
                which: Which::Written,
                untag: false,
            }),
            true,
        ),
        ("extract", extract(ExtractPurpose::Copy), true),
        ("view a member", extract(ExtractPurpose::View), false),
        ("open a member", extract(ExtractPurpose::Open), false),
        (
            "refresh",
            OpRequest::Refresh(RefreshPlan {
                branches: Vec::new(),
                levels: vec![src],
                files: Vec::new(),
            }),
            false,
        ),
        (
            "search",
            OpRequest::Search {
                items: vec![file],
                spec: SearchSpec::parse("x", SearchKind::Text, false).unwrap(),
                scope: SearchScope::All,
            },
            false,
        ),
        (
            "compare",
            OpRequest::Compare(ComparePlan {
                first: Vec::new(),
                second_dir: root.join("dst"),
                branch: false,
                criteria: Criteria::default(),
                tol: Tolerance::default(),
            }),
            false,
        ),
        (
            "compare content",
            OpRequest::CompareFilter(tzw_core::app::ContentPlan { files: Vec::new() }),
            false,
        ),
    ]
}

#[test]
fn every_writing_request_is_refused_while_the_mount_list_cannot_be_read() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["src/a.txt", "dst/"]);
    let before = fs_snapshot(t.path());
    let ok = Arc::new(AtomicBool::new(false));
    let mut tree = logged_with(t.path(), switchable(&ok));
    for (what, req, writes) in every_request(&tree, t.path()) {
        assert_eq!(req.writes(), writes, "{what}");
        if !writes {
            continue;
        }
        let r = run(&mut tree, &req);
        assert!(r.refused && r.done == 0, "{what}: {:?}", r.failed);
        assert_eq!(r.failed[0].1.to_string(), MOUNTS_UNREADABLE, "{what}");
        assert_eq!(fs_snapshot(t.path()), before, "{what} changed the disk");
    }
}

/// Every path below `root` (sorted) with its content (empty for a directory).
fn fs_snapshot(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                out.push((p.clone(), Vec::new()));
                stack.push(p);
            } else {
                out.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn a_private_copy_for_v_still_runs_while_the_mount_list_cannot_be_read() {
    use tzw_archive::Pick;
    use tzw_core::app::{ExtractPlan, ExtractPurpose};
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["m.txt", "private/"]);
    let zip = t.path().join("pack.zip");
    let pairs = [(t.path().join("m.txt"), PathBuf::from("m.txt"))];
    tzw_archive::create(
        tzw_archive::Format::Zip,
        &zip,
        &pairs,
        &tzw_archive::NoCancel,
    )
    .unwrap();
    let ok = Arc::new(AtomicBool::new(false));
    let mut tree = logged_with(t.path(), switchable(&ok));
    for purpose in [ExtractPurpose::View, ExtractPurpose::Open] {
        let dest = t.path().join("private").join(format!("{purpose:?}"));
        let req = OpRequest::Extract(ExtractPlan {
            archive: zip.clone(),
            picks: vec![Pick {
                member: "m.txt".into(),
                target: "m.txt".into(),
            }],
            dest: dest.clone(),
            conflict: Conflict::Ask,
            files: Some(1),
            purpose,
            max_bytes: Some(1 << 20),
            same_name: Vec::new(),
        });
        let r = run(&mut tree, &req);
        assert!(!r.refused && r.done == 1, "{purpose:?}: {:?}", r.failed);
        assert_eq!(
            std::fs::read(dest.join("m.txt")).unwrap(),
            std::fs::read(t.path().join("m.txt")).unwrap()
        );
    }
}
