// SPDX-License-Identifier: GPL-3.0-or-later

//! The viewer's hex editor (manual 3.8.6): editing the visible page in Hex
//! mode, its keys, and saving in place only while the file is still the
//! one that was read.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use tzw_core::input::History;
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::viewer::{Charset, EditArea, Mode, Outcome, SaveHooks, Viewer};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// 100 bytes 0x00..0x63 (6 full rows and a short last row of 4).
fn data() -> Vec<u8> {
    (0u8..100).collect()
}

fn file(dir: &Path, name: &str, data: &[u8]) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, data).unwrap();
    p
}

/// A viewer on `data` in Hex mode, 78 x `rows`.
fn hex_viewer(dir: &Path, data: &[u8], rows: usize) -> (PathBuf, Viewer) {
    let p = file(dir, "f", data);
    let v = hex_on(&p, rows);
    (p, v)
}

fn hex_on(p: &Path, rows: usize) -> Viewer {
    let mut v = Viewer::open(p).unwrap();
    v.set_size(78, rows);
    v.set_mode(Mode::Hex);
    v
}

fn k(code: KeyCode) -> Key {
    Key::plain(code)
}

fn press(v: &mut Viewer, keys: &[Key]) -> Vec<Outcome> {
    let mut h = History::default();
    keys.iter()
        .flat_map(|&key| v.handle_key(key, &mut h))
        .collect()
}

fn typ(v: &mut Viewer, s: &str) -> Vec<Outcome> {
    let mut h = History::default();
    s.chars()
        .flat_map(|c| v.handle_key(Key::char(c), &mut h))
        .collect()
}

fn edit(v: &mut Viewer) {
    typ(v, "e");
    assert!(v.is_editing(), "E starts the editor: {:?}", v.message());
}

fn cursor(v: &Viewer) -> usize {
    v.hex_edit().unwrap().cursor()
}

// ---------------------------------------------------------------------------
// Starting
// ---------------------------------------------------------------------------

#[test]
fn e_in_hex_mode_edits_the_visible_page_from_its_top_row() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 3);
    press(&mut v, &[k(KeyCode::Down)]);
    assert_eq!(v.top(), 16);
    edit(&mut v);
    let e = v.hex_edit().unwrap();
    assert_eq!(e.cursor(), 16);
    assert_eq!(e.area(), EditArea::Hex);
    assert!(!e.half());
    assert_eq!(e.changed_count(), 0);
    assert_eq!(v.edit_range(), Some((16, 64)));
}

#[test]
fn e_outside_hex_mode_is_unchanged() {
    let t = tempfile::tempdir().unwrap();
    let p = file(t.path(), "f", b"plain text\n");
    let mut v = Viewer::open(&p).unwrap();
    assert_eq!(v.mode(), Mode::Alpha);
    let out = typ(&mut v, "e");
    assert!(out.contains(&Outcome::Beep));
    assert_eq!(v.message(), Some("Edit: not available in this version"));
    assert!(!v.is_editing());
    for m in ['d', 'j', 'w'] {
        let mut v = Viewer::open(&p).unwrap();
        typ(&mut v, &m.to_string());
        typ(&mut v, "E");
        assert!(!v.is_editing());
        assert_eq!(v.message(), Some("Edit: not available in this version"));
    }
}

#[test]
fn an_archive_listing_is_not_editable() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 4);
    v.set_shown_path("/x/a.zip".into());
    let out = typ(&mut v, "e");
    assert!(out.contains(&Outcome::Beep));
    assert!(!v.is_editing());
    assert!(v.message().unwrap().contains("archive listing"));
}

#[test]
fn an_empty_file_is_not_editable() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), b"", 4);
    let out = typ(&mut v, "e");
    assert!(out.contains(&Outcome::Beep));
    assert!(!v.is_editing());
    assert!(v.message().unwrap().contains("empty"));
}

#[test]
fn a_file_changed_on_disk_is_not_editable_until_reloaded() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 4);
    fs::write(&p, [1u8; 120]).unwrap();
    let out = typ(&mut v, "e");
    assert!(out.contains(&Outcome::Beep));
    assert!(!v.is_editing());
    assert!(
        v.message().unwrap().contains("changed"),
        "{:?}",
        v.message()
    );
    press(&mut v, &[k(KeyCode::F(3))]);
    edit(&mut v);
}

#[test]
fn a_replaced_path_is_not_editable() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 4);
    let other = file(t.path(), "g", &data());
    fs::rename(&other, &p).unwrap();
    typ(&mut v, "e");
    assert!(!v.is_editing());
    assert!(
        v.message().unwrap().contains("changed"),
        "{:?}",
        v.message()
    );
}

// ---------------------------------------------------------------------------
// Typing
// ---------------------------------------------------------------------------

