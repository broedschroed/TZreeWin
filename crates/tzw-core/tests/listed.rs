// SPDX-License-Identifier: GPL-3.0-or-later

//! Delete, Move, Copy and Rename act only on what was listed: they reach a
//! file without following a link that was not there when it was logged,
//! and Delete, Move and Rename refuse a file that was replaced or rewritten
//! since.

mod common;

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::{Path, PathBuf};

use common::{act, app_on, press};
use tzw_core::chmod::Target;
use tzw_core::newdate::{self, parse_input, DatePlan, Mode, Which};
use tzw_core::ops::{run, run_with, Conflict, DestLayout, Loc, OpEnv, OpKind, OpPlan, OpReport};
use tzw_core::rename::{rename_numbered, rename_tagged_with};
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};
use tzw_core::view::FileRef;

const CHANGED: &str = "changed since it was logged";

fn logged(root: &Path) -> Tree {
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

fn dir(tree: &Tree, rel: &str) -> DirId {
    let mut cur = tree.root();
    for part in Path::new(rel).iter() {
        cur = *tree
            .children(cur)
            .iter()
            .find(|c| tree.dir_name(**c) == part)
            .unwrap_or_else(|| panic!("no dir {rel}"));
    }
    cur
}

fn fref(tree: &Tree, rel_dir: &str, name: &str) -> FileRef {
    let d = dir(tree, rel_dir);
    let idx = tree
        .files(d)
        .iter()
        .position(|f| f.name == OsStr::new(name))
        .unwrap_or_else(|| panic!("no file {name}"));
    FileRef { dir: d, idx }
}

fn tag(tree: &mut Tree, rel_dir: &str, name: &str) -> FileRef {
    let r = fref(tree, rel_dir, name);
    tree.files_mut(r.dir)[r.idx].set_tagged_on(0, true);
    r
}

fn is_tagged(tree: &Tree, rel_dir: &str, name: &str) -> bool {
    let r = fref(tree, rel_dir, name);
    tree.files(r.dir)[r.idx].tagged_on(0)
}

fn plan(kind: OpKind, items: Vec<FileRef>, dest: &Path) -> OpPlan {
    OpPlan {
        kind,
        items,
        dest: dest.to_path_buf(),
        layout: DestLayout::Flat,
        conflict: Conflict::Ask,
        target_names: Vec::new(),
    }
}

fn go(tree: &mut Tree, p: &OpPlan) -> OpReport {
    run(tree, p, &CancelToken::default(), &mut |_| {})
}

fn failed_with(report: &OpReport, what: &str) {
    assert_eq!(report.done, 0, "{:?}", report.failed);
    assert_eq!(report.failed.len(), 1, "{:?}", report.failed);
    let msg = report.failed[0].1.to_string();
    assert!(msg.contains(what), "{msg}");
}

/// `tree/sub/f.txt` (logged), `other/f.txt` outside the tree, `dst/`.
struct Swap {
    _t: tempfile::TempDir,
    tree_dir: PathBuf,
    other: PathBuf,
    dst: PathBuf,
}

fn swap_fixture() -> (Swap, Tree) {
    let t = tempfile::tempdir().unwrap();
    let tree_dir = t.path().join("tree");
    let other = t.path().join("other");
    let dst = t.path().join("dst");
    for d in [tree_dir.join("sub"), other.clone(), dst.clone()] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(tree_dir.join("sub/f.txt"), "listed").unwrap();
    fs::write(other.join("f.txt"), "outside").unwrap();
    let tree = logged(&tree_dir);
    (
        Swap {
            _t: t,
            tree_dir,
            other,
            dst,
        },
        tree,
    )
}

impl Swap {
    /// Replaces `tree/sub` by a link to `other`.
    fn swap(&self) {
        fs::rename(self.tree_dir.join("sub"), self.tree_dir.join("sub.old")).unwrap();
        symlink(&self.other, self.tree_dir.join("sub")).unwrap();
    }
}

#[test]
fn delete_never_reaches_through_a_directory_swapped_for_a_link() {
    let (s, mut tree) = swap_fixture();
    let items = vec![tag(&mut tree, "sub", "f.txt")];
    s.swap();
    let r = go(&mut tree, &plan(OpKind::Delete, items, Path::new("")));
    failed_with(&r, CHANGED);
    assert_eq!(
        fs::read_to_string(s.other.join("f.txt")).unwrap(),
        "outside"
    );
    assert!(s.tree_dir.join("sub.old/f.txt").exists());
    assert!(is_tagged(&tree, "sub", "f.txt"));
}

#[test]
fn move_and_copy_never_reach_through_a_directory_swapped_for_a_link() {
    for kind in [OpKind::Move, OpKind::Copy] {
        let (s, mut tree) = swap_fixture();
        let items = vec![tag(&mut tree, "sub", "f.txt")];
        s.swap();
        let r = go(&mut tree, &plan(kind, items, &s.dst));
        failed_with(&r, CHANGED);
        assert_eq!(
            fs::read_to_string(s.other.join("f.txt")).unwrap(),
            "outside"
        );
        assert!(!s.dst.join("f.txt").exists(), "{kind:?}");
        assert!(is_tagged(&tree, "sub", "f.txt"));
    }
}

#[test]
fn rename_never_reaches_through_a_directory_swapped_for_a_link() {
    let (s, mut tree) = swap_fixture();
    let items = vec![fref(&tree, "sub", "f.txt")];
    s.swap();
    let r = rename_tagged_with(
        &mut tree,
        &items,
        |_| "g.txt".into(),
        &CancelToken::default(),
        &OpEnv::default(),
    );
    failed_with(&r, CHANGED);
    assert!(s.other.join("f.txt").exists());
    assert!(!s.other.join("g.txt").exists());
}

#[test]
fn a_destination_subdirectory_that_is_a_link_is_not_followed() {
    // Alt-Copy "Relative": tree/sub/f.txt goes to dst/sub/f.txt; dst/sub
    // is a link to `other` (made by someone else).
    let (s, mut tree) = swap_fixture();
    fs::remove_file(s.other.join("f.txt")).unwrap();
    symlink(&s.other, s.dst.join("sub")).unwrap();
    let items = vec![tag(&mut tree, "sub", "f.txt")];
    let root = tree.root();
    let mut p = plan(OpKind::Copy, items, &s.dst);
    p.layout = DestLayout::KeepRelative(root);
    let r = go(&mut tree, &p);
    assert_eq!(r.done, 0);
    assert_eq!(r.failed.len(), 1, "{:?}", r.failed);
    assert!(fs::read_dir(&s.other).unwrap().next().is_none());
}

#[test]
fn a_destination_chosen_through_a_link_is_followed() {
    let (s, mut tree) = swap_fixture();
    let link = s.tree_dir.parent().unwrap().join("to-dst");
    symlink(&s.dst, &link).unwrap();
    let items = vec![tag(&mut tree, "sub", "f.txt")];
    let r = go(&mut tree, &plan(OpKind::Move, items, &link));
    assert_eq!(r.done, 1, "{:?}", r.failed);
    assert_eq!(fs::read_to_string(s.dst.join("f.txt")).unwrap(), "listed");
}

/// `root/a.txt`, `root/b.txt` logged, then `a.txt` replaced as an editor
/// saves (write a new file, rename it over the old one).
fn replaced() -> (tempfile::TempDir, Tree) {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.txt"), "old").unwrap();
    fs::write(t.path().join("b.txt"), "b").unwrap();
    let tree = logged(t.path());
    fs::write(t.path().join(".a.new"), "new!").unwrap();
    fs::rename(t.path().join(".a.new"), t.path().join("a.txt")).unwrap();
    (t, tree)
}

#[test]
fn a_replaced_file_is_neither_deleted_nor_moved_nor_renamed() {
    let (t, mut tree) = replaced();
    let items = vec![tag(&mut tree, "", "a.txt")];
    let r = go(
        &mut tree,
        &plan(OpKind::Delete, items.clone(), Path::new("")),
    );
    failed_with(&r, CHANGED);
    assert!(r.failed[0].1.to_string().contains("F3"));
    assert_eq!(fs::read_to_string(t.path().join("a.txt")).unwrap(), "new!");
    assert!(is_tagged(&tree, "", "a.txt"));

    let dst = tempfile::tempdir().unwrap();
    let r = go(&mut tree, &plan(OpKind::Move, items.clone(), dst.path()));
    failed_with(&r, CHANGED);
    assert!(t.path().join("a.txt").exists());
    assert!(!dst.path().join("a.txt").exists());

    let r = rename_tagged_with(
        &mut tree,
        &items,
        |_| "c.txt".into(),
        &CancelToken::default(),
        &OpEnv::default(),
    );
    failed_with(&r, CHANGED);
    assert!(t.path().join("a.txt").exists());
}

#[test]
fn a_rewritten_file_is_not_deleted() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("a.txt");
    fs::write(&a, "old").unwrap();
    let mut tree = logged(t.path());
    let items = vec![tag(&mut tree, "", "a.txt")];
    // Same file (inode), new contents.
    fs::write(&a, "rewritten").unwrap();
    let r = go(&mut tree, &plan(OpKind::Delete, items, Path::new("")));
    failed_with(&r, CHANGED);
    assert!(a.exists());
}

