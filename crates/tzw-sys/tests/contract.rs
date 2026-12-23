// SPDX-License-Identifier: GPL-3.0-or-later

//! The contract of `Dir` and `Loc`: what the file commands rely on, written
//! without reference to how one operating system does it. Where the
//! standard library has a path function for the same step, the error
//! (errno) must be the one it gives.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;

use tzw_sys::{Dir, Loc};

fn os(s: &str) -> &OsStr {
    OsStr::new(s)
}

fn errno(r: io::Result<impl Sized>) -> Option<i32> {
    r.err().and_then(|e| e.raw_os_error())
}

#[test]
fn a_loc_reaches_the_opened_directory_whatever_happens_to_its_path() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("d")).unwrap();
    fs::write(t.path().join("d/f"), "f").unwrap();
    let d = Dir::locate_path(&t.path().join("d")).unwrap();
    // The directory moves away; another one takes its path.
    fs::rename(t.path().join("d"), t.path().join("moved")).unwrap();
    fs::create_dir(t.path().join("d")).unwrap();
    fs::write(t.path().join("d/f"), "other").unwrap();
    d.at(os("f")).unlink().unwrap();
    assert!(!t.path().join("moved/f").exists());
    assert_eq!(fs::read_to_string(t.path().join("d/f")).unwrap(), "other");
}

#[test]
fn lstat_of_a_missing_name_is_none_and_symlink_metadata_says_not_found() {
    let t = tempfile::tempdir().unwrap();
    let d = Dir::locate_path(t.path()).unwrap();
    assert!(d.at(os("x")).lstat().unwrap().is_none());
    let e = d.at(os("x")).symlink_metadata().unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::NotFound);
    assert_eq!(
        e.raw_os_error(),
        errno(fs::symlink_metadata(t.path().join("x")))
    );
}

#[test]
fn the_status_is_that_of_the_standard_library_and_links_are_not_followed() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("f"), "hello").unwrap();
    std::os::unix::fs::symlink("f", t.path().join("l")).unwrap();
    let d = Dir::locate_path(t.path()).unwrap();
    for name in ["f", "l"] {
        let st = d.at(os(name)).symlink_metadata().unwrap();
        let m = fs::symlink_metadata(t.path().join(name)).unwrap();
        assert_eq!(st.ident(), (m.dev(), m.ino()), "{name}");
        assert_eq!(st.mode, m.mode(), "{name}");
        assert_eq!(st.size, m.len(), "{name}");
        assert_eq!(st.modified_exact(), m.modified().unwrap(), "{name}");
        assert_eq!(st, tzw_sys::Stat::from(&m), "{name}");
    }
    assert!(d.at(os("l")).symlink_metadata().unwrap().is_symlink());
    let followed = d.at(os("l")).stat_follow().unwrap();
    assert_eq!(followed, d.at(os("f")).symlink_metadata().unwrap());
    assert_eq!(d.stat().unwrap().ident(), {
        let m = fs::metadata(t.path()).unwrap();
        (m.dev(), m.ino())
    });
}

#[test]
fn open_child_refuses_a_symlink_and_a_file() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("d")).unwrap();
    fs::write(t.path().join("f"), "f").unwrap();
    std::os::unix::fs::symlink("d", t.path().join("l")).unwrap();
    let d = Dir::open_path(t.path()).unwrap();
    assert!(d.open_child(os("d")).is_ok());
    assert!(d.locate_child(os("d")).is_ok());
    for name in ["l", "f"] {
        for e in [
            d.open_child(os(name)).unwrap_err(),
            d.locate_child(os(name)).unwrap_err(),
        ] {
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput, "{name}: {e}");
        }
    }
}

#[test]
fn list_is_sorted_without_dot_entries() {
    let t = tempfile::tempdir().unwrap();
    for n in ["b", "a", ".h"] {
        fs::write(t.path().join(n), "").unwrap();
    }
    fs::create_dir(t.path().join("c")).unwrap();
    // A directory opened only to look names up in can be listed too.
    let d = Dir::locate_path(t.path()).unwrap();
    assert_eq!(d.list().unwrap(), [".h", "a", "b", "c"]);
}

#[test]
fn mkdir_says_whether_it_made_the_directory() {
    let t = tempfile::tempdir().unwrap();
    let d = Dir::locate_path(t.path()).unwrap();
    assert!(d.mkdir(os("n"), 0o755).unwrap());
    assert!(!d.mkdir(os("n"), 0o755).unwrap());
    assert!(t.path().join("n").is_dir());
}

