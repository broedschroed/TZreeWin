// SPDX-License-Identifier: GPL-3.0-or-later

use tzw_core::input::{History, InputLine, HISTORY_CAP, MAX_INPUT_CHARS};

fn line(s: &str) -> InputLine {
    let mut l = InputLine::default();
    l.set(s);
    l
}

#[test]
fn set_puts_cursor_at_end_in_chars() {
    let l = line("aä€");
    assert_eq!(l.cursor, 3);
}

#[test]
fn insert_at_cursor_multibyte() {
    let mut l = line("aä€b");
    l.left();
    l.left();
    l.insert('X');
    assert_eq!(l.text, "aäX€b");
    assert_eq!(l.cursor, 3);
}

#[test]
fn backspace_multibyte() {
    let mut l = line("ä€x");
    l.left();
    l.backspace();
    assert_eq!(l.text, "äx");
    assert_eq!(l.cursor, 1);
    l.home();
    l.backspace();
    assert_eq!(l.text, "äx");
    assert_eq!(l.cursor, 0);
}

#[test]
fn delete_multibyte() {
    let mut l = line("ä€x");
    l.home();
    l.right();
    l.delete();
    assert_eq!(l.text, "äx");
    assert_eq!(l.cursor, 1);
    l.end();
    l.delete();
    assert_eq!(l.text, "äx");
}

#[test]
fn arrows_home_end_clamp() {
    let mut l = line("a€");
    l.right();
    assert_eq!(l.cursor, 2);
    l.home();
    assert_eq!(l.cursor, 0);
    l.left();
    assert_eq!(l.cursor, 0);
    l.end();
    assert_eq!(l.cursor, 2);
}

#[test]
fn kill_to_end_and_start_and_clear() {
    let mut l = line("aä€b");
    l.left();
    l.left();
    l.kill_to_end();
    assert_eq!(l.text, "aä");
    assert_eq!(l.cursor, 2);
    l.left();
    l.kill_to_start();
    assert_eq!(l.text, "ä");
    assert_eq!(l.cursor, 0);
    l.clear();
    assert_eq!(l.text, "");
    assert_eq!(l.cursor, 0);
}

#[test]
fn word_movement_uses_manual_delimiters() {
    let mut l = line("ab/cd.ef gh");
    l.home();
    l.word_right();
    assert_eq!(l.cursor, 3);
    l.word_right();
    assert_eq!(l.cursor, 6);
    l.word_right();
    assert_eq!(l.cursor, 9);
    l.word_right();
    assert_eq!(l.cursor, 11);
    l.word_right();
    assert_eq!(l.cursor, 11);
    l.word_left();
    assert_eq!(l.cursor, 9);
    l.word_left();
    assert_eq!(l.cursor, 6);
    l.word_left();
    assert_eq!(l.cursor, 3);
    l.word_left();
    assert_eq!(l.cursor, 0);
    l.word_left();
    assert_eq!(l.cursor, 0);
}

#[test]
fn overwrite_mode_replaces_char() {
    let mut l = line("a€c");
    l.home();
    assert!(!l.overwrite);
    l.toggle_overwrite();
    assert!(l.overwrite);
    l.insert('X');
    l.insert('ä');
    assert_eq!(l.text, "Xäc");
    assert_eq!(l.cursor, 2);
    l.end();
    l.insert('d');
    assert_eq!(l.text, "Xäcd");
}

#[test]
fn input_is_limited_to_1024_chars() {
    let mut l = InputLine::default();
    for _ in 0..(MAX_INPUT_CHARS + 10) {
        l.insert('€');
    }
    assert_eq!(l.text.chars().count(), 1024);
    l.set(&"x".repeat(2000));
    assert_eq!(l.text.chars().count(), 1024);
    assert_eq!(l.cursor, 1024);
}

#[test]
fn history_up_down_navigation() {
    let mut h = History::default();
    h.push("one");
    h.push("two");
    h.push("three");
    assert_eq!(h.prev(), Some("three"));
    assert_eq!(h.prev(), Some("two"));
    assert_eq!(h.prev(), Some("one"));
    assert_eq!(h.prev(), None);
    assert_eq!(h.next(), Some("two"));
    assert_eq!(h.next(), Some("three"));
    assert_eq!(h.next(), None);
    assert_eq!(h.prev(), Some("three"));
}

#[test]
fn history_duplicates_move_to_newest() {
    let mut h = History::default();
    h.push("a");
    h.push("b");
    h.push("a");
    assert_eq!(h.entries(), ["b", "a"]);
    h.push("a");
    assert_eq!(h.entries(), ["b", "a"]);
}

#[test]
fn history_rejects_empty_and_newlines() {
    let mut h = History::default();
    h.push("");
    h.push("a\nb");
    h.push("a\rb");
    assert!(h.entries().is_empty());
}

#[test]
fn history_recent_is_f3() {
    let mut h = History::default();
    assert_eq!(h.recent(), None);
    h.push("x");
    h.push("y");
    assert_eq!(h.recent(), Some("y"));
}

#[test]
fn history_cap_drops_oldest() {
    let mut h = History::default();
    for i in 0..(HISTORY_CAP + 5) {
        h.push(&format!("e{i}"));
    }
    assert_eq!(h.entries().len(), 64);
    assert_eq!(h.entries()[0], "e5");
}

#[test]
fn push_resets_browse_position() {
    let mut h = History::default();
    h.push("a");
    h.push("b");
    assert_eq!(h.prev(), Some("b"));
    h.push("c");
    assert_eq!(h.prev(), Some("c"));
}

#[test]
fn history_remove_entry() {
    let mut h = History::default();
    h.push("a");
    h.push("b");
    assert!(h.remove("a"));
    assert!(!h.remove("a"));
    assert_eq!(h.entries(), ["b"]);
}

#[test]
fn history_persistence_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub").join("history.txt");
    let mut h = History::default();
    h.push("ä€ one");
    h.push("two");
    h.save(&path).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "ä€ one\ntwo\n");
    let loaded = History::load(&path);
    assert_eq!(loaded.entries(), ["ä€ one", "two"]);
}

#[test]
fn history_load_missing_or_garbage_is_tolerant() {
    let dir = tempfile::tempdir().unwrap();
    let missing = History::load(&dir.path().join("none.txt"));
    assert!(missing.entries().is_empty());

    let bad = dir.path().join("bad.txt");
    std::fs::write(&bad, b"ok\n\n\xff\xfe\nok\nlast\r\n").unwrap();
    let h = History::load(&bad);
    assert!(h.entries().is_empty());

    let dup = dir.path().join("dup.txt");
    std::fs::write(&dup, "a\n\nb\na\nc\r\n").unwrap();
    assert_eq!(History::load(&dup).entries(), ["b", "a", "c"]);
}

#[test]
fn end_browse_restarts_at_newest() {
    let mut h = History::default();
    h.push("a");
    h.push("b");
    assert_eq!(h.prev(), Some("b"));
    assert_eq!(h.prev(), Some("a"));
    h.end_browse();
    assert_eq!(h.prev(), Some("b"));
}
