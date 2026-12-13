// SPDX-License-Identifier: GPL-3.0-or-later

//! Marked history entries (manual 3.6).

use tzw_core::input::{History, HISTORY_CAP};

#[test]
fn marked_entries_never_roll_off_also_after_a_reload() {
    let mut h = History::default();
    h.push("keep me");
    h.toggle_mark("keep me");
    h.push("bookmarked");
    assert!(h.toggle_bookmark("bookmarked", 'B'));
    for i in 0..HISTORY_CAP + 5 {
        h.push(&format!("e{i}"));
    }
    assert_eq!(h.entries().len(), HISTORY_CAP + 2);
    assert_eq!(h.entries()[..2], ["keep me", "bookmarked"]);

    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("list");
    h.save(&file).unwrap();
    let mut back = History::load(&file);
    assert_eq!(back.entries(), h.entries());
    assert_eq!(back.mark_of("keep me"), Some(None));
    assert_eq!(back.bookmarked('b'), Some("bookmarked"));

    // Unmarked again, the oldest ones roll off.
    back.toggle_mark("keep me");
    assert_eq!(back.entries().len(), HISTORY_CAP + 1);
    assert_eq!(back.entries()[0], "bookmarked");
    back.toggle_mark("bookmarked");
    assert_eq!(back.entries().len(), HISTORY_CAP);
    back.save(&file).unwrap();
    assert!(!t.path().join("list.marks").exists());
}