#[test]
fn two_hex_digits_replace_the_byte_and_advance() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 4);
    edit(&mut v);
    typ(&mut v, "a");
    let e = v.hex_edit().unwrap();
    assert!(e.half());
    assert_eq!(e.cursor(), 0);
    // The high nibble is replaced at once.
    assert_eq!(v.edit_byte(0), Some(0xA0));
    typ(&mut v, "B");
    let e = v.hex_edit().unwrap();
    assert!(!e.half());
    assert_eq!(e.cursor(), 1);
    assert_eq!(v.edit_byte(0), Some(0xAB));
    assert!(e.is_changed(0));
    assert!(!e.is_changed(1));
    // Shifted letters count too.
    press(
        &mut v,
        &[
            Key::new(
                KeyCode::Char('F'),
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            ),
            Key::char('0'),
        ],
    );
    assert_eq!(v.edit_byte(1), Some(0xF0));
    assert_eq!(cursor(&v), 2);
}

#[test]
fn a_non_hex_character_in_the_hex_area_beeps() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 4);
    edit(&mut v);
    let out = typ(&mut v, "g");
    assert!(out.contains(&Outcome::Beep));
    assert_eq!(v.hex_edit().unwrap().changed_count(), 0);
    assert_eq!(cursor(&v), 0);
}

#[test]
fn typing_the_original_value_is_no_change() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 4);
    edit(&mut v);
    typ(&mut v, "00");
    assert_eq!(v.hex_edit().unwrap().changed_count(), 0);
    press(&mut v, &[k(KeyCode::Left)]);
    typ(&mut v, "1");
    assert_eq!(v.hex_edit().unwrap().changed_count(), 1);
    typ(&mut v, "1");
    press(&mut v, &[k(KeyCode::Left)]);
    typ(&mut v, "00");
    assert_eq!(v.hex_edit().unwrap().changed_count(), 0);
}

#[test]
fn a_half_typed_byte_keeps_its_new_high_nibble_when_the_cursor_moves() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &[0x12; 40], 2);
    edit(&mut v);
    for key in [KeyCode::Tab, KeyCode::Right, KeyCode::Down, KeyCode::Home] {
        typ(&mut v, "9");
        assert!(v.hex_edit().unwrap().half());
        press(&mut v, &[k(key)]);
        assert!(!v.hex_edit().unwrap().half(), "{key:?} ends the byte");
        if v.hex_edit().unwrap().area() == EditArea::Text {
            press(&mut v, &[k(KeyCode::Tab)]);
        }
    }
    assert_eq!(v.edit_byte(0), Some(0x92));
    // The next digit starts a new byte.
    press(&mut v, &[k(KeyCode::Home)]);
    typ(&mut v, "3");
    assert_eq!(v.edit_byte(0), Some(0x32));
}

#[test]
fn the_text_area_takes_characters_of_one_byte() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 4);
    edit(&mut v);
    press(&mut v, &[k(KeyCode::Tab)]);
    assert_eq!(v.hex_edit().unwrap().area(), EditArea::Text);
    typ(&mut v, "Hi");
    assert_eq!(v.edit_byte(0), Some(b'H'));
    assert_eq!(v.edit_byte(1), Some(b'i'));
    assert_eq!(cursor(&v), 2);
    // UTF-8: only ASCII is one byte.
    let out = typ(&mut v, "ä");
    assert!(out.contains(&Outcome::Beep));
    assert_eq!(v.edit_byte(2), Some(2));
    assert_eq!(cursor(&v), 2);
}

#[test]
fn single_byte_charsets_take_their_characters() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 4);
    v.set_charset(Charset::Latin1);
    edit(&mut v);
    press(&mut v, &[k(KeyCode::Tab)]);
    typ(&mut v, "ä");
    assert_eq!(v.edit_byte(0), Some(0xE4));
    assert!(typ(&mut v, "€").contains(&Outcome::Beep));
    press(&mut v, &[k(KeyCode::Esc)]);
    v.set_charset(Charset::Windows1252);
    edit(&mut v);
    press(&mut v, &[k(KeyCode::Tab)]);
    typ(&mut v, "€ä");
    assert_eq!(v.edit_byte(0), Some(0x80));
    assert_eq!(v.edit_byte(1), Some(0xE4));
    assert!(typ(&mut v, "→").contains(&Outcome::Beep));
}

#[test]
fn ctrl_and_alt_characters_change_nothing() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 4);
    edit(&mut v);
    press(
        &mut v,
        &[Key::ctrl(KeyCode::Char('a')), Key::alt(KeyCode::Char('b'))],
    );
    assert_eq!(v.hex_edit().unwrap().changed_count(), 0);
    assert!(v.is_editing());
}

// ---------------------------------------------------------------------------
// Moving
// ---------------------------------------------------------------------------