#[test]
fn create_new_refuses_an_existing_name_and_a_dangling_link() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("f"), "keep").unwrap();
    std::os::unix::fs::symlink("nowhere", t.path().join("l")).unwrap();
    let d = Dir::locate_path(t.path()).unwrap();
    for name in ["f", "l"] {
        let e = d.at(os(name)).create_new(0o600).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{name}");
    }
    assert!(!t.path().join("nowhere").exists());
    assert_eq!(fs::read_to_string(t.path().join("f")).unwrap(), "keep");
    use std::io::Write;
    d.at(os("n"))
        .create_new(0o600)
        .unwrap()
        .write_all(b"new")
        .unwrap();
    assert_eq!(fs::read_to_string(t.path().join("n")).unwrap(), "new");
    assert_eq!(
        fs::metadata(t.path().join("n")).unwrap().mode() & 0o777,
        0o600
    );
}

#[test]
fn reading_neither_follows_a_link_nor_blocks_on_a_fifo() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("f"), "data").unwrap();
    std::os::unix::fs::symlink("f", t.path().join("l")).unwrap();
    let fifo =
        std::ffi::CString::new(t.path().join("p").into_os_string().into_encoded_bytes()).unwrap();
    // SAFETY: `fifo` is a live NUL-terminated string.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let d = Dir::locate_path(t.path()).unwrap();
    let mut s = String::new();
    io::Read::read_to_string(
        &mut d.at(os("f")).open_read_nofollow_nonblock().unwrap(),
        &mut s,
    )
    .unwrap();
    assert_eq!(s, "data");
    let e = d.at(os("l")).open_read_nofollow_nonblock().unwrap_err();
    assert_eq!(e.raw_os_error(), Some(libc::ELOOP));
    // Returns at once (no writer): the FIFO is opened, never waited for.
    let f = d.at(os("p")).open_read_nofollow_nonblock().unwrap();
    assert!(f.metadata().unwrap().file_type().is_fifo());
}

#[test]
fn rename_noreplace_refuses_an_existing_target_and_keeps_both() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a"), "A").unwrap();
    fs::write(t.path().join("b"), "B").unwrap();
    let d = Dir::locate_path(t.path()).unwrap();
    let e = d
        .at(os("a"))
        .rename_noreplace_to(&d.at(os("b")))
        .unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(t.path().join("a")).unwrap(), "A");
    assert_eq!(fs::read_to_string(t.path().join("b")).unwrap(), "B");
}

#[test]
fn rename_noreplace_works_across_two_dirs_and_keeps_the_inode() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("x")).unwrap();
    fs::create_dir(t.path().join("y")).unwrap();
    fs::write(t.path().join("x/a"), "A").unwrap();
    let ino = fs::metadata(t.path().join("x/a")).unwrap().ino();
    let (x, y) = (
        Dir::locate_path(&t.path().join("x")).unwrap(),
        Dir::locate_path(&t.path().join("y")).unwrap(),
    );
    x.at(os("a")).rename_noreplace_to(&y.at(os("c"))).unwrap();
    assert!(!t.path().join("x/a").exists());
    assert_eq!(fs::metadata(t.path().join("y/c")).unwrap().ino(), ino);
}

#[test]
fn a_hard_link_of_a_symlink_is_the_link_not_its_target() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("target"), "T").unwrap();
    std::os::unix::fs::symlink("target", t.path().join("l")).unwrap();
    let d = Dir::locate_path(t.path()).unwrap();
    d.at(os("l")).hard_link_to(&d.at(os("m"))).unwrap();
    let m = fs::symlink_metadata(t.path().join("m")).unwrap();
    assert!(m.file_type().is_symlink());
    assert_eq!(
        m.ino(),
        fs::symlink_metadata(t.path().join("l")).unwrap().ino()
    );
    assert_eq!(fs::metadata(t.path().join("target")).unwrap().nlink(), 1);
}

#[test]
fn rename_replaces_and_hard_link_never_does() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a"), "A").unwrap();
    fs::write(t.path().join("b"), "B").unwrap();
    let d = Dir::locate_path(t.path()).unwrap();
    let e = d.at(os("a")).hard_link_to(&d.at(os("b"))).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(
        e.raw_os_error(),
        errno(fs::hard_link(t.path().join("a"), t.path().join("b")))
    );
    d.at(os("a")).hard_link_to(&d.at(os("c"))).unwrap();
    assert_eq!(fs::metadata(t.path().join("c")).unwrap().nlink(), 2);
    d.at(os("a")).rename_to(&d.at(os("b"))).unwrap();
    assert_eq!(fs::read_to_string(t.path().join("b")).unwrap(), "A");
    assert!(!t.path().join("a").exists());
}