#[test]
fn copy_takes_a_rewritten_file_as_it_is_now() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("a.txt");
    fs::write(&a, "old").unwrap();
    let mut tree = logged(t.path());
    let items = vec![tag(&mut tree, "", "a.txt")];
    fs::write(&a, "rewritten").unwrap();
    let dst = tempfile::tempdir().unwrap();
    let r = go(&mut tree, &plan(OpKind::Copy, items, dst.path()));
    assert_eq!(r.done, 1, "{:?}", r.failed);
    assert_eq!(
        fs::read_to_string(dst.path().join("a.txt")).unwrap(),
        "rewritten"
    );
}

#[test]
fn unchanged_files_next_to_a_changed_one_are_still_handled() {
    let (t, mut tree) = replaced();
    let items = vec![tag(&mut tree, "", "a.txt"), tag(&mut tree, "", "b.txt")];
    let r = go(&mut tree, &plan(OpKind::Delete, items, Path::new("")));
    assert_eq!(r.done, 1);
    assert_eq!(r.failed.len(), 1);
    assert!(!t.path().join("b.txt").exists());
    assert!(t.path().join("a.txt").exists());
}

#[test]
fn a_tree_whose_root_is_a_link_still_works() {
    let t = tempfile::tempdir().unwrap();
    let real = t.path().join("real");
    fs::create_dir_all(real.join("sub")).unwrap();
    for n in ["a.txt", "b.txt", "c.txt"] {
        fs::write(real.join("sub").join(n), n).unwrap();
    }
    let link = t.path().join("link");
    symlink(&real, &link).unwrap();
    let mut tree = logged(&link);
    let dst = t.path().join("dst");
    let del = vec![tag(&mut tree, "sub", "a.txt")];
    assert_eq!(
        go(&mut tree, &plan(OpKind::Delete, del, Path::new(""))).done,
        1
    );
    let mv = vec![tag(&mut tree, "sub", "b.txt")];
    assert_eq!(go(&mut tree, &plan(OpKind::Move, mv, &dst)).done, 1);
    let ren = vec![fref(&tree, "sub", "c.txt")];
    let r = rename_tagged_with(
        &mut tree,
        &ren,
        |_| "d.txt".into(),
        &CancelToken::default(),
        &OpEnv::default(),
    );
    assert_eq!(r.done, 1, "{:?}", r.failed);
    assert!(!real.join("sub/a.txt").exists());
    assert!(dst.join("b.txt").exists());
    assert!(real.join("sub/d.txt").exists());
}

