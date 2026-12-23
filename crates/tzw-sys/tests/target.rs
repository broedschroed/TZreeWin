// SPDX-License-Identifier: GPL-3.0-or-later

//! The contract of `target`: the handle of a permission or date change
//! names exactly the entry it was opened on, never follows a link, and the
//! change goes to that entry whatever happens to its name afterwards.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

use tzw_sys::target::open_target;

fn os(s: &str) -> &OsStr {
    OsStr::new(s)
}

fn mode(p: &std::path::Path) -> u32 {
    fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
}

#[test]
fn the_handle_names_the_entry_given_by_directories_and_name() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir_all(t.path().join("a/b")).unwrap();
    fs::write(t.path().join("a/b/f"), "f").unwrap();
    let want = |p: &str| {
        let m = fs::symlink_metadata(t.path().join(p)).unwrap();
        (m.dev(), m.ino())
    };
    let h = open_target(t.path(), &[os("a"), os("b")], Some(os("f"))).unwrap();
    assert_eq!(h.ident().unwrap(), want("a/b/f"));
    // Without a name: the last directory itself.
    let h = open_target(t.path(), &[os("a"), os("b")], None).unwrap();
    assert_eq!(h.ident().unwrap(), want("a/b"));
    // Neither: the root.
    let h = open_target(t.path(), &[], None).unwrap();
    assert_eq!(h.ident().unwrap(), want(""));
    let h = open_target(t.path(), &[], Some(os("a"))).unwrap();
    assert_eq!(h.ident().unwrap(), want("a"));
    // The root itself is followed (the user chose it, maybe through a link).
    let t2 = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(t.path(), t2.path().join("root")).unwrap();
    let h = open_target(&t2.path().join("root"), &[os("a"), os("b")], Some(os("f"))).unwrap();
    assert_eq!(h.ident().unwrap(), want("a/b/f"));
}

#[test]
fn a_link_as_the_last_step_is_named_not_followed() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("f"), "f").unwrap();
    std::os::unix::fs::symlink("f", t.path().join("l")).unwrap();
    std::os::unix::fs::symlink(".", t.path().join("dl")).unwrap();
    let h = open_target(t.path(), &[], Some(os("l"))).unwrap();
    assert!(h.stat().unwrap().is_symlink());
    let h = open_target(t.path(), &[os("dl")], None).unwrap();
    assert!(h.stat().unwrap().is_symlink());
}

#[test]
fn a_link_on_the_way_is_refused() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("d")).unwrap();
    fs::write(t.path().join("d/f"), "f").unwrap();
    std::os::unix::fs::symlink("d", t.path().join("l")).unwrap();
    let e = open_target(t.path(), &[os("l")], Some(os("f"))).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{e}");
    let e = open_target(t.path(), &[os("l"), os("x")], None).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{e}");
}

#[test]
#[cfg(target_os = "linux")] // macOS Limit: no O_PATH; fchmodat uses the name and can hit an intruder
fn the_mode_goes_to_the_opened_file_after_its_name_was_taken() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("f"), "f").unwrap();
    fs::set_permissions(t.path().join("f"), fs::Permissions::from_mode(0o644)).unwrap();
    let h = open_target(t.path(), &[], Some(os("f"))).unwrap();
    // Another file takes the name between the check and the change.
    fs::rename(t.path().join("f"), t.path().join("moved")).unwrap();
    fs::write(t.path().join("f"), "intruder").unwrap();
    fs::set_permissions(t.path().join("f"), fs::Permissions::from_mode(0o644)).unwrap();
    h.set_mode(0o600).unwrap();
    assert_eq!(mode(&t.path().join("moved")), 0o600);
    assert_eq!(mode(&t.path().join("f")), 0o644);
    assert_eq!(h.stat().unwrap().mode & 0o7777, 0o600);
}

#[test]
fn a_file_without_read_permission_gets_its_mode_and_times() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("f");
    fs::write(&p, "f").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o200)).unwrap();
    let h = open_target(t.path(), &[], Some(os("f"))).unwrap();
    h.set_times(None, Some((1_000_000_000, 0))).unwrap();
    h.set_mode(0o640).unwrap();
    assert_eq!(mode(&p), 0o640);
    assert_eq!(fs::metadata(&p).unwrap().mtime(), 1_000_000_000);
}

#[test]
#[cfg(target_os = "linux")] // macOS Limit: no O_PATH; utimensat uses the name and can hit an intruder
fn the_times_go_to_the_opened_file_and_none_leaves_one_alone() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("f"), "f").unwrap();
    let h = open_target(t.path(), &[], Some(os("f"))).unwrap();
    h.set_times(Some((700_000_000, 5)), Some((800_000_000, 7)))
        .unwrap();
    fs::rename(t.path().join("f"), t.path().join("moved")).unwrap();
    fs::write(t.path().join("f"), "intruder").unwrap();
    let intruder = fs::metadata(t.path().join("f")).unwrap();
    h.set_times(None, Some((900_000_000, 9))).unwrap();
    let m = fs::metadata(t.path().join("moved")).unwrap();
    assert_eq!((m.atime(), m.atime_nsec()), (700_000_000, 5));
    assert_eq!((m.mtime(), m.mtime_nsec()), (900_000_000, 9));
    let st = h.stat().unwrap();
    assert_eq!(st.mtime, (900_000_000, 9));
    let i = fs::metadata(t.path().join("f")).unwrap();
    assert_eq!(i.mtime(), intruder.mtime());
    assert_eq!(i.atime(), intruder.atime());
}

#[test]
#[cfg(target_os = "linux")] // macOS Limit: stat_through uses the name; after rename it names the intruder
fn the_status_through_the_handle_is_that_of_the_opened_file() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("f"), "four").unwrap();
    let h = open_target(t.path(), &[], Some(os("f"))).unwrap();
    fs::rename(t.path().join("f"), t.path().join("moved")).unwrap();
    fs::write(t.path().join("f"), "intruder").unwrap();
    let st = h.stat_through().unwrap();
    assert_eq!(st.size, 4);
    assert_eq!(st.ident(), h.ident().unwrap());
    // A local temporary directory has real inode numbers.
    assert!(!h.synthetic_inodes());
}