#[test]
fn arrows_home_and_end_stay_on_the_page() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 3);
    press(&mut v, &[k(KeyCode::Down)]);
    edit(&mut v);
    assert_eq!(v.edit_range(), Some((16, 64)));
    press(&mut v, &[k(KeyCode::Left)]);
    assert_eq!(cursor(&v), 16, "no move before the page");
    press(&mut v, &[k(KeyCode::Up)]);
    assert_eq!(cursor(&v), 16);
    press(&mut v, &[k(KeyCode::Right), k(KeyCode::Down)]);
    assert_eq!(cursor(&v), 33);
    press(&mut v, &[k(KeyCode::End)]);
    assert_eq!(cursor(&v), 63);
    press(&mut v, &[k(KeyCode::Right), k(KeyCode::Down)]);
    assert_eq!(cursor(&v), 63, "no move past the page");
    press(&mut v, &[k(KeyCode::Up), k(KeyCode::Left)]);
    assert_eq!(cursor(&v), 46);
    press(&mut v, &[k(KeyCode::Home)]);
    assert_eq!(cursor(&v), 16);
    // Right at the end of a row goes on with the next row.
    for _ in 0..16 {
        press(&mut v, &[k(KeyCode::Right)]);
    }
    assert_eq!(cursor(&v), 32);
    press(&mut v, &[k(KeyCode::Left)]);
    assert_eq!(cursor(&v), 31);
    assert_eq!(v.top(), 16, "the page does not scroll");
}

#[test]
fn the_short_last_row_ends_at_the_last_byte() {
    let t = tempfile::tempdir().unwrap();
    // Rows at 0, 16, ..., 96 (4 bytes); a 3-row window shows 64..100.
    let (_p, mut v) = hex_viewer(t.path(), &data(), 3);
    press(&mut v, &[k(KeyCode::End)]);
    assert_eq!(v.top(), 64);
    edit(&mut v);
    assert_eq!(v.edit_range(), Some((64, 100)));
    press(&mut v, &[k(KeyCode::End)]);
    assert_eq!(cursor(&v), 99);
    press(&mut v, &[k(KeyCode::Right)]);
    assert_eq!(cursor(&v), 99);
    // Down from a column past the short row goes to its last byte.
    press(&mut v, &[k(KeyCode::Up), k(KeyCode::Up)]);
    assert_eq!(cursor(&v), 67);
    for _ in 0..8 {
        press(&mut v, &[k(KeyCode::Right)]);
    }
    assert_eq!(cursor(&v), 75);
    press(&mut v, &[k(KeyCode::Down)]);
    assert_eq!(cursor(&v), 91);
    press(&mut v, &[k(KeyCode::Down)]);
    assert_eq!(cursor(&v), 99);
    // Typing at the last byte stays there: the file never grows.
    typ(&mut v, "FFFF");
    assert_eq!(cursor(&v), 99);
    assert_eq!(v.edit_byte(99), Some(0xFF));
    assert_eq!(v.edit_byte(100), None);
    press(&mut v, &[k(KeyCode::Tab)]);
    typ(&mut v, "xyz");
    assert_eq!(cursor(&v), 99);
    assert_eq!(v.edit_byte(99), Some(b'z'));
}

#[test]
fn tab_switches_areas_and_keeps_the_byte() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 4);
    edit(&mut v);
    press(&mut v, &[k(KeyCode::Right), k(KeyCode::Tab)]);
    assert_eq!(v.hex_edit().unwrap().area(), EditArea::Text);
    assert_eq!(cursor(&v), 1);
    press(&mut v, &[Key::shift(KeyCode::Tab)]);
    assert_eq!(v.hex_edit().unwrap().area(), EditArea::Hex);
    assert_eq!(cursor(&v), 1);
}

#[test]
fn a_smaller_window_keeps_the_cursor_on_the_visible_rows() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 4);
    edit(&mut v);
    press(&mut v, &[k(KeyCode::End)]);
    assert_eq!(cursor(&v), 63);
    typ(&mut v, "77");
    v.set_size(78, 2);
    assert_eq!(v.top(), 0);
    assert_eq!(v.edit_range(), Some((0, 32)));
    assert_eq!(cursor(&v), 31);
    // A change outside the visible rows is kept (and saved).
    assert!(v.hex_edit().unwrap().is_changed(63));
    v.set_size(78, 6);
    assert_eq!(v.top(), 0, "the page stays while editing");
    assert_eq!(v.edit_range(), Some((0, 96)));
}

#[test]
fn a_narrow_window_scrolls_to_the_cursor() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 4);
    v.set_size(30, 4);
    edit(&mut v);
    press(&mut v, &[k(KeyCode::End), k(KeyCode::Tab)]);
    let (_, col) = v.edit_cursor_cell().unwrap();
    assert!(
        col >= v.left() && col < v.left() + 30,
        "col {col} left {}",
        v.left()
    );
    press(&mut v, &[k(KeyCode::Home), k(KeyCode::Tab)]);
    let (_, col) = v.edit_cursor_cell().unwrap();
    assert!(
        col >= v.left() && col < v.left() + 30,
        "col {col} left {}",
        v.left()
    );
}

// ---------------------------------------------------------------------------
// Display data for the renderer
// ---------------------------------------------------------------------------