#[test]
fn a_file_that_is_a_link_is_handled_as_the_link() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("target.txt"), "t").unwrap();
    symlink("target.txt", t.path().join("l")).unwrap();
    let mut tree = logged(t.path());
    let dst = tempfile::tempdir().unwrap();
    let items = vec![tag(&mut tree, "", "l")];
    let r = go(&mut tree, &plan(OpKind::Move, items, dst.path()));
    assert_eq!(r.done, 1, "{:?}", r.failed);
    assert!(fs::symlink_metadata(dst.path().join("l"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(t.path().join("target.txt").exists());
}

fn upper(n: &OsStr) -> std::ffi::OsString {
    n.to_ascii_uppercase()
}

fn unsupported(_: &Loc, _: &Loc) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(libc::EINVAL))
}

fn no_links(_: &Loc, _: &Loc) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(libc::EPERM))
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a.txt and A.TXT are the same file
fn a_file_renamed_by_the_program_can_then_be_deleted() {
    // Both ways of renaming: in place, and by copy where the file system
    // has neither RENAME_NOREPLACE nor hard links (a new file).
    let by_copy = OpEnv {
        rename_noreplace: unsupported,
        hard_link: no_links,
        ..OpEnv::default()
    };
    for env in [OpEnv::default(), by_copy] {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("a.txt"), "a").unwrap();
        let mut tree = logged(t.path());
        let items = vec![fref(&tree, "", "a.txt")];
        let r = rename_numbered(
            &mut tree,
            &items,
            |_, n| upper(n),
            &CancelToken::default(),
            &env,
            &mut |_| {},
        );
        assert_eq!(r.done, 1, "{:?}", r.failed);
        let items = vec![tag(&mut tree, "", "A.TXT")];
        let r = go(&mut tree, &plan(OpKind::Delete, items, Path::new("")));
        assert_eq!(r.done, 1, "{:?}", r.failed);
        assert!(!t.path().join("A.TXT").exists());
    }
}

