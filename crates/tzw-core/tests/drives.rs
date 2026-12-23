// SPDX-License-Identifier: GPL-3.0-or-later

//! Several drives in one tree, and mount points as boundaries between
//! them. Everything happens in temporary directories; mounts are given as
//! a list, nothing is really mounted.

mod common;

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::make;
use tzw_core::mounts::Mounts;
use tzw_core::tree::{log_dir, relog_level, CancelToken, DirId, LogOptions, Tree};
use tzw_core::view::{collect_files, Sort, SortKey, WindowKind};

fn tmp() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    (t, base)
}

fn log(tree: &mut Tree, d: DirId, recursive: bool) {
    log_dir(
        tree,
        d,
        recursive,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
}

fn child(tree: &Tree, d: DirId, name: &str) -> DirId {
    *tree
        .children(d)
        .iter()
        .find(|c| tree.dir_name(**c) == name)
        .unwrap_or_else(|| panic!("no {name}"))
}

fn dir(tree: &Tree, top: DirId, rel: &str) -> DirId {
    rel.split('/')
        .filter(|p| !p.is_empty())
        .fold(top, |d, p| child(tree, d, p))
}

fn none() -> Mounts {
    Mounts::fixed(Vec::new())
}

fn files(tree: &Tree, kind: WindowKind, cur: DirId) -> Vec<String> {
    let sort = Sort {
        key: SortKey::Name,
        ascending: true,
    };
    let all = tzw_core::filter::Filter::all();
    collect_files(tree, kind, cur, &all, false, sort)
        .into_iter()
        .map(|r| tree.files(r.dir)[r.idx].name.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn two_drives_keep_their_own_paths_and_lists() {
    let (_t, base) = tmp();
    make(&base, &["a/x/1", "a/2", "b/y/3"]);
    let mut tree = Tree::with_mounts(base.join("a"), none());
    let a = tree.root();
    log(&mut tree, a, true);
    let b = tree.add_drive(base.join("b"));
    log(&mut tree, b, true);
    assert_eq!(tree.drives(), &[a, b]);
    assert_eq!(tree.root(), a, "the new drive is not current by itself");
    assert_eq!(tree.path(dir(&tree, b, "y")), base.join("b/y"));
    assert!(tree.is_attached(dir(&tree, b, "y")));
    assert_eq!(tree.find_dir(&base.join("b/y")), Some(dir(&tree, b, "y")));
    assert_eq!(tree.drive_of(dir(&tree, b, "y")), Some(b));
    assert_eq!(tree.attached_dirs().len(), 4);
    assert_eq!(tree.visible_dirs(), vec![a, dir(&tree, a, "x")]);
    assert_eq!(files(&tree, WindowKind::Showall, a), vec!["1", "2"]);
    assert_eq!(files(&tree, WindowKind::Showall, b), vec!["3"]);
    assert_eq!(files(&tree, WindowKind::Global, a), vec!["1", "2", "3"]);
    assert!(tree.set_current_drive(b));
    assert_eq!(tree.root(), b);
    assert_eq!(tree.visible_dirs(), vec![b, dir(&tree, b, "y")]);
}

#[test]
fn a_drive_around_others_takes_them_in_with_tags_and_logged_state() {
    let (_t, base) = tmp();
    make(&base, &["p/a/x/1", "p/q/b/2", "p/3"]);
    let mut tree = Tree::with_mounts(base.join("p/a"), none());
    let a = tree.root();
    log(&mut tree, a, true);
    let b = tree.add_drive(base.join("p/q/b"));
    log(&mut tree, b, false);
    let x = dir(&tree, a, "x");
    tree.set_tag(x, 0, true);
    assert!(tree.set_current_drive(b));
    let p = tree.add_drive(base.join("p"));
    assert_eq!(tree.drives(), &[p], "both were taken in");
    assert_eq!(tree.root(), p, "the current drive went with them");
    assert_eq!(tree.parent(a), Some(p));
    let q = dir(&tree, p, "q");
    assert_eq!(tree.parent(b), Some(q));
    assert!(!tree.is_logged(q), "nothing read on the way");
    assert!(tree.is_logged(x) && tree.is_tagged(&tree.files(x)[0]));
    assert_eq!(tree.path(x), base.join("p/a/x"));
    // Logging the new top one level keeps what is below it.
    relog_level(&mut tree, p);
    assert_eq!(dir(&tree, p, "a"), a);
    assert_eq!(dir(&tree, p, "q/b"), b);
    assert!(tree.is_tagged(&tree.files(x)[0]));
    assert_eq!(tree.files(p).len(), 1);
}

#[test]
fn raising_a_root_over_another_drive_takes_it_in() {
    let (_t, base) = tmp();
    make(&base, &["p/a/1", "p/b/2"]);
    let mut tree = Tree::with_mounts(base.join("p/a"), none());
    let a = tree.root();
    log(&mut tree, a, true);
    let b = tree.add_drive(base.join("p/b"));
    log(&mut tree, b, true);
    tree.set_tag(b, 0, true);
    assert!(tree.raise_takes_drive(a));
    assert_eq!(
        tree.raise_drive(a, false),
        None,
        "refused without absorbing"
    );
    assert_eq!(tree.drives().len(), 2);
    assert!(tree.raise_root());
    let p = tree.root();
    assert_eq!(tree.drives(), &[p]);
    assert_eq!(dir(&tree, p, "a"), a);
    assert_eq!(dir(&tree, p, "b"), b);
    assert!(tree.is_tagged(&tree.files(b)[0]));
}

#[test]
fn a_released_drive_leaves_the_tree_but_the_last_one_stays() {
    let (_t, base) = tmp();
    make(&base, &["a/1", "b/y/2"]);
    let mut tree = Tree::with_mounts(base.join("a"), none());
    let a = tree.root();
    log(&mut tree, a, true);
    let b = tree.add_drive(base.join("b"));
    log(&mut tree, b, true);
    let y = dir(&tree, b, "y");
    tree.set_current_drive(b);
    assert!(tree.release_drive(b));
    assert_eq!(tree.drives(), &[a]);
    assert_eq!(tree.root(), a);
    assert!(!tree.is_attached(y));
    assert!(tree.files(y).is_empty());
    assert_eq!(tree.nearest_attached(y), a);
    assert_eq!(tree.find_dir(&base.join("b/y")), None);
    assert!(!tree.release_drive(a), "the last drive stays");
}

#[test]
fn drive_for_finds_the_drive_of_a_path() {
    let (_t, base) = tmp();
    make(&base, &["a/x/y/", "b/"]);
    let mut tree = Tree::with_mounts(base.join("a"), none());
    let a = tree.root();
    let b = tree.add_drive(base.join("b"));
    assert_eq!(
        tree.drive_for(&base.join("a/x/y")),
        Some((a, PathBuf::from("x/y")))
    );
    assert_eq!(tree.drive_for(&base.join("b")), Some((b, PathBuf::new())));
    assert_eq!(tree.drive_for(&base), None);
}

#[test]
fn a_mount_point_is_a_door_whose_content_is_never_read() {
    let (_t, base) = tmp();
    make(&base, &["r/m/inner/1", "r/m/2", "r/plain/3"]);
    let mounts = Mounts::fixed(vec![base.join("r/m")]);
    let mut tree = Tree::with_mounts(base.join("r"), mounts);
    let r = tree.root();
    log(&mut tree, r, true);
    let m = dir(&tree, r, "m");
    assert!(tree.is_door(m));
    assert!(!tree.is_logged(m));
    assert!(tree.children(m).is_empty() && tree.files(m).is_empty());
    log(&mut tree, m, false);
    assert!(!tree.is_logged(m), "not even when asked directly");
    assert!(tree.is_logged(dir(&tree, r, "plain")));
    assert_eq!(files(&tree, WindowKind::Global, r), vec!["3"]);
    // Its own drive reads it; the boundary keeps the drives apart.
    assert_eq!(tree.drive_for(&base.join("r/m/inner")), None);
    let d = tree.add_drive(base.join("r/m"));
    assert_eq!(tree.drives(), &[r, d]);
    log(&mut tree, d, true);
    assert!(!tree.is_door(d));
    assert_eq!(files(&tree, WindowKind::Showall, d), vec!["1", "2"]);
    assert_eq!(
        tree.raise_drive(d, true),
        None,
        "no root is raised over a mount"
    );
}

#[test]
fn a_drive_beyond_a_mount_point_is_not_taken_in() {
    let (_t, base) = tmp();
    make(&base, &["r/m/x/1", "r/2"]);
    let mounts = Mounts::fixed(vec![base.join("r/m")]);
    let mut tree = Tree::with_mounts(base.join("r/m/x"), mounts);
    let x = tree.root();
    log(&mut tree, x, true);
    // Raised up to the mount point, not above it.
    assert!(tree.raise_root());
    let m = tree.root();
    assert_eq!(tree.path(m), base.join("r/m"));
    assert!(!tree.raise_root());
    let r = tree.add_drive(base.join("r"));
    log(&mut tree, r, true);
    assert_eq!(tree.drives(), &[m, r]);
    assert!(tree.is_door(dir(&tree, r, "m")));
}

#[test]
fn mounts_appearing_and_vanishing_never_put_a_directory_in_two_drives() {
    let (_t, base) = tmp();
    make(&base, &["r/m/x/1", "r/2"]);
    let list = Arc::new(Mutex::new(vec![base.join("r/m")]));
    let l2 = list.clone();
    let mounts = Mounts::from_source(Arc::new(move || l2.lock().unwrap().clone()));
    let mut tree = Tree::with_mounts(base.join("r"), mounts);
    let r = tree.root();
    log(&mut tree, r, true);
    let x = tree.add_drive(base.join("r/m/x"));
    log(&mut tree, x, true);
    tree.set_tag(x, 0, true);
    tree.set_current_drive(x);
    // The mount goes: what was read below it was another filesystem, so
    // the drive goes with its tags and the one around it stays.
    list.lock().unwrap().clear();
    let change = tree.reload_mounts();
    assert_eq!(change.changed, vec![base.join("r/m")]);
    assert_eq!(change.dropped, vec![base.join("r/m/x")]);
    assert_eq!(change.untagged, 1);
    assert!(change.message().unwrap().contains("1 tagged file untagged"));
    assert_eq!(tree.drives(), &[r]);
    assert_eq!(tree.root(), r);
    assert!(!tree.is_attached(x));
    // It comes back: what was read below it is dropped there.
    let m = dir(&tree, r, "m");
    log(&mut tree, m, true);
    assert!(!tree.files(dir(&tree, r, "m/x")).is_empty());
    list.lock().unwrap().push(base.join("r/m"));
    assert!(!tree.reload_mounts().is_empty());
    assert!(tree.is_door(m));
    assert!(!tree.is_logged(m) && tree.children(m).is_empty());
    assert!(tree.take_mount_note().is_some());
    assert!(tree.take_mount_note().is_none());
}

type Ids = Arc<Mutex<Vec<(PathBuf, String)>>>;

fn identified(list: Vec<(PathBuf, &str)>) -> (Ids, Mounts) {
    let ids: Ids = Arc::new(Mutex::new(
        list.into_iter().map(|(p, i)| (p, i.to_string())).collect(),
    ));
    let l2 = ids.clone();
    (
        ids,
        Mounts::identified(Arc::new(move || l2.lock().unwrap().clone())),
    )
}

#[test]
fn another_filesystem_at_the_same_mount_point_drops_its_drive() {
    let (_t, base) = tmp();
    make(&base, &["r/m/IMG_0001.JPG", "r/k/1"]);
    let (ids, mounts) = identified(vec![(base.join("r/m"), "50 0:60")]);
    let mut tree = Tree::with_mounts(base.join("r"), mounts);
    let r = tree.root();
    log(&mut tree, r, true);
    let m = tree.add_drive(base.join("r/m"));
    log(&mut tree, m, true);
    tree.set_tag(m, 0, true);
    tree.set_current_drive(m);
    assert!(tree.reload_mounts().is_empty());
    // Something else is mounted there now: same path, other mount.
    ids.lock().unwrap()[0].1 = "51 0:61".into();
    let change = tree.reload_mounts();
    assert_eq!(change.changed, vec![base.join("r/m")]);
    assert_eq!(change.untagged, 1);
    assert_eq!(tree.drives(), &[r]);
    assert_eq!(tree.root(), r);
    assert!(!tree.is_attached(m));
    // The drive around it never read the door.
    assert!(tree.is_door(dir(&tree, r, "m")));
    assert_eq!(tree.files(dir(&tree, r, "k")).len(), 1);
}

#[test]
fn a_mount_above_the_only_drive_empties_it_but_keeps_it() {
    let (_t, base) = tmp();
    make(&base, &["r/k/IMG_0001.JPG", "r/2"]);
    let (ids, mounts) = identified(vec![(PathBuf::from("/"), "1 8:1")]);
    let mut tree = Tree::with_mounts(base.join("r"), mounts);
    let r = tree.root();
    log(&mut tree, r, true);
    let k = dir(&tree, r, "k");
    tree.set_tag(k, 0, true);
    ids.lock().unwrap().push((base.clone(), "70 0:80".into()));
    let change = tree.reload_mounts();
    assert_eq!(change.dropped, vec![base.join("r")]);
    assert_eq!(change.untagged, 1);
    assert_eq!(tree.drives(), &[r]);
    assert!(!tree.is_logged(r));
    assert!(tree.children(r).is_empty() && tree.files(r).is_empty());
}

#[test]
fn a_mount_above_one_of_several_drives_releases_that_drive() {
    let (_t, base) = tmp();
    make(&base, &["a/1", "b/c/2"]);
    let (ids, mounts) = identified(vec![(PathBuf::from("/"), "1 8:1")]);
    let mut tree = Tree::with_mounts(base.join("a"), mounts);
    let a = tree.root();
    log(&mut tree, a, true);
    let c = tree.add_drive(base.join("b/c"));
    log(&mut tree, c, true);
    tree.set_current_drive(c);
    ids.lock().unwrap().push((base.join("b"), "71 0:81".into()));
    let change = tree.reload_mounts();
    assert_eq!(change.dropped, vec![base.join("b/c")]);
    assert_eq!(tree.drives(), &[a]);
    assert_eq!(tree.root(), a);
    assert_eq!(tree.files(a).len(), 1);
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn a_drive_path_can_hold_non_utf8_names() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let (_t, base) = tmp();
    let odd = base.join(OsStr::from_bytes(b"d\xffx"));
    fs::create_dir_all(odd.join("sub")).unwrap();
    fs::write(odd.join("sub").join(OsStr::from_bytes(b"f\xfe")), b"").unwrap();
    let mut tree = Tree::with_mounts(base.join("other"), none());
    fs::create_dir_all(base.join("other")).unwrap();
    let d = tree.add_drive(odd.clone());
    log(&mut tree, d, true);
    assert_eq!(tree.path(dir_os(&tree, d, b"sub")), odd.join("sub"));
    assert_eq!(tree.drive_for(&odd.join("sub")).map(|x| x.0), Some(d));
}

fn dir_os(tree: &Tree, d: DirId, name: &[u8]) -> DirId {
    use std::os::unix::ffi::OsStrExt;
    *tree
        .children(d)
        .iter()
        .find(|c| tree.dir_name(**c).as_bytes() == name)
        .unwrap()
}

#[test]
fn mirror_does_not_copy_across_a_mount_point() {
    use tzw_core::dirops::{self, ident_at, DirAction, DirOp};
    use tzw_core::ops::Conflict;
    let (_t, base) = tmp();
    make(&base, &["r/s/m/inner", "r/s/k", "out/"]);
    let mounts = Mounts::fixed(vec![base.join("r/s/m")]);
    let mut tree = Tree::with_mounts(base.join("r"), mounts);
    let r = tree.root();
    log(&mut tree, r, true);
    let s = child(&tree, r, "s");
    let op = DirOp {
        dir: s,
        name: "s".into(),
        ident: ident_at(&base.join("r/s")).unwrap(),
        action: DirAction::Mirror {
            dest: base.join("out"),
            below: vec!["s".into()],
            replace: Conflict::Newer,
        },
    };
    dirops::run(&mut tree, &op, &CancelToken::default(), &mut |_| {});
    assert!(base.join("out/s/k").exists());
    assert!(!base.join("out/s/m/inner").exists());
    // Graft and prune of the branch are refused before anything is done.
    for action in [
        DirAction::Prune { home: None },
        DirAction::Graft {
            dest: base.join("out"),
            home: None,
        },
    ] {
        let op = DirOp {
            action,
            ..op.clone()
        };
        let report = dirops::run(&mut tree, &op, &CancelToken::default(), &mut |_| {});
        assert_eq!(report.done, 0);
        assert!(report.failed[0].1.to_string().contains("mount point"));
        assert!(base.join("r/s/k").exists() && base.join("r/s/m/inner").exists());
    }
}

#[test]
fn a_directory_holding_a_mount_point_is_not_renamed() {
    use tzw_core::dirops::{self, ident_at, DirAction, DirOp};
    let (_t, base) = tmp();
    make(&base, &["r/s/m/inner", "r/s/k"]);
    let mounts = Mounts::fixed(vec![base.join("r/s/m")]);
    let mut tree = Tree::with_mounts(base.join("r"), mounts);
    let r = tree.root();
    log(&mut tree, r, true);
    let s = child(&tree, r, "s");
    let op = DirOp {
        dir: s,
        name: "s".into(),
        ident: ident_at(&base.join("r/s")).unwrap(),
        action: DirAction::Rename("t".into()),
    };
    let report = dirops::run(&mut tree, &op, &CancelToken::default(), &mut |_| {});
    assert_eq!(report.done, 0);
    assert!(report.failed[0].1.to_string().contains("mount point"));
    assert!(base.join("r/s/m/inner").exists());
}

/// A network drive is never resolved on the disk (a dead server would
/// block): its paths are taken as they are. Here the share does not even
/// exist, which a resolving lookup could not get past.
#[test]
fn a_network_drive_is_found_without_touching_the_disk() {
    let (_t, base) = tmp();
    let gvfs = base.join("gvfs");
    let share = gvfs.join("smb-share:server=s,share=d");
    let mounts = Mounts::identified(Arc::new({
        let gvfs = gvfs.clone();
        move || vec![(gvfs.clone(), "50 0:60 / fuse.gvfsd-fuse".to_string())]
    }));
    fs::create_dir(base.join("a")).unwrap();
    let mut tree = Tree::with_mounts(base.join("a"), mounts);
    let top = tree.add_drive(share.clone());
    let (t, rel) = tree.drive_for(&share.join("x/y")).expect("found");
    assert_eq!(t, top);
    assert_eq!(rel, PathBuf::from("x/y"));
    // A mount change elsewhere keeps it.
    assert!(tree.reload_mounts().is_empty());
    assert_eq!(tree.drives().len(), 2);
}

/// The share directly below the GVfs mount is a drive of its own: logging
/// the GVfs directory shows it as a door and never reads it.
#[test]
fn a_share_is_a_door_in_the_gvfs_directory() {
    let (_t, base) = tmp();
    let gvfs = base.join("gvfs");
    make(&gvfs, &["smb-share:server=s,share=d/secret.txt"]);
    let mounts = Mounts::identified(Arc::new({
        let gvfs = gvfs.clone();
        move || vec![(gvfs.clone(), "50 0:60 / fuse.gvfsd-fuse".to_string())]
    }));
    let mut tree = Tree::with_mounts(gvfs.clone(), mounts);
    let root = tree.root();
    log(&mut tree, root, true);
    let share = child(&tree, root, "smb-share:server=s,share=d");
    assert!(tree.is_door(share));
    assert!(!tree.is_logged(share));
    assert!(tree.files(share).is_empty());
}