#[test]
fn rows_show_edited_bytes_marks_and_the_cursor() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 2);
    edit(&mut v);
    typ(&mut v, "41");
    let rows = v.rows_visible(78, 2);
    let text = rows[0].text();
    assert!(text.starts_with("00000000  41 01 02"), "{text}");
    assert!(text.contains("  A"), "{text}");
    // Cells of byte 0: two hex digits and one text cell are marked changed.
    let changed: Vec<usize> = rows[0]
        .cells
        .iter()
        .enumerate()
        .filter(|(_, c)| c.edit.changed)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(changed.len(), 3, "{changed:?}");
    // Cursor on byte 1, high digit, in the hex area; its text cell mirrors.
    let cur: Vec<usize> = rows[0]
        .cells
        .iter()
        .enumerate()
        .filter(|(_, c)| c.edit.cursor)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(cur.len(), 1);
    assert_eq!(rows[0].cells[cur[0]].ch, '0');
    assert_eq!(rows[0].cells[cur[0] + 1].ch, '1');
    let (row, col) = v.edit_cursor_cell().unwrap();
    assert_eq!((row, col), (0, cur[0]));
    assert_eq!(rows[0].cells.iter().filter(|c| c.edit.mirror).count(), 1);
    // Half typed: the cursor is on the low digit.
    typ(&mut v, "5");
    let rows = v.rows_visible(78, 2);
    let cur = rows[0].cells.iter().position(|c| c.edit.cursor).unwrap();
    assert_eq!(rows[0].cells[cur - 1].ch, '5');
    // Text area: the cursor on the text cell, the hex digits mirror.
    press(&mut v, &[k(KeyCode::Tab)]);
    let rows = v.rows_visible(78, 2);
    assert_eq!(rows[0].cells.iter().filter(|c| c.edit.mirror).count(), 2);
    let cur = rows[0].cells.iter().position(|c| c.edit.cursor).unwrap();
    assert_eq!(v.edit_cursor_cell(), Some((0, cur)));
    // Not editing: no marks.
    press(&mut v, &[k(KeyCode::Esc)]);
    let rows = v.rows_visible(78, 2);
    assert!(rows
        .iter()
        .flat_map(|r| &r.cells)
        .all(|c| !c.edit.changed && !c.edit.cursor && !c.edit.mirror));
}

#[test]
fn edit_info_tells_offset_byte_and_character() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), b"\x00ABC", 2);
    assert!(v.edit_info().is_none());
    edit(&mut v);
    press(&mut v, &[k(KeyCode::Right), k(KeyCode::Right)]);
    let i = v.edit_info().unwrap();
    assert_eq!(i.offset, 2);
    assert_eq!(i.byte, b'B');
    assert_eq!(i.ch, 'B');
    assert_eq!(i.changed, 0);
    assert_eq!(i.charset, Charset::Utf8);
    assert!(!i.mask);
    typ(&mut v, "7");
    let i = v.edit_info().unwrap();
    assert_eq!(i.byte, 0x72);
    assert_eq!(i.changed, 1);
}

// ---------------------------------------------------------------------------
// Keys that leave, undo or stay closed
// ---------------------------------------------------------------------------

#[test]
fn f8_undoes_all_unsaved_changes_and_stays() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 4);
    edit(&mut v);
    typ(&mut v, "FFEE1");
    assert_eq!(v.hex_edit().unwrap().changed_count(), 3);
    press(&mut v, &[k(KeyCode::F(8))]);
    let e = v.hex_edit().unwrap();
    assert_eq!(e.changed_count(), 0);
    assert!(!e.half());
    assert_eq!(e.cursor(), 2, "the cursor stays");
    assert_eq!(v.edit_byte(0), Some(0));
    assert!(v.is_editing());
    assert!(v.message().is_some());
    assert_eq!(fs::read(&p).unwrap(), data());
}

#[test]
fn esc_leaves_and_discards_with_a_message() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 4);
    edit(&mut v);
    typ(&mut v, "FF");
    let out = press(&mut v, &[k(KeyCode::Esc)]);
    assert!(!out.contains(&Outcome::Close), "Esc leaves only the editor");
    assert!(!v.is_editing());
    assert_eq!(v.message(), Some("Changes discarded"));
    assert_eq!(fs::read(&p).unwrap(), data());
    assert_eq!(v.rows(78, 1)[0].text().get(10..12), Some("00"));
    // Without changes: no message.
    edit(&mut v);
    press(&mut v, &[k(KeyCode::Esc)]);
    assert!(!v.is_editing());
    assert_eq!(v.message(), None);
}