#[test]
fn a_file_dated_by_the_program_can_then_be_moved() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.txt"), "a").unwrap();
    let mut tree = logged(t.path());
    let root = tree.root();
    let md = fs::symlink_metadata(t.path().join("a.txt")).unwrap();
    let dp = DatePlan {
        targets: vec![Target {
            dir: root,
            name: Some("a.txt".into()),
            ident: Some((md.dev(), md.ino())),
        }],
        spec: parse_input("+1s", Mode::Adjust).unwrap(),
        which: Which::Written,
        untag: false,
    };
    let r = newdate::run(&mut tree, &dp, &CancelToken::default(), &mut |_| {});
    assert_eq!(r.done, 1, "{:?}", r.failed);
    let dst = tempfile::tempdir().unwrap();
    let items = vec![tag(&mut tree, "", "a.txt")];
    let r = go(&mut tree, &plan(OpKind::Move, items, dst.path()));
    assert_eq!(r.done, 1, "{:?}", r.failed);
}

#[test]
fn a_move_by_copy_checks_the_listing_too() {
    // Across file systems (simulated): the copy is made only of the file
    // that was listed.
    fn exdev(_: &Loc, _: &Loc) -> std::io::Result<()> {
        Err(std::io::Error::from_raw_os_error(libc::EXDEV))
    }
    let env = OpEnv {
        rename: exdev,
        rename_noreplace: exdev,
        ..OpEnv::default()
    };
    let (t, mut tree) = replaced();
    let items = vec![tag(&mut tree, "", "a.txt"), tag(&mut tree, "", "b.txt")];
    let dst = tempfile::tempdir().unwrap();
    let r = run_with(
        &mut tree,
        &plan(OpKind::Move, items, dst.path()),
        &CancelToken::default(),
        &mut |_| {},
        &env,
    );
    assert_eq!(r.done, 1, "{:?}", r.failed);
    assert_eq!(r.failed.len(), 1);
    assert!(r.failed[0].1.to_string().contains(CHANGED));
    assert!(t.path().join("a.txt").exists());
    assert!(!dst.path().join("a.txt").exists());
    assert!(dst.path().join("b.txt").exists());
}

// --- The App ----------------------------------------------------------------

