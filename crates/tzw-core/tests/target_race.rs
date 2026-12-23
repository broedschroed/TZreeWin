// SPDX-License-Identifier: GPL-3.0-or-later
#![cfg(target_os = "linux")]

//! G1/G2: a permission or date change goes through exactly the handle that
//! was checked, never through a fresh lookup of the name. A helper thread
//! swaps the target with an intruder all the time (`renameat2` with
//! `RENAME_EXCHANGE`); whatever moment the swap hits, the intruder must
//! never change. (On correct code this cannot fail: once the identity check
//! passed, the handle is the original file.)

mod common;

use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use common::*;
use tzw_core::chmod::{run as chmod_run, ChmodPlan, ModeSpec, Target};
use tzw_core::newdate::{parse_input, run as date_run, DatePlan, Mode, Which};
use tzw_core::tree::CancelToken;

/// Changes tried per test while the names are swapped.
const RUNS: usize = 5000;

fn path_handle(p: &std::path::Path) -> File {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(p)
        .unwrap()
}

/// Swaps `a` and `b` in `dir` until dropped (the thread is stopped and
/// joined then, also when a test fails).
struct Swapper {
    stop: Arc<AtomicBool>,
    th: Option<std::thread::JoinHandle<()>>,
}

impl Swapper {
    fn start(dir: &std::path::Path) -> Swapper {
        let a = CString::new(dir.join("a").into_os_string().into_encoded_bytes()).unwrap();
        let b = CString::new(dir.join("b").into_os_string().into_encoded_bytes()).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let th = std::thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                // SAFETY: live NUL-terminated strings.
                unsafe {
                    libc::renameat2(
                        libc::AT_FDCWD,
                        a.as_ptr(),
                        libc::AT_FDCWD,
                        b.as_ptr(),
                        libc::RENAME_EXCHANGE,
                    )
                };
            }
        });
        Swapper { stop, th: Some(th) }
    }
}

impl Drop for Swapper {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.th.take().unwrap().join().unwrap();
    }
}

fn setup() -> (tempfile::TempDir, tzw_core::tree::Tree, Target, File, File) {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a"), "aaaa").unwrap();
    fs::write(t.path().join("b"), "bbbbbbbb").unwrap();
    fs::set_permissions(t.path().join("a"), fs::Permissions::from_mode(0o640)).unwrap();
    fs::set_permissions(t.path().join("b"), fs::Permissions::from_mode(0o600)).unwrap();
    let tree = logged(t.path(), false);
    let m = fs::metadata(t.path().join("a")).unwrap();
    let target = Target {
        dir: tree.root(),
        name: Some("a".into()),
        ident: Some((m.dev(), m.ino())),
    };
    let orig = path_handle(&t.path().join("a"));
    let intruder = path_handle(&t.path().join("b"));
    (t, tree, target, orig, intruder)
}

#[test]
fn a_file_swapped_in_between_the_check_and_the_change_keeps_its_mode() {
    let (t, mut tree, target, orig, intruder) = setup();
    let _s = Swapper::start(t.path());
    let mut changed = 0;
    for i in 0..RUNS {
        let bits = if i % 2 == 0 { 0o644 } else { 0o640 };
        let plan = ChmodPlan {
            targets: vec![target.clone()],
            spec: ModeSpec::Octal { bits, full: true },
            untag: false,
        };
        let r = chmod_run(&mut tree, &plan, &CancelToken::default(), &mut |_| {});
        changed += r.done;
        let im = intruder.metadata().unwrap().permissions().mode() & 0o7777;
        assert_eq!(im, 0o600, "intruder changed in run {i}");
    }
    let om = orig.metadata().unwrap().permissions().mode() & 0o7777;
    assert!(om == 0o644 || om == 0o640);
    assert!(changed > 0, "never changed");
}

#[test]
fn a_file_swapped_in_between_the_check_and_the_change_keeps_its_date() {
    let (t, mut tree, target, _orig, intruder) = setup();
    let before = intruder.metadata().unwrap();
    let _s = Swapper::start(t.path());
    let mut changed = 0;
    for i in 0..RUNS {
        let text = if i % 2 == 0 {
            "2001-02-03 04:05:06"
        } else {
            "2002-03-04 05:06:07"
        };
        let plan = DatePlan {
            targets: vec![target.clone()],
            spec: parse_input(text, Mode::Set).unwrap(),
            which: Which::Written,
            untag: false,
        };
        let r = date_run(&mut tree, &plan, &CancelToken::default(), &mut |_| {});
        changed += r.done;
        let im = intruder.metadata().unwrap();
        assert_eq!(
            (im.mtime(), im.mtime_nsec()),
            (before.mtime(), before.mtime_nsec()),
            "intruder changed in run {i}"
        );
    }
    assert!(changed > 0, "never changed");
}