#[test]
fn no_viewer_key_acts_while_editing() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 2);
    edit(&mut v);
    press(&mut v, &[k(KeyCode::Tab)]);
    // In the text area letters are data, not commands.
    let out = typ(&mut v, "qadjwlmrofbs/\\+- ce");
    assert!(!out.contains(&Outcome::Close));
    assert!(v.is_editing());
    assert_eq!(v.mode(), Mode::Hex);
    assert!(v.prompt().is_none());
    assert!(!v.mask());
    assert_eq!(v.charset(), Charset::Utf8);
    // Function keys and digits with modifiers do nothing either.
    press(&mut v, &[k(KeyCode::Esc)]);
    edit(&mut v);
    let before = v.top();
    let out = press(
        &mut v,
        &[
            k(KeyCode::F(3)),
            k(KeyCode::F(4)),
            k(KeyCode::F(9)),
            Key::ctrl(KeyCode::Char('1')),
            Key::alt(KeyCode::Char('1')),
            Key::ctrl(KeyCode::Char('s')),
            Key::ctrl(KeyCode::Down),
            Key::ctrl(KeyCode::End),
            k(KeyCode::Center),
            k(KeyCode::Backspace),
            k(KeyCode::Delete),
            k(KeyCode::Insert),
        ],
    );
    assert!(!out.contains(&Outcome::Close));
    assert!(v.is_editing());
    assert!(v.prompt().is_none());
    assert_eq!(v.top(), before);
    assert_eq!(v.hex_edit().unwrap().changed_count(), 0);
    // Hex area: letters that are not hex digits beep and do nothing.
    let out = typ(&mut v, "q");
    assert!(out.contains(&Outcome::Beep));
    assert!(v.is_editing());
}

// ---------------------------------------------------------------------------
// Saving
// ---------------------------------------------------------------------------

#[test]
fn enter_saves_exactly_the_changed_bytes() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    press(&mut v, &[k(KeyCode::Down)]);
    edit(&mut v);
    typ(&mut v, "AA");
    press(&mut v, &[k(KeyCode::Right), k(KeyCode::Tab)]);
    typ(&mut v, "Z");
    // Back in the hex area: a half typed byte is saved as it shows.
    press(&mut v, &[k(KeyCode::End), k(KeyCode::Tab)]);
    typ(&mut v, "5");
    let out = press(&mut v, &[k(KeyCode::Enter)]);
    assert!(!out.contains(&Outcome::Beep), "{:?}", v.message());
    assert!(!v.is_editing());
    assert_eq!(v.message(), Some("3 bytes written"));
    let mut want = data();
    want[16] = 0xAA;
    want[18] = b'Z';
    want[63] = 0x5F;
    assert_eq!(fs::read(&p).unwrap(), want);
    // The viewer shows the new bytes, at the same place and mode.
    assert_eq!(v.top(), 16);
    assert_eq!(v.mode(), Mode::Hex);
    assert!(v.rows(78, 1)[0].text().starts_with("00000010  AA 11 5A"));
    assert!(!v.changed_on_disk());
    // And can edit and save again (the new state is the one read).
    edit(&mut v);
    typ(&mut v, "01");
    press(&mut v, &[k(KeyCode::Enter)]);
    assert_eq!(v.message(), Some("1 byte written"));
    want[16] = 0x01;
    assert_eq!(fs::read(&p).unwrap(), want);
}

#[test]
fn enter_without_changes_writes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    let before = fs::metadata(&p).unwrap().modified().unwrap();
    edit(&mut v);
    typ(&mut v, "00");
    press(&mut v, &[k(KeyCode::Enter)]);
    assert!(!v.is_editing());
    assert_eq!(fs::metadata(&p).unwrap().modified().unwrap(), before);
}

#[test]
fn pgdn_and_pgup_save_and_move_a_page() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 2);
    edit(&mut v);
    typ(&mut v, "11");
    press(&mut v, &[k(KeyCode::PgDn)]);
    assert!(!v.is_editing());
    assert_eq!(v.top(), 32);
    assert_eq!(v.message(), Some("1 byte written"));
    assert_eq!(fs::read(&p).unwrap()[0], 0x11);
    edit(&mut v);
    typ(&mut v, "22");
    press(&mut v, &[k(KeyCode::PgUp)]);
    assert!(!v.is_editing());
    assert_eq!(v.top(), 0);
    assert_eq!(fs::read(&p).unwrap()[32], 0x22);
}

#[test]
fn bookmarks_and_search_survive_a_save() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 2);
    press(&mut v, &[k(KeyCode::Down)]);
    press(&mut v, &[Key::ctrl(KeyCode::Char('3'))]);
    press(&mut v, &[k(KeyCode::Home)]);
    edit(&mut v);
    typ(&mut v, "FF");
    press(&mut v, &[k(KeyCode::Enter)]);
    press(&mut v, &[Key::alt(KeyCode::Char('3'))]);
    assert_eq!(v.top(), 16);
}

#[cfg(unix)]
#[test]
fn a_read_only_file_keeps_the_editor_and_the_changes() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).unwrap();
    if fs::OpenOptions::new().write(true).open(&p).is_ok() {
        eprintln!("skipped: running with rights that ignore file modes");
        return;
    }
    edit(&mut v);
    typ(&mut v, "AB");
    let out = press(&mut v, &[k(KeyCode::Enter)]);
    assert!(out.contains(&Outcome::Beep));
    assert!(v.is_editing());
    assert_eq!(v.hex_edit().unwrap().changed_count(), 1);
    let m = v.message().unwrap();
    assert!(m.starts_with("Not saved"), "{m}");
    assert!(m.to_lowercase().contains("permission denied"), "{m}");
    assert_eq!(fs::read(&p).unwrap(), data());
    // PgDn does not move either.
    press(&mut v, &[k(KeyCode::PgDn)]);
    assert!(v.is_editing());
    assert_eq!(v.top(), 0);
}

