// SPDX-License-Identifier: GPL-3.0-or-later

//! Prune and a copying Graft against a real bind mount inside the branch.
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
    assert!(!t.path().join("p/f").exists());
    assert_eq!(report.failed.len(), 1);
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
