// SPDX-License-Identifier: GPL-3.0-or-later

//! The contract of `write_open`: the write handle is the file the proof
//! saw, the file is never created or truncated, and the proof sees the
//! status before anything is opened for writing.

use std::cell::Cell;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt};

use tzw_sys::write_open::open_existing_for_write;

fn missing() -> io::Error {
    io::Error::other("gone")
}

#[test]
#[cfg(target_os = "linux")] // macOS Limit: without O_PATH the name race is detected and refused, not bypassed
fn the_write_handle_is_the_file_the_proof_saw_even_if_the_name_is_taken_meanwhile() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("f");
    fs::write(&p, b"0123456789").unwrap();
    let want = fs::metadata(&p).unwrap().ino();
    let mut f = open_existing_for_write(
        &p,
        &|m| {
            assert_eq!(m.ino(), want);
            // Another file takes the name right after the proof.
            fs::rename(&p, t.path().join("moved")).unwrap();
            fs::write(&p, b"intruder!!").unwrap();
            Ok(())
        },
        &missing,
    )
    .unwrap()
    .into_file();
    assert_eq!(f.metadata().unwrap().ino(), want);
    f.write_all(b"AB").unwrap();
    drop(f);
    assert_eq!(fs::read(t.path().join("moved")).unwrap(), b"AB23456789");
    assert_eq!(fs::read(&p).unwrap(), b"intruder!!");
}

#[test]
fn a_refused_proof_opens_nothing_for_writing() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("fifo");
    let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `c` is a live NUL-terminated string.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let seen = Cell::new(false);
    let e = open_existing_for_write(
        &p,
        &|m| {
            seen.set(true);
            assert!(m.file_type().is_fifo());
            Err(io::Error::other("not the file"))
        },
        &missing,
    )
    .unwrap_err();
    assert!(seen.get());
    assert_eq!(e.to_string(), "not the file");
}

#[test]
fn a_missing_file_is_never_created() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("none");
    let e = open_existing_for_write(&p, &|_| Ok(()), &missing).unwrap_err();
    assert_eq!(e.to_string(), "gone");
    assert!(fs::symlink_metadata(&p).is_err());
}

#[test]
fn the_file_is_not_truncated_and_a_link_leads_to_its_target() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("f");
    fs::write(&p, b"0123456789").unwrap();
    std::os::unix::fs::symlink("f", t.path().join("l")).unwrap();
    let f = open_existing_for_write(&t.path().join("l"), &|_| Ok(()), &missing)
        .unwrap()
        .into_file();
    assert_eq!(f.metadata().unwrap().len(), 10);
    assert_eq!(f.metadata().unwrap().ino(), fs::metadata(&p).unwrap().ino());
    assert_eq!(fs::read(&p).unwrap(), b"0123456789");
}

/// The handle the proof checks names the file without opening it: a writer
/// blocked in `open` on a FIFO (which returns only once a reader opens it)
/// stays blocked.
#[test]
fn the_checked_handle_opens_no_fifo() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("fifo");
    let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: live NUL-terminated string.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let (tx, rx) = std::sync::mpsc::channel();
    let c2 = c.clone();
    let th = std::thread::spawn(move || {
        // Blocks until some reader opens the FIFO.
        // SAFETY: live NUL-terminated string.
        let fd = unsafe { libc::open(c2.as_ptr(), libc::O_WRONLY) };
        tx.send(()).unwrap();
        // SAFETY: fd from open.
        unsafe { libc::close(fd) };
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    let e = open_existing_for_write(&p, &|_| Err(io::Error::other("no")), &|| {
        io::Error::other("gone")
    })
    .unwrap_err();
    assert_eq!(e.to_string(), "no");
    let opened = rx
        .recv_timeout(std::time::Duration::from_millis(300))
        .is_ok();
    // Unblock the writer.
    // SAFETY: live NUL-terminated string.
    let r = unsafe { libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK) };
    let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
    // SAFETY: fd from open.
    unsafe { libc::close(r) };
    th.join().unwrap();
    assert!(!opened, "the FIFO was opened before the proof refused it");
}