#[test]
fn a_file_replaced_by_rename_is_refused_and_the_changes_kept() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    edit(&mut v);
    typ(&mut v, "EE");
    let newer = vec![7u8; 100];
    let n = file(t.path(), "new", &newer);
    fs::rename(&n, &p).unwrap();
    let out = press(&mut v, &[k(KeyCode::Enter)]);
    assert!(out.contains(&Outcome::Beep));
    assert!(v.is_editing());
    assert_eq!(v.hex_edit().unwrap().changed_count(), 1);
    assert!(
        v.message().unwrap().contains("changed"),
        "{:?}",
        v.message()
    );
    assert_eq!(fs::read(&p).unwrap(), newer);
}

#[test]
fn a_file_renamed_away_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    edit(&mut v);
    typ(&mut v, "EE");
    let away = t.path().join("away");
    fs::rename(&p, &away).unwrap();
    press(&mut v, &[k(KeyCode::Enter)]);
    assert!(v.is_editing());
    assert!(!p.exists(), "no file is created");
    assert_eq!(fs::read(&away).unwrap(), data());
}

#[test]
fn a_grown_or_truncated_file_is_refused() {
    for new_len in [120usize, 50, 0] {
        let t = tempfile::tempdir().unwrap();
        let (p, mut v) = hex_viewer(t.path(), &data(), 3);
        edit(&mut v);
        typ(&mut v, "EE");
        let f = fs::OpenOptions::new().write(true).open(&p).unwrap();
        f.set_len(new_len as u64).unwrap();
        drop(f);
        let out = press(&mut v, &[k(KeyCode::Enter)]);
        assert!(out.contains(&Outcome::Beep), "len {new_len}");
        assert!(v.is_editing());
        assert_eq!(v.hex_edit().unwrap().changed_count(), 1);
        assert!(v.message().unwrap().contains("changed"));
        assert_eq!(fs::metadata(&p).unwrap().len(), new_len as u64);
        assert!(fs::read(&p).unwrap().iter().all(|&b| b != 0xEE));
    }
}

#[test]
fn a_file_rewritten_in_place_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    edit(&mut v);
    typ(&mut v, "EE");
    // Same size, other content, written through the same inode.
    let f = fs::OpenOptions::new().write(true).open(&p).unwrap();
    use std::os::unix::fs::FileExt;
    f.write_all_at(&[9u8; 100], 0).unwrap();
    drop(f);
    press(&mut v, &[k(KeyCode::Enter)]);
    assert!(v.is_editing());
    assert!(v.message().unwrap().contains("changed"));
    assert_eq!(fs::read(&p).unwrap(), vec![9u8; 100]);
}

#[test]
fn a_file_viewed_through_a_symlink_is_saved_to_its_target() {
    let t = tempfile::tempdir().unwrap();
    let target = file(t.path(), "target", &data());
    let link = t.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let mut v = hex_on(&link, 3);
    edit(&mut v);
    typ(&mut v, "AB");
    press(&mut v, &[k(KeyCode::Enter)]);
    assert_eq!(v.message(), Some("1 byte written"));
    assert!(fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read(&target).unwrap()[0], 0xAB);
}

#[test]
fn a_symlink_pointed_elsewhere_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let target = file(t.path(), "target", &data());
    let other = file(t.path(), "other", &data());
    let link = t.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let mut v = hex_on(&link, 3);
    edit(&mut v);
    typ(&mut v, "AB");
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&other, &link).unwrap();
    press(&mut v, &[k(KeyCode::Enter)]);
    assert!(v.is_editing());
    assert!(v.message().unwrap().contains("changed"));
    assert_eq!(fs::read(&target).unwrap(), data());
    assert_eq!(fs::read(&other).unwrap(), data());
}

#[test]
fn a_path_now_a_link_to_the_same_file_still_saves() {
    // The path now a link to the very file that was read: that is still
    // the same file, so the save goes through.
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    edit(&mut v);
    typ(&mut v, "AB");
    let real = t.path().join("real");
    fs::rename(&p, &real).unwrap();
    std::os::unix::fs::symlink(&real, &p).unwrap();
    press(&mut v, &[k(KeyCode::Enter)]);
    assert_eq!(v.message(), Some("1 byte written"));
    assert_eq!(fs::read(&real).unwrap()[0], 0xAB);
}

#[test]
fn a_hard_link_shares_the_change() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    let other = t.path().join("hard");
    fs::hard_link(&p, &other).unwrap();
    edit(&mut v);
    typ(&mut v, "AB");
    press(&mut v, &[k(KeyCode::Enter)]);
    assert_eq!(fs::read(&other).unwrap()[0], 0xAB, "written in place");
}

static FAIL_AFTER: AtomicUsize = AtomicUsize::new(0);

