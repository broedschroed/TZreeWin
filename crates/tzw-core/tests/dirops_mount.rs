// SPDX-License-Identifier: GPL-3.0-or-later

//! Prune and a copying Graft against a real bind mount inside the branch,
//! and file operations after a filesystem was mounted where files were
//! read.
//! Mounting needs privileges, so these are ignored by default; a user
//! namespace is enough:
//!
//! ```text
//! unshare -rm cargo test -p tzw-core --test dirops_mount -- --ignored
//! ```

mod common;

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use common::*;
use tzw_core::app::PromptKind;
use tzw_core::dirops::{self, DirAction, DirEnv, DirOp};
use tzw_core::tree::{CancelToken, Tree};

/// Bind mounts `from` on `to`, until dropped.
struct Bind(CString);

impl Bind {
    fn new(from: &Path, to: &Path) -> Bind {
        let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).unwrap();
        let (from, to) = (c(from), c(to));
        // SAFETY: both strings are live; the other arguments are unused
        // for a bind mount.
        let r = unsafe {
            libc::mount(
                from.as_ptr(),
                to.as_ptr(),
                std::ptr::null(),
                libc::MS_BIND,
                std::ptr::null(),
            )
        };
        assert_eq!(
            r,
            0,
            "mount failed (run under `unshare -rm`): {}",
            std::io::Error::last_os_error()
        );
        Bind(to)
    }
}

/// A fresh, empty tmpfs on `to`, until dropped.
fn tmpfs(to: &Path) -> Bind {
    let c = |p: &[u8]| CString::new(p).unwrap();
    let (src, to, kind) = (c(b"tmpfs"), c(to.as_os_str().as_bytes()), c(b"tmpfs"));
    // SAFETY: live strings; no data.
    let r = unsafe {
        libc::mount(
            src.as_ptr(),
            to.as_ptr(),
            kind.as_ptr(),
            0,
            std::ptr::null(),
        )
    };
    assert_eq!(r, 0, "mount failed: {}", std::io::Error::last_os_error());
    Bind(to)
}

impl Drop for Bind {
    fn drop(&mut self) {
        // SAFETY: a live string.
        unsafe { libc::umount2(self.0.as_ptr(), libc::MNT_DETACH) };
    }
}

fn op(tree: &Tree, name: &str, action: DirAction) -> DirOp {
    let dir = *tree
        .children(tree.root())
        .iter()
        .find(|c| tree.dir_name(**c) == name)
        .unwrap();
    DirOp {
        dir,
        name: name.into(),
        ident: dirops::ident_at(&tree.path(dir)).unwrap(),
        action,
    }
}

/// root/{p/{f, mnt/ <- outside}, dst/}, outside/{precious}
fn setup() -> (tempfile::TempDir, tempfile::TempDir) {
    let t = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    make(t.path(), &["p/f", "p/mnt/", "dst/"]);
    make(outside.path(), &["precious", "d/more"]);
    (t, outside)
}

#[test]
#[ignore = "needs a user namespace: unshare -rm"]
fn prune_does_not_enter_a_bind_mount() {
    let (t, outside) = setup();
    let _bind = Bind::new(outside.path(), &t.path().join("p/mnt"));
    let mut tree = logged(t.path(), true);
    let op = op(&tree, "p", DirAction::Prune { home: None });
    let report = dirops::run(&mut tree, &op, &CancelToken::default(), &mut |_| {});
    assert_eq!(disk(outside.path()), ["d/", "d/more", "precious"]);
    // Refused before anything is touched.
    assert!(t.path().join("p/f").exists());
    assert_eq!(report.done, 0);
    assert!(report.failed[0].1.to_string().contains("mount point"));
}

#[test]
#[ignore = "needs a user namespace: unshare -rm"]
fn a_copying_graft_does_not_enter_a_bind_mount_and_keeps_the_source() {
    let (t, outside) = setup();
    let _bind = Bind::new(outside.path(), &t.path().join("p/mnt"));
    let mut tree = logged(t.path(), true);
    let action = DirAction::Graft {
        dest: t.path().join("dst"),
        home: None,
    };
    let op = op(&tree, "p", action);
    let mut env = DirEnv {
        force_copy: true,
        ..DirEnv::default()
    };
    let report = dirops::run_with(
        &mut tree,
        &op,
        &CancelToken::default(),
        &mut |_| {},
        &mut env,
    );
    assert_eq!(disk(outside.path()), ["d/", "d/more", "precious"]);
    assert!(t.path().join("p/f").exists(), "the source is kept");
    assert!(!t.path().join("dst/p/mnt/precious").exists());
    assert!(!report.failed.is_empty());
}