#[test]
fn a_file_replaced_before_the_per_file_answer_is_kept_and_stays_tagged() {
    let t = tempfile::tempdir().unwrap();
    for n in ["a.txt", "b.txt"] {
        fs::write(t.path().join(n), n).unwrap();
    }
    let mut app = app_on(t.path());
    press(&mut app, "Enter t t");
    // Ctrl-D, "y" to the count, "y" to a.txt; b.txt's question is open.
    press(&mut app, "C-d y y");
    fs::write(t.path().join(".new"), "new").unwrap();
    fs::rename(t.path().join(".new"), t.path().join("a.txt")).unwrap();
    let r = act(&mut app, "y").expect("the delete runs");
    assert_eq!(r.done, 1);
    assert_eq!(r.failed.len(), 1);
    assert!(t.path().join("a.txt").exists());
    assert!(!t.path().join("b.txt").exists());
    let root = app.tree().root();
    let a = app.tree().files(root).iter().find(|f| f.name == "a.txt");
    assert!(a.is_some_and(|f| f.tagged_on(0)));
    let msg = app.message().unwrap_or_default();
    assert!(msg.contains(CHANGED), "{msg}");
}

#[test]
fn showall_delete_never_reaches_through_a_swapped_directory() {
    let t = tempfile::tempdir().unwrap();
    let tree_dir = t.path().join("tree");
    let other = t.path().join("other");
    fs::create_dir_all(tree_dir.join("sub")).unwrap();
    fs::create_dir_all(&other).unwrap();
    fs::write(tree_dir.join("sub/f.txt"), "listed").unwrap();
    fs::write(other.join("f.txt"), "outside").unwrap();
    let mut app = app_on(&tree_dir);
    // Showall, tag everything, then the swap, then Ctrl-D with F4 (no
    // per-file questions).
    press(&mut app, "s C-t");
    fs::rename(tree_dir.join("sub"), tree_dir.join("sub.old")).unwrap();
    symlink(&other, tree_dir.join("sub")).unwrap();
    let r = act(&mut app, "C-d F4 y");
    let r = r.expect("the delete runs");
    assert_eq!(r.done, 0);
    assert_eq!(r.failed.len(), 1);
    assert!(other.join("f.txt").exists());
}

/// A directory with the one file `a`, logged, then `a` replaced.
fn app_with_a_replaced() -> (tempfile::TempDir, tzw_core::app::App) {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a"), "old").unwrap();
    let app = app_on(t.path());
    fs::write(t.path().join(".new"), "new").unwrap();
    fs::rename(t.path().join(".new"), t.path().join("a")).unwrap();
    (t, app)
}

#[test]
fn attributes_of_a_file_replaced_since_the_listing_are_left_alone() {
    use std::os::unix::fs::PermissionsExt;
    let (t, mut app) = app_with_a_replaced();
    let a = t.path().join("a");
    fs::set_permissions(&a, fs::Permissions::from_mode(0o600)).unwrap();
    press(&mut app, "Enter a");
    common::set_line(&mut app, "777");
    let r = act(&mut app, "Enter").expect("the change runs");
    failed_with(&r, CHANGED);
    let mode = fs::metadata(&a).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn the_date_of_a_file_replaced_since_the_listing_is_left_alone() {
    let (t, mut app) = app_with_a_replaced();
    let a = t.path().join("a");
    let before = fs::metadata(&a).unwrap().modified().unwrap();
    press(&mut app, "Enter n");
    common::set_line(&mut app, "2019-05-06 07:08:09");
    let r = act(&mut app, "Enter").expect("the change runs");
    failed_with(&r, CHANGED);
    assert_eq!(fs::metadata(&a).unwrap().modified().unwrap(), before);
}

// --- File systems with synthetic inodes or whole-second times --------------

fn synthetic(_: &Loc) -> bool {
    true
}

fn strict(_: &Loc) -> bool {
    false
}

/// `a.txt` logged, then replaced by another file of the same size and
/// modification time (as a FUSE or vfat file system may renumber it).
fn renumbered() -> (tempfile::TempDir, Tree) {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("a.txt");
    fs::write(&a, "aaa").unwrap();
    let when = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    fs::File::options()
        .write(true)
        .open(&a)
        .unwrap()
        .set_modified(when)
        .unwrap();
    let tree = logged(t.path());
    let b = t.path().join("b.tmp");
    fs::write(&b, "bbb").unwrap();
    fs::File::options()
        .write(true)
        .open(&b)
        .unwrap()
        .set_modified(when)
        .unwrap();
    fs::rename(&b, &a).unwrap();
    (t, tree)
}

#[test]
fn another_inode_is_accepted_only_on_file_systems_with_synthetic_inodes() {
    for (policy, done) in [(strict as fn(&Loc) -> bool, 0), (synthetic, 1)] {
        let (_t, mut tree) = renumbered();
        let items = vec![tag(&mut tree, "", "a.txt")];
        let env = OpEnv {
            synthetic_inodes: policy,
            ..OpEnv::default()
        };
        let r = run_with(
            &mut tree,
            &plan(OpKind::Delete, items, Path::new("")),
            &CancelToken::default(),
            &mut |_| {},
            &env,
        );
        assert_eq!(r.done, done, "{:?}", r.failed);
    }
}

#[test]
fn a_listing_with_whole_second_times_still_matches() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("a.txt");
    fs::write(&a, "a").unwrap();
    let mut tree = logged(t.path());
    let r = tag(&mut tree, "", "a.txt");
    let e = &mut tree.files_mut(r.dir)[r.idx];
    let secs = e
        .mtime
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    e.mtime = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    let rep = go(&mut tree, &plan(OpKind::Delete, vec![r], Path::new("")));
    assert_eq!(rep.done, 1, "{:?}", rep.failed);
}