/// Writes at most one byte per call and fails once `FAIL_AFTER` bytes
/// were written.
fn failing_write(f: &fs::File, buf: &[u8], off: u64) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    let left = FAIL_AFTER.load(Ordering::SeqCst);
    if left == 0 {
        return Err(io::Error::from_raw_os_error(libc::ENOSPC));
    }
    FAIL_AFTER.store(left - 1, Ordering::SeqCst);
    f.write_at(&buf[..1], off)
}

fn failing_fsync(_f: &fs::File) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::EIO))
}

#[test]
fn a_partial_write_reports_the_count_and_keeps_the_rest() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    v.set_save_hooks(SaveHooks {
        write_at: failing_write,
        ..SaveHooks::default()
    });
    edit(&mut v);
    typ(&mut v, "AABBCC");
    press(&mut v, &[k(KeyCode::Right)]);
    typ(&mut v, "DD");
    FAIL_AFTER.store(2, Ordering::SeqCst);
    let out = press(&mut v, &[k(KeyCode::Enter)]);
    assert!(out.contains(&Outcome::Beep));
    assert!(v.is_editing());
    let m = v.message().unwrap().to_string();
    assert!(m.contains("2 of 4 bytes written"), "{m}");
    let e = v.hex_edit().unwrap();
    assert_eq!(e.changed_count(), 2, "the unwritten changes stay");
    assert!(e.is_changed(2) && e.is_changed(4));
    let on_disk = fs::read(&p).unwrap();
    assert_eq!(&on_disk[..5], &[0xAA, 0xBB, 2, 3, 4]);
    // A second try writes the rest (the file is the one written to).
    FAIL_AFTER.store(100, Ordering::SeqCst);
    press(&mut v, &[k(KeyCode::Enter)]);
    assert!(!v.is_editing(), "{:?}", v.message());
    assert_eq!(v.message(), Some("2 bytes written"));
    assert_eq!(&fs::read(&p).unwrap()[..5], &[0xAA, 0xBB, 0xCC, 3, 0xDD]);
}

#[test]
fn a_failed_flush_is_not_reported_as_success() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 3);
    v.set_save_hooks(SaveHooks {
        fsync: failing_fsync,
        ..SaveHooks::default()
    });
    edit(&mut v);
    typ(&mut v, "AA");
    let out = press(&mut v, &[k(KeyCode::Enter)]);
    assert!(out.contains(&Outcome::Beep));
    assert!(v.is_editing());
    let m = v.message().unwrap();
    assert!(m.starts_with("Written, but flushing"), "{m}");
    assert!(m.contains("may be lost in a crash"), "{m}");
    assert!(
        m.contains("Input/output error") || m.contains("os error 5"),
        "{m}"
    );
    assert!(out.contains(&Outcome::Written));
}

// ---------------------------------------------------------------------------
// Review fixes
// ---------------------------------------------------------------------------

fn set_mtime(p: &Path, t: std::time::SystemTime) {
    fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

#[test]
fn a_rewrite_at_the_edited_offset_with_the_time_restored_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    let m = fs::metadata(&p).unwrap().modified().unwrap();
    edit(&mut v);
    typ(&mut v, "EE");
    {
        use std::os::unix::fs::FileExt;
        let f = fs::OpenOptions::new().write(true).open(&p).unwrap();
        f.write_all_at(&[9u8; 100], 0).unwrap();
    }
    set_mtime(&p, m);
    assert_eq!(fs::metadata(&p).unwrap().modified().unwrap(), m);
    press(&mut v, &[k(KeyCode::Enter)]);
    assert!(v.is_editing(), "{:?}", v.message());
    assert!(v.message().unwrap().contains("changed"));
    assert_eq!(fs::read(&p).unwrap(), vec![9u8; 100]);
}

#[test]
fn a_new_time_alone_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    edit(&mut v);
    typ(&mut v, "EE");
    let m = fs::metadata(&p).unwrap().modified().unwrap();
    set_mtime(&p, m - std::time::Duration::from_secs(3600));
    press(&mut v, &[k(KeyCode::Enter)]);
    assert!(v.is_editing());
    assert!(v.message().unwrap().contains("changed"));
    assert_eq!(fs::read(&p).unwrap(), data());
}

thread_local! {
    static SWAP: std::cell::RefCell<Option<(PathBuf, PathBuf)>> =
        const { std::cell::RefCell::new(None) };
    static WRITES: std::cell::RefCell<Vec<(u64, usize)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Renames the prepared file over the path, between the check and the
/// open.
fn swap_before_open(_p: &Path) {
    SWAP.with(|s| {
        if let Some((from, to)) = s.borrow_mut().take() {
            fs::rename(from, to).unwrap();
        }
    });
}

#[test]
fn a_file_swapped_in_after_the_check_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    v.set_save_hooks(SaveHooks {
        before_open: swap_before_open,
        ..SaveHooks::default()
    });
    edit(&mut v);
    typ(&mut v, "EE");
    let other = file(t.path(), "other", &data());
    SWAP.with(|s| *s.borrow_mut() = Some((other, p.clone())));
    let out = press(&mut v, &[k(KeyCode::Enter)]);
    assert!(out.contains(&Outcome::Beep));
    assert!(v.is_editing());
    assert!(
        v.message().unwrap().contains("changed"),
        "{:?}",
        v.message()
    );
    assert_eq!(fs::read(&p).unwrap(), data());
}