#[test]
#[ignore = "needs a user namespace: unshare -rm"]
fn a_mounted_directory_itself_is_neither_pruned_nor_grafted() {
    let (t, outside) = setup();
    fs::create_dir(t.path().join("m")).unwrap();
    let _bind = Bind::new(outside.path(), &t.path().join("m"));
    let mut tree = logged(t.path(), true);
    for action in [
        DirAction::Prune { home: None },
        DirAction::Graft {
            dest: t.path().join("dst"),
            home: None,
        },
    ] {
        let op = op(&tree, "m", action);
        let report = dirops::run(&mut tree, &op, &CancelToken::default(), &mut |_| {});
        assert_eq!(report.done, 0);
        assert_eq!(disk(outside.path()), ["d/", "d/more", "precious"]);
    }
}

#[test]
#[ignore = "needs a user namespace: unshare -rm"]
fn a_destination_that_is_a_bind_mount_of_the_branch_is_refused() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["p/sub/x", "view/"]);
    let _bind = Bind::new(&t.path().join("p/sub"), &t.path().join("view"));
    let mut tree = logged(t.path(), true);
    for action in [
        DirAction::Graft {
            dest: t.path().join("view"),
            home: None,
        },
        DirAction::Mirror {
            dest: t.path().join("view"),
            below: Vec::new(),
            replace: tzw_core::ops::Conflict::Overwrite,
        },
    ] {
        let op = op(&tree, "p", action);
        let report = dirops::run(&mut tree, &op, &CancelToken::default(), &mut |_| {});
        assert_eq!(report.done, 0);
        assert_eq!(disk(&t.path().join("p")), ["sub/", "sub/x"]);
    }
}

/// Tags the file in directory `rel` of the App's tree, asks to delete the
/// tagged files and confirms; returns with the per-file question
/// (`Delete <path>?  Yes  No  All  Esc`, the default) open, so that the
/// final `y` starts the job.
fn tag_and_ask_delete(app: &mut tzw_core::app::App, rel: &str) {
    if !rel.is_empty() {
        go(app, rel);
    }
    press(app, "Enter t C-d");
    assert_eq!(
        app.prompt().map(|p| p.kind),
        Some(PromptKind::DeleteConfirm),
        "the confirmation is open"
    );
    press(app, "y");
    assert_eq!(
        app.prompt().map(|p| p.kind),
        Some(PromptKind::AskEach),
        "the per-file question is open"
    );
}

#[test]
#[ignore = "needs a user namespace: unshare -rm"]
fn delete_after_a_filesystem_was_mounted_over_the_directory_deletes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    make(t.path(), &["m/IMG_0001.JPG"]);
    make(outside.path(), &["IMG_0001.JPG"]);
    let mut app = app_on(t.path());
    tag_and_ask_delete(&mut app, "m");
    let bind = Bind::new(outside.path(), &t.path().join("m"));
    let report = act(&mut app, "y").expect("the request runs");
    assert_eq!(report.done, 0);
    assert!(outside.path().join("IMG_0001.JPG").exists());
    drop(bind);
    assert!(t.path().join("m/IMG_0001.JPG").exists());
}

#[test]
#[ignore = "needs a user namespace: unshare -rm"]
fn delete_after_another_filesystem_replaced_the_mount_deletes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let one = tempfile::tempdir().unwrap();
    let two = tempfile::tempdir().unwrap();
    make(t.path(), &["m/"]);
    make(one.path(), &["IMG_0001.JPG"]);
    make(two.path(), &["IMG_0001.JPG"]);
    let first = Bind::new(one.path(), &t.path().join("m"));
    let mut app = app_on(&t.path().join("m"));
    tag_and_ask_delete(&mut app, "");
    // The same path, another mount.
    drop(first);
    let _second = Bind::new(two.path(), &t.path().join("m"));
    let report = act(&mut app, "y").expect("the request runs");
    assert_eq!(report.done, 0);
    assert!(two.path().join("IMG_0001.JPG").exists());
    assert!(one.path().join("IMG_0001.JPG").exists());
}

