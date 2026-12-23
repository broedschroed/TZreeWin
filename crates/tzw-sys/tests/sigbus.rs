// SPDX-License-Identifier: GPL-3.0-or-later
// On macOS, MAP_PRIVATE truncation does not trigger SIGBUS (pages stay as
// anonymous memory). These tests rely on Linux's SIGBUS-on-truncation behavior.
#![cfg(target_os = "linux")]

//! The contract of the `SIGBUS` backstop: a read past the end of a
//! truncated file inside a registered range reads zeros and marks the
//! slot; a fault anywhere else still ends the process with `SIGBUS`, as it
//! would without the handler.

use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::process::ExitStatusExt;
use std::process::Command;
use std::time::{Duration, Instant};

use tzw_sys::sigbus;

/// The page size of this system (4 KiB, 16 KiB, 64 KiB …).
fn page() -> usize {
    // SAFETY: a plain query.
    let p = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    assert!(p > 0);
    p as usize
}

/// Maps `len` bytes of `f` read-only (the caller unmaps or leaks it).
fn map(f: &fs::File, len: usize) -> *const u8 {
    // SAFETY: a fresh private read-only map of an open file.
    let p = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            f.as_raw_fd(),
            0,
        )
    };
    assert_ne!(p, libc::MAP_FAILED);
    p as *const u8
}

/// A file of three pages, mapped, then truncated to ten bytes.
fn truncated_map(dir: &std::path::Path) -> (fs::File, *const u8, usize) {
    let p = dir.join("f");
    fs::write(&p, vec![b'x'; 3 * page()]).unwrap();
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&p)
        .unwrap();
    let len = 3 * page();
    let at = map(&f, len);
    f.set_len(10).unwrap();
    (f, at, len)
}

#[test]
fn a_read_past_the_end_inside_a_registered_range_reads_zeros() {
    let t = tempfile::tempdir().unwrap();
    let (_f, at, len) = truncated_map(t.path());
    sigbus::install();
    let slot = sigbus::register(at as usize, len).expect("a free slot");
    assert!(!sigbus::was_hit(slot));
    // SAFETY: inside the map; the page past the end is replaced by the
    // handler.
    let b = unsafe { std::ptr::read_volatile(at.add(2 * page() + 5)) };
    assert_eq!(b, 0);
    assert!(sigbus::was_hit(slot));
    // SAFETY: inside the map, before the new end.
    assert_eq!(unsafe { std::ptr::read_volatile(at.add(3)) }, b'x');
    sigbus::unregister(slot);
    // The freed slot is taken again, without the old hit.
    let again = sigbus::register(at as usize, len).expect("a free slot");
    assert_eq!(again, slot);
    assert!(!sigbus::was_hit(again));
    sigbus::unregister(again);
    // SAFETY: the map is ours and no longer registered or used.
    unsafe { libc::munmap(at as *mut libc::c_void, len) };
}

/// Runs in a child process (see the test below): reads past the end of a
/// truncated map that is not registered, with the handler installed and
/// another range registered, in the parent's directory `dir`. It must not
/// return.
fn fault_outside_every_registered_range(dir: &std::path::Path) {
    // No core dump of the expected crash.
    #[cfg(target_os = "linux")]
    // SAFETY: a plain prctl on this process.
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0)
    };
    #[cfg(target_os = "macos")]
    // SAFETY: set RLIMIT_CORE to 0 to suppress core dump.
    unsafe {
        let lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &lim);
    };
    let other = fs::File::open(std::env::current_exe().unwrap()).unwrap();
    let other_at = map(&other, page());
    sigbus::install();
    sigbus::register(other_at as usize, page()).expect("a free slot");
    let (_f, at, _) = truncated_map(dir);
    // SAFETY: inside the map; past the new end this raises SIGBUS, which
    // must end the process.
    let b = unsafe { std::ptr::read_volatile(at.add(2 * page() + 5)) };
    println!("survived the fault, read {b}");
}

#[test]
fn a_fault_outside_every_registered_range_still_ends_the_process() {
    const CHILD: &str = "TZW_SIGBUS_CHILD";
    if let Some(dir) = std::env::var_os(CHILD) {
        fault_outside_every_registered_range(std::path::Path::new(&dir));
        return;
    }
    // The child's file lives here: the child is killed before it could
    // clean up.
    let t = tempfile::tempdir().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_fault_outside_every_registered_range_still_ends_the_process",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, t.path())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if start.elapsed() > Duration::from_secs(30) {
            child.kill().unwrap();
            child.wait().unwrap();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let status = status.expect("the faulting child hung instead of ending");
    assert_eq!(status.signal(), Some(libc::SIGBUS), "{status:?}");
}
