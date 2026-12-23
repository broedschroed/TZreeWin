// SPDX-License-Identifier: GPL-3.0-or-later

//! The contract of the archive extraction's opens (`at`): no link is
//! followed below the user's destination, no FIFO blocks, nothing existing
//! is ever opened by a create.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;

use tzw_sys::at::{create_excl_at, open_dir_path, open_file_at, open_path_nofollow_nonblock};

fn os(s: &str) -> &OsStr {
    OsStr::new(s)
}

fn mkfifo(p: &std::path::Path) {
    let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `c` is a live NUL-terminated string.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
}

#[test]
fn a_file_in_a_directory_is_opened_without_following_a_link_or_blocking() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("f"), "data").unwrap();
    std::os::unix::fs::symlink("f", t.path().join("l")).unwrap();
    mkfifo(&t.path().join("p"));
    let d = open_dir_path(t.path(), |e| e).unwrap();
    let f = open_file_at(d.as_raw_fd(), os("f")).unwrap();
    assert!(f.metadata().unwrap().is_file());
    let e = open_file_at(d.as_raw_fd(), os("l")).unwrap_err();
    assert_eq!(e.raw_os_error(), Some(libc::ELOOP));
    // A FIFO without a writer: opened at once (the caller refuses it by type).
    let p = open_file_at(d.as_raw_fd(), os("p")).unwrap();
    assert!(!p.metadata().unwrap().is_file());
}

#[test]
fn a_new_file_never_replaces_or_follows_anything() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("f"), "keep").unwrap();
    std::os::unix::fs::symlink("elsewhere", t.path().join("dangling")).unwrap();
    let d = open_dir_path(t.path(), |e| e).unwrap();
    for name in ["f", "dangling"] {
        let e = create_excl_at(d.as_raw_fd(), os(name), 0o644).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{name}");
    }
    assert_eq!(fs::read(t.path().join("f")).unwrap(), b"keep");
    assert!(fs::symlink_metadata(t.path().join("elsewhere")).is_err());
    // Only the permission bits of `mode` count (no set-id bits).
    let _f = create_excl_at(d.as_raw_fd(), os("new"), 0o4600).unwrap();
    let m = fs::metadata(t.path().join("new"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(m & 0o7777, 0o600);
}

#[test]
fn the_destination_path_is_followed_and_its_errors_are_described() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("d")).unwrap();
    std::os::unix::fs::symlink("d", t.path().join("l")).unwrap();
    assert!(open_dir_path(&t.path().join("l"), |e| e).is_ok());
    let e = open_dir_path(&t.path().join("missing"), |e| {
        io::Error::new(e.kind(), format!("described: {e}"))
    })
    .unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::NotFound);
    assert!(e.to_string().starts_with("described: "), "{e}");
    // A NUL byte is refused before any open and not described.
    let e = open_dir_path(std::path::Path::new("a\0b"), |_| unreachable!()).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn a_source_path_ending_in_a_link_or_a_fifo_is_neither_followed_nor_blocking() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("f"), "data").unwrap();
    std::os::unix::fs::symlink("f", t.path().join("l")).unwrap();
    mkfifo(&t.path().join("p"));
    assert!(open_path_nofollow_nonblock(&t.path().join("f")).is_ok());
    let e = open_path_nofollow_nonblock(&t.path().join("l")).unwrap_err();
    assert_eq!(e.raw_os_error(), Some(libc::ELOOP));
    assert!(open_path_nofollow_nonblock(&t.path().join("p")).is_ok());
}