#[test]
#[ignore = "needs a user namespace: unshare -rm"]
fn a_filesystem_mounted_above_the_drive_drops_what_was_read() {
    let t = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    make(t.path(), &["a/IMG_0001.JPG"]);
    make(outside.path(), &["a/IMG_0001.JPG", "a/other"]);
    let mut app = app_on(&t.path().join("a"));
    tag_and_ask_delete(&mut app, "");
    let _bind = Bind::new(outside.path(), t.path());
    let report = act(&mut app, "y").expect("the request runs");
    assert_eq!(report.done, 0);
    assert!(outside.path().join("a/IMG_0001.JPG").exists());
    // The drive shows the mounted filesystem now, untagged.
    let tree = app.tree();
    let names: Vec<_> = tree
        .files(tree.root())
        .iter()
        .map(|f| f.name.clone())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(tree.files(tree.root()).iter().all(|f| f.tags == 0));
}

#[test]
#[ignore = "needs a user namespace: unshare -rm"]
fn a_new_filesystem_of_the_same_kind_at_the_same_place_is_told_apart() {
    // Two tmpfs one after the other: mount id and device may be given
    // again, the directory and type are the same.
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["m/"]);
    let m = t.path().join("m");
    let first = tmpfs(&m);
    fs::write(m.join("IMG_0001.JPG"), b"one").unwrap();
    let mut app = app_on(&m);
    tag_and_ask_delete(&mut app, "");
    drop(first);
    let _second = tmpfs(&m);
    fs::write(m.join("IMG_0001.JPG"), b"two").unwrap();
    let report = act(&mut app, "y").expect("the request runs");
    assert_eq!(report.done, 0);
    assert_eq!(fs::read(m.join("IMG_0001.JPG")).unwrap(), b"two");
}

#[test]
#[ignore = "needs a user namespace: unshare -rm"]
fn a_log_that_read_the_directory_before_a_mount_is_not_installed() {
    use tzw_core::tree::{log_dir, LogOptions};
    for reload_before in [true, false] {
        let t = tempfile::tempdir().unwrap();
        make(t.path(), &["m/precious", "m/a_only"]);
        let mut app = app_on(t.path());
        let m = find(&app, "m").unwrap();
        // The log of m reads A (the plain directory).
        let mut sub = Tree::with_mounts(t.path().join("m"), app.tree().mounts().clone());
        let top = sub.root();
        log_dir(
            &mut sub,
            top,
            true,
            &LogOptions::default(),
            &CancelToken::default(),
            &mut |_| {},
        )
        .unwrap();
        // B is mounted there, with a file of the same name.
        let _b = tmpfs(&t.path().join("m"));
        fs::write(t.path().join("m/precious"), b"B").unwrap();
        if reload_before {
            press(&mut app, "F3");
        }
        assert!(!app.install_log(m, sub));
        let tree = app.tree();
        assert!(tree.files(m).is_empty() && !tree.is_logged(m));
        assert!(app.message().unwrap().contains("discarded"));
        assert_eq!(fs::read(t.path().join("m/precious")).unwrap(), b"B");
    }
}

#[test]
#[ignore = "needs a user namespace: unshare -rm"]
fn files_on_a_mounted_drive_are_still_deleted() {
    // A mount point is the top of its own drive; the walk from that top
    // must not refuse files that are unchanged.
    let t = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    make(t.path(), &["m/"]);
    make(outside.path(), &["IMG_0001.JPG", "IMG_0002.JPG"]);
    let _bind = Bind::new(outside.path(), &t.path().join("m"));
    let mut app = app_on(&t.path().join("m"));
    tag_and_ask_delete(&mut app, "");
    let report = act(&mut app, "y").expect("the request runs");
    assert_eq!(
        (report.done, report.failed.len()),
        (1, 0),
        "{:?}",
        report.failed
    );
    assert!(!outside.path().join("IMG_0001.JPG").exists());
    assert!(outside.path().join("IMG_0002.JPG").exists());
}