#[test]
fn errors_are_those_of_the_standard_library() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("d")).unwrap();
    fs::write(t.path().join("f"), "f").unwrap();
    let d = Dir::locate_path(t.path()).unwrap();
    let p = |n: &str| t.path().join(n);
    assert_eq!(
        errno(d.at(os("d")).unlink()),
        errno(fs::remove_file(p("d")))
    );
    assert_eq!(errno(d.at(os("f")).rmdir()), errno(fs::remove_dir(p("f"))));
    assert_eq!(
        errno(d.at(os("x")).unlink()),
        errno(fs::remove_file(p("x")))
    );
    assert_eq!(
        errno(d.at(os("x")).rename_to(&d.at(os("y")))),
        errno(fs::rename(p("x"), p("y")))
    );
    assert_eq!(
        errno(d.at(os("f")).rename_to(&d.at(os("d")))),
        errno(fs::rename(p("f"), p("d")))
    );
    assert_eq!(
        errno(d.at(os("f")).read_link()),
        errno(fs::read_link(p("f")))
    );
    assert_eq!(
        errno(d.at(os("x")).stat_follow()),
        errno(fs::metadata(p("x")))
    );
    let e = d.at(os("a\0b")).unlink().unwrap_err();
    let s = fs::remove_file(p("a\0b")).unwrap_err();
    assert_eq!((e.kind(), e.to_string()), (s.kind(), s.to_string()));
    // The no-replace rename keeps the text of its path function.
    let e = d
        .at(os("a\0b"))
        .rename_noreplace_to(&d.at(os("c")))
        .unwrap_err();
    let s = tzw_sys::noreplace::rename_noreplace(&p("a\0b"), &p("c")).unwrap_err();
    assert_eq!((e.kind(), e.to_string()), (s.kind(), s.to_string()));
    assert!(d.at(os("d")).rmdir().is_ok());
    assert!(d.at(os("f")).unlink().is_ok());
}

#[test]
fn symlink_and_read_link_round_trip_long_targets() {
    let t = tempfile::tempdir().unwrap();
    let d = Dir::locate_path(t.path()).unwrap();
    for target in ["../nowhere", &"x".repeat(256), &"y".repeat(1000)] {
        let l = d.at(os("l"));
        l.symlink(Path::new(target)).unwrap();
        assert_eq!(l.read_link().unwrap(), Path::new(target));
        assert_eq!(
            fs::read_link(t.path().join("l")).unwrap(),
            Path::new(target)
        );
        assert_eq!(
            l.symlink(Path::new("other")).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        l.unlink().unwrap();
    }
}

#[test]
fn write_file_and_a_sibling_name() {
    let t = tempfile::tempdir().unwrap();
    let d = Dir::locate_path(t.path()).unwrap();
    let a = d.at(os("a"));
    a.write_file(b"one").unwrap();
    a.write_file(b"two").unwrap();
    assert_eq!(fs::read_to_string(t.path().join("a")).unwrap(), "two");
    let b = a.sibling(os("b")).unwrap();
    assert_eq!(b.name(), "b");
    a.rename_to(&b).unwrap();
    assert_eq!(fs::read_to_string(t.path().join("b")).unwrap(), "two");
}

#[test]
fn a_path_loc_acts_on_the_path() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("f");
    fs::write(&p, "f").unwrap();
    let l = Loc::path(&p);
    assert!(l.symlink_metadata().unwrap().is_file());
    let _ = l.synthetic_inodes(); // answers (statfs of the parent), no panic
    l.unlink().unwrap();
    assert!(!p.exists());
    let empty = Loc::path(Path::new(""));
    assert_eq!(
        errno(empty.symlink_metadata()),
        errno(fs::symlink_metadata(""))
    );
    assert!(empty.lstat().unwrap().is_none());
}

#[test]
fn a_path_loc_has_no_sibling() {
    let p = Path::new("/tmp/x");
    let e = Loc::path(p).sibling(os("y")).map(|_| ()).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput);
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "a path, not a name")]
fn a_loc_in_a_directory_takes_one_name() {
    let t = tempfile::tempdir().unwrap();
    let d = Dir::locate_path(t.path()).unwrap();
    let _ = d.at(os("sub/f"));
}

#[test]
fn the_directory_opens_again_for_flushing() {
    let t = tempfile::tempdir().unwrap();
    let d = Dir::locate_path(t.path()).unwrap();
    let f = d.open_for_sync().unwrap();
    assert!(f.metadata().unwrap().is_dir());
    f.sync_all().unwrap();
    assert_eq!(
        d.at(os("x")).synthetic_inodes(),
        tzw_sys::durable::synthetic_inodes_at(t.path())
    );
}
