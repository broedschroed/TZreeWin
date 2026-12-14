// SPDX-License-Identifier: GPL-3.0-or-later

//! The viewer's character sets: UTF-8, Latin-1, Windows-1252.

use std::fs;

use tzw_core::input::History;
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::viewer::{Charset, Mode, Outcome, SearchKind, SearchSpec, Viewer};

fn open(data: &[u8]) -> (tempfile::TempDir, Viewer) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("f");
    fs::write(&p, data).unwrap();
    let mut v = Viewer::open(&p).unwrap();
    v.set_mode(Mode::Alpha);
    (t, v)
}

fn press(v: &mut Viewer, code: KeyCode, mods: Mods) -> Vec<Outcome> {
    v.handle_key(Key { code, mods }, &mut History::default())
}

fn c(v: &mut Viewer) -> Vec<Outcome> {
    press(v, KeyCode::Char('c'), Mods::default())
}

fn first_row(v: &Viewer) -> String {
    v.rows(78, 5)[0].text()
}

/// `Ärger 5€` in Windows-1252.
const CP1252: &[u8] = b"\xC4rger 5\x80\n";

#[test]
fn c_cycles_the_three_charsets() {
    let (_t, mut v) = open(CP1252);
    assert_eq!(v.charset(), Charset::Utf8);
    assert_eq!(first_row(&v), "\u{FFFD}rger 5\u{FFFD}");
    c(&mut v);
    assert_eq!(v.charset(), Charset::Latin1);
    assert_eq!(first_row(&v), "Ärger 5Ç");
    c(&mut v);
    assert_eq!(v.charset(), Charset::Windows1252);
    assert_eq!(first_row(&v), "Ärger 5€");
    c(&mut v);
    assert_eq!(v.charset(), Charset::Utf8);
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    press(&mut v, KeyCode::Char('C'), shift);
    assert_eq!(v.charset(), Charset::Windows1252);
}

#[test]
fn hex_and_dump_show_the_charset_and_oem_stays_in_utf8() {
    let (_t, mut v) = open(b"\xC4\x80");
    v.set_mode(Mode::Hex);
    assert!(first_row(&v).ends_with("─Ç"));
    v.set_charset(Charset::Windows1252);
    assert!(first_row(&v).ends_with("Ä€"));
    v.set_mode(Mode::Dump);
    assert!(first_row(&v).ends_with("Ä€"));
}

#[test]
fn text_search_uses_the_charset_shown() {
    let (_t, mut v) = open(CP1252);
    v.set_charset(Charset::Windows1252);
    let spec = SearchSpec::parse_in("ärger 5€", SearchKind::Text, true, v.charset()).unwrap();
    assert_eq!(v.search(&spec, 0, true), Some(0));
    let utf8 = SearchSpec::parse("ärger", SearchKind::Text, true).unwrap();
    assert_eq!(v.search(&utf8, 0, true), None);
    assert!(SearchSpec::parse_in("€", SearchKind::Text, true, Charset::Latin1).is_err());
    assert!(SearchSpec::parse_in("Ω", SearchKind::Text, true, Charset::Windows1252).is_err());
}

#[test]
fn switching_the_charset_reads_the_search_string_anew() {
    let (_t, mut v) = open(CP1252);
    let spec = SearchSpec::parse("ärger", SearchKind::Text, true).unwrap();
    assert_eq!(v.search(&spec, 0, true), None);
    c(&mut v);
    let marked = v.rows(78, 5)[0]
        .cells
        .iter()
        .filter(|c| c.hit != tzw_core::viewer::Hit::None)
        .count();
    assert_eq!(marked, 5);
}

#[test]
fn line_copy_decodes_with_the_charset() {
    let (_t, mut v) = open(CP1252);
    v.set_charset(Charset::Windows1252);
    press(&mut v, KeyCode::Char('l'), Mods::default());
    let out = press(&mut v, KeyCode::F(4), Mods::default());
    assert!(out.contains(&Outcome::Copy {
        text: "Ärger 5€".into(),
        append: false
    }));
}

#[test]
fn an_archive_listing_stays_utf8() {
    let (_t, mut v) = open("Ärger\n".as_bytes());
    v.set_shown_path("/x/a.zip".into());
    let out = c(&mut v);
    assert!(out.contains(&Outcome::Beep));
    assert_eq!(first_row(&v), "Ärger");
}
