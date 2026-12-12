// SPDX-License-Identifier: GPL-3.0-or-later

//! The SIGBUS backstop protects a bounded number of open maps; past that,
//! opening is refused instead of mapping without protection. (A separate
//! test binary: it holds every slot while it runs.)

use std::fs;

use tzw_core::viewer::Viewer;

#[test]
fn opening_more_maps_than_protected_slots_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("f");
    fs::write(&p, b"data").unwrap();
    let mut open = Vec::new();
    let err = loop {
        match Viewer::open(&p) {
            Ok(v) => open.push(v),
            Err(e) => break e,
        }
        assert!(open.len() <= 10_000, "never refused");
    };
    assert!(!open.is_empty());
    assert!(err.to_string().contains("too many open viewers"), "{err}");
    // Closing one makes room again.
    open.pop();
    assert!(Viewer::open(&p).is_ok());
}
