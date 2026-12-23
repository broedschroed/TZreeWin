// SPDX-License-Identifier: GPL-3.0-or-later

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, PermissionsExt};
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};

fn log(tree: &mut Tree, recursive: bool) {
    let root = tree.root();
    log_dir(
        tree,
        root,
        recursive,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
}

fn names(tree: &Tree, ids: &[DirId]) -> Vec<OsString> {
    ids.iter().map(|d| tree.dir_name(*d).to_owned()).collect()
}

fn file_names(tree: &Tree, d: DirId) -> Vec<OsString> {
    tree.files(d).iter().map(|f| f.name.clone()).collect()
}

#[test]
fn a_recursive_log_finds_dirs_and_files() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir_all(t.path().join("a/b")).unwrap();
    fs::write(t.path().join("r.txt"), b"12345").unwrap();
    fs::write(t.path().join("a/x.bin"), b"123").unwrap();
    fs::write(t.path().join("a/b/y"), b"").unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
    let mut last = 0;
    let root = tree.root();
    log_dir(
        &mut tree,
        root,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |n| last = n,
    )
    .unwrap();
    assert_eq!(last, 3);
    assert_eq!(tree.parent(root), None);
    let kids = tree.children(root).to_vec();
    assert_eq!(names(&tree, &kids), vec![OsString::from("a")]);
    let a = kids[0];
    assert_eq!(tree.parent(a), Some(root));
    assert_eq!(tree.path(a), t.path().join("a"));
    let bs = tree.children(a).to_vec();
    assert_eq!(names(&tree, &bs), vec![OsString::from("b")]);
    assert_eq!(tree.path(bs[0]), t.path().join("a/b"));
    assert_eq!(tree.files(root)[0].name, OsStr::new("r.txt"));
    assert_eq!(tree.files(root)[0].size, 5);
    assert_eq!(tree.files(a)[0].size, 3);
    assert_eq!(tree.files(bs[0])[0].size, 0);
    assert!(!tree.files(root)[0].tagged_on(0));
    assert!(tree.errors().is_empty());
}

#[test]
fn b_non_recursive_logs_one_level() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir_all(t.path().join("a")).unwrap();
    fs::write(t.path().join("r.txt"), b"1").unwrap();
    fs::write(t.path().join("a/x"), b"1").unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
    log(&mut tree, false);
    let root = tree.root();
    assert_eq!(tree.files(root).len(), 1);
    let kids = tree.children(root).to_vec();
    assert_eq!(kids.len(), 1);
    assert!(tree.files(kids[0]).is_empty());
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn c_non_utf8_name_is_logged() {
    let t = tempfile::tempdir().unwrap();
    let name = OsStr::from_bytes(b"\xff\xfe");
    fs::write(t.path().join(name), b"1").unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
    log(&mut tree, true);
    assert_eq!(file_names(&tree, tree.root()), vec![name.to_owned()]);
}

#[test]
fn d_symlink_loop_terminates() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("sub")).unwrap();
    symlink("..", t.path().join("sub/loop")).unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
    log(&mut tree, true);
    let sub = tree.children(tree.root())[0];
    assert!(tree.children(sub).is_empty());
}

#[test]
fn e_unreadable_dir_does_not_abort() {
    let t = tempfile::tempdir().unwrap();
    let locked = t.path().join("locked");
    fs::create_dir(&locked).unwrap();
    fs::write(t.path().join("ok.txt"), b"1").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read_dir(&locked).is_ok() {
        eprintln!("skipping: permission bits are ignored (running as root?)");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    let mut tree = Tree::new(t.path().to_path_buf());
    log(&mut tree, true);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    let root = tree.root();
    assert_eq!(file_names(&tree, root), vec![OsString::from("ok.txt")]);
    assert_eq!(tree.errors().len(), 1);
    assert_eq!(tree.errors()[0].0, locked);
}

#[test]
fn f_cancel_before_start_returns_immediately() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("a")).unwrap();
    fs::write(t.path().join("r"), b"1").unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
    let cancel = CancelToken::default();
    cancel.cancel();
    assert!(cancel.is_cancelled());
    let root = tree.root();
    log_dir(
        &mut tree,
        root,
        true,
        &LogOptions::default(),
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    assert!(tree.children(root).is_empty());
    assert!(tree.files(root).is_empty());
}

#[test]
fn relog_replaces_files() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("one"), b"1").unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
    log(&mut tree, false);
    fs::remove_file(t.path().join("one")).unwrap();
    fs::write(t.path().join("two"), b"1").unwrap();
    log(&mut tree, false);
    assert_eq!(file_names(&tree, tree.root()), vec![OsString::from("two")]);
}

#[test]
fn relog_clears_tags() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a"), b"1").unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
    log(&mut tree, false);
    let root = tree.root();
    tree.set_tag(root, 0, true);
    assert!(tree.files(root)[0].tagged_on(0));
    log(&mut tree, false);
    assert!(!tree.files(root)[0].tagged_on(0));
}

#[test]
fn generation_counts_every_mutable_access() {
    let t = tempfile::tempdir().unwrap();
    std::fs::write(t.path().join("a"), "a").unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
    let root = tree.root();
    let g0 = tree.generation();
    let _ = (tree.files(root), tree.children(root), tree.path(root));
    assert_eq!(tree.generation(), g0, "reads do not count");
    log_dir(
        &mut tree,
        root,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    let g1 = tree.generation();
    assert!(g1 > g0);
    tree.set_tag(root, 0, true);
    let g2 = tree.generation();
    assert!(g2 > g1);
    tree.add_child(root, std::ffi::OsStr::new("new"));
    let g3 = tree.generation();
    assert!(g3 > g2);
    let _ = tree.files_mut(root);
    assert!(tree.generation() > g3);
}

#[test]
fn tag_flips_bump_only_the_tag_generation() {
    use tzw_core::filter::Filter;
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a"), "a").unwrap();
    fs::write(t.path().join("b"), "b").unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
    let root = tree.root();
    log(&mut tree, true);
    let all = Filter::all();
    let tag_ops: [&dyn Fn(&mut Tree); 6] = [
        &|t| t.set_tag(root, 0, true),
        &|t| {
            t.tag_matching_in_dir(root, &all, true);
        },
        &|t| {
            t.tag_matching_all(&all, false);
        },
        &|t| {
            t.tag_above_below(root, 1, true, true);
        },
        &|t| {
            t.invert_tags_in_dir(root, &all);
        },
        &|t| {
            t.invert_tags_all(&all);
        },
    ];
    for op in tag_ops {
        let (g, s, tg) = (
            tree.generation(),
            tree.structure_generation(),
            tree.tag_generation(),
        );
        op(&mut tree);
        assert_eq!(
            tree.structure_generation(),
            s,
            "tags do not change structure"
        );
        assert!(tree.tag_generation() > tg);
        assert!(tree.generation() > g, "combined counter still moves");
    }
    let structural: [&dyn Fn(&mut Tree); 3] = [
        &|t| {
            t.files_mut(root);
        },
        &|t| {
            t.add_child(root, OsStr::new("new"));
        },
        &|t| log(t, false),
    ];
    for op in structural {
        let (g, s) = (tree.generation(), tree.structure_generation());
        op(&mut tree);
        assert!(tree.structure_generation() > s);
        assert!(tree.generation() > g);
    }
}