#[test]
fn a_new_date_on_one_hard_link_updates_the_other_listed_name() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.txt"), "a").unwrap();
    fs::hard_link(t.path().join("a.txt"), t.path().join("b.txt")).unwrap();
    let mut tree = logged(t.path());
    let root = tree.root();
    let md = fs::symlink_metadata(t.path().join("a.txt")).unwrap();
    let dp = DatePlan {
        targets: vec![Target {
            dir: root,
            name: Some("a.txt".into()),
            ident: Some((md.dev(), md.ino())),
        }],
        spec: parse_input("+1s", Mode::Adjust).unwrap(),
        which: Which::Written,
        untag: false,
    };
    let r = newdate::run(&mut tree, &dp, &CancelToken::default(), &mut |_| {});
    assert_eq!(r.done, 1, "{:?}", r.failed);
    let items = vec![tag(&mut tree, "", "b.txt")];
    let r = go(&mut tree, &plan(OpKind::Delete, items, Path::new("")));
    assert_eq!(r.done, 1, "{:?}", r.failed);
}

/// An `fsync` that, flushing a copied file, puts another file in its place
/// (the name now holds something the rename did not make).
fn swapping_fsync(f: &fs::File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    if f.metadata()?.is_file() {
        let p = fs::read_link(format!("/proc/self/fd/{}", f.as_raw_fd()))?;
        let other = p.with_extension("other");
        fs::write(&other, "other")?;
        fs::rename(&other, &p)?;
    }
    f.sync_all()
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a.txt and A.TXT are the same file
fn a_rename_by_copy_records_only_its_own_copy() {
    for (policy, deleted) in [(strict as fn(&Loc) -> bool, 0), (synthetic, 1)] {
        let env = OpEnv {
            rename_noreplace: unsupported,
            hard_link: no_links,
            fsync: swapping_fsync,
            synthetic_inodes: policy,
            ..OpEnv::default()
        };
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("a.txt"), "a").unwrap();
        let mut tree = logged(t.path());
        let items = vec![fref(&tree, "", "a.txt")];
        let r = rename_numbered(
            &mut tree,
            &items,
            |_, n| upper(n),
            &CancelToken::default(),
            &env,
            &mut |_| {},
        );
        assert_eq!(r.done, 1, "{:?}", r.failed);
        // Strict: the swapped-in file is not the copy, its stamp is not
        // taken and a Delete refuses it.
        let items = vec![tag(&mut tree, "", "A.TXT")];
        let r = go(&mut tree, &plan(OpKind::Delete, items, Path::new("")));
        assert_eq!(r.done, deleted, "{:?}", r.failed);
    }
}