#[test]
fn a_fifo_swapped_in_after_the_check_is_not_opened() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 3);
    v.set_save_hooks(SaveHooks {
        before_open: swap_before_open,
        ..SaveHooks::default()
    });
    edit(&mut v);
    typ(&mut v, "EE");
    let fifo = t.path().join("fifo");
    let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a valid NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    SWAP.with(|s| *s.borrow_mut() = Some((fifo, p.clone())));
    press(&mut v, &[k(KeyCode::Enter)]);
    assert!(v.is_editing());
    // Refused by the status of the O_PATH handle, not by an open of the
    // FIFO (which would fail with "No such device or address").
    assert!(
        v.message().unwrap().contains("changed"),
        "{:?}",
        v.message()
    );
}

fn recording_write(f: &fs::File, buf: &[u8], off: u64) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    WRITES.with(|w| w.borrow_mut().push((off, buf.len())));
    f.write_at(buf, off)
}

#[test]
fn only_the_runs_of_changed_bytes_are_written() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 3);
    v.set_save_hooks(SaveHooks {
        write_at: recording_write,
        ..SaveHooks::default()
    });
    press(&mut v, &[k(KeyCode::Down)]);
    edit(&mut v);
    typ(&mut v, "AA");
    press(&mut v, &[k(KeyCode::Right)]);
    typ(&mut v, "BBCC");
    press(&mut v, &[k(KeyCode::End)]);
    typ(&mut v, "55");
    WRITES.with(|w| w.borrow_mut().clear());
    press(&mut v, &[k(KeyCode::Enter)]);
    assert_eq!(v.message(), Some("4 bytes written"));
    assert_eq!(
        WRITES.with(|w| w.borrow().clone()),
        [(16, 1), (18, 2), (63, 1)]
    );
}

#[test]
fn the_message_counts_changes_no_longer_on_the_screen() {
    let t = tempfile::tempdir().unwrap();
    let (p, mut v) = hex_viewer(t.path(), &data(), 4);
    edit(&mut v);
    typ(&mut v, "11");
    press(&mut v, &[k(KeyCode::End)]);
    typ(&mut v, "77");
    v.set_size(78, 2);
    let i = v.edit_info().unwrap();
    assert_eq!((i.changed, i.off_screen), (2, 1));
    press(&mut v, &[k(KeyCode::Enter)]);
    assert_eq!(v.message(), Some("2 bytes written (1 not on the screen)"));
    assert_eq!(fs::read(&p).unwrap()[63], 0x77);
}

#[test]
fn leaving_puts_the_window_right_again() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 3);
    press(&mut v, &[k(KeyCode::End)]);
    assert_eq!(v.top(), 64);
    edit(&mut v);
    v.set_size(78, 6);
    assert_eq!(v.top(), 64);
    press(&mut v, &[k(KeyCode::Esc)]);
    assert_eq!(v.top(), 16, "the last page fills the window again");
}

#[test]
fn control_characters_cannot_be_typed() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 3);
    edit(&mut v);
    press(&mut v, &[k(KeyCode::Tab)]);
    let out = typ(&mut v, "\u{7f}");
    assert!(out.contains(&Outcome::Beep));
    assert_eq!(v.message(), Some("U+007F cannot be typed"));
    assert_eq!(v.hex_edit().unwrap().changed_count(), 0);
}

#[test]
fn typing_over_the_last_byte_again_beeps() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 3);
    edit(&mut v);
    press(&mut v, &[k(KeyCode::End)]);
    assert!(!typ(&mut v, "AB").contains(&Outcome::Beep));
    assert!(typ(&mut v, "C").contains(&Outcome::Beep));
    press(&mut v, &[k(KeyCode::Left), k(KeyCode::Tab)]);
    assert!(!typ(&mut v, "xy").contains(&Outcome::Beep));
    assert!(typ(&mut v, "z").contains(&Outcome::Beep));
}

#[test]
fn esc_after_a_partial_write_says_what_was_written() {
    let t = tempfile::tempdir().unwrap();
    let (_p, mut v) = hex_viewer(t.path(), &data(), 3);
    v.set_save_hooks(SaveHooks {
        write_at: failing_write,
        ..SaveHooks::default()
    });
    edit(&mut v);
    typ(&mut v, "AABB");
    FAIL_AFTER.store(1, Ordering::SeqCst);
    let out = press(&mut v, &[k(KeyCode::Enter)]);
    assert!(out.contains(&Outcome::Written), "{out:?}");
    press(&mut v, &[k(KeyCode::Esc)]);
    assert_eq!(
        v.message(),
        Some("Changes discarded (1 byte was already written)")
    );
}
