// SPDX-License-Identifier: GPL-3.0-or-later

//! Looking for a string in one file of the search in tagged files.

use std::ffi::CString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use tzw_core::search_tagged::{contains, SearchScope};
use tzw_core::tree::CancelToken;
use tzw_core::viewer::{Charset, SearchKind, SearchSpec, SEARCH_CHUNK};

use SearchKind::{Hex, Text, Unicode};
use SearchScope::{All, First, Last};

fn spec(text: &str, kind: SearchKind) -> SearchSpec {
    SearchSpec::parse(text, kind, true).unwrap()
}

fn write(t: &tempfile::TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let p = t.path().join(name);
    fs::write(&p, bytes).unwrap();
    p
}

fn search(p: &Path, s: &SearchSpec, scope: SearchScope) -> io::Result<Option<bool>> {
    contains(p, s, scope, &CancelToken::default())
}

fn found(p: &Path, s: &SearchSpec, scope: SearchScope) -> bool {
    search(p, s, scope).unwrap().unwrap()
}

#[test]
fn finds_text_hex_and_unicode() {
    let t = tempfile::tempdir().unwrap();
    let text = write(&t, "a", b"one needle here");
    let wide: Vec<u8> = "xx needle"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let wide = write(&t, "w", &wide);
    assert!(found(&text, &spec("needle", Text), All));
    assert!(!found(&text, &spec("noodle", Text), All));
    assert!(found(&text, &spec("one*here", Text), All));
    assert!(found(&text, &spec("6e 65 65 64", Hex), All));
    assert!(!found(&text, &spec("00", Hex), All));
    assert!(found(&wide, &spec("needle", Unicode), All));
    assert!(!found(&wide, &spec("needle", Text), All));
    assert!(!found(&text, &spec("needle", Unicode), All));
}

#[test]
fn any_case_by_default() {
    let t = tempfile::tempdir().unwrap();
    let p = write(&t, "a", b"A Needle");
    assert!(found(&p, &spec("needle", Text), All));
    let exact = SearchSpec::parse("needle", Text, false).unwrap();
    assert!(!found(&p, &exact, All));
}

#[test]
fn first_and_last_scope() {
    let t = tempfile::tempdir().unwrap();
    let mut bytes = vec![b'.'; 10_000];
    bytes[..5].copy_from_slice(b"START");
    bytes[1021..1027].copy_from_slice(b"ACROSS");
    bytes[9995..].copy_from_slice(b"FINIS");
    let p = write(&t, "a", &bytes);
    let s = |w| spec(w, Text);
    assert!(found(&p, &s("start"), First(1)));
    assert!(!found(&p, &s("start"), Last(1)));
    assert!(found(&p, &s("finis"), Last(1)));
    assert!(!found(&p, &s("finis"), First(4)));
    // Only a match that lies entirely within the piece counts.
    assert!(!found(&p, &s("across"), First(1)));
    assert!(found(&p, &s("acr"), First(1)));
    assert!(found(&p, &s("across"), First(4)));
    assert!(!found(&p, &s("st*cross"), First(1)));
    assert!(found(&p, &s("st*cross"), First(4)));
    // A piece longer than the file is the file.
    assert!(found(&p, &s("start"), Last(64)));
    assert!(found(&p, &s("finis"), First(64)));
    let mut bytes = vec![b'.'; 2048];
    bytes[1022..1026].copy_from_slice(b"EDGE");
    let p = write(&t, "b", &bytes);
    assert!(!found(&p, &s("edge"), Last(1)));
    assert!(found(&p, &s("ge"), Last(1)));
}

#[test]
fn match_across_a_chunk_boundary() {
    let t = tempfile::tempdir().unwrap();
    let mut bytes = vec![b'.'; 2 * SEARCH_CHUNK + 100];
    bytes[SEARCH_CHUNK - 3..SEARCH_CHUNK + 3].copy_from_slice(b"needle");
    let p = write(&t, "a", &bytes);
    assert!(found(&p, &spec("needle", Text), All));
    assert!(found(&p, &spec("nee*dle", Text), All));
    let kb = (SEARCH_CHUNK / 1024) as u16;
    assert!(!found(&p, &spec("needle", Text), First(kb)));
}

#[test]
fn fifo_and_missing_files_are_unreadable_not_blocking() {
    let t = tempfile::tempdir().unwrap();
    let fifo = t.path().join("fifo");
    let c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let link = t.path().join("link");
    std::os::unix::fs::symlink(&fifo, &link).unwrap();
    let s = spec("x", Text);
    for p in [
        fifo,
        link,
        t.path().join("missing"),
        t.path().to_path_buf(),
        PathBuf::from("/dev/null"),
    ] {
        assert!(search(&p, &s, All).is_err(), "{p:?}");
    }
    // A link to a regular file is followed.
    let file = write(&t, "a", b"x");
    let good = t.path().join("good");
    std::os::unix::fs::symlink(file, &good).unwrap();
    assert!(found(&good, &s, All));
}

#[test]
fn empty_file_has_no_match() {
    let t = tempfile::tempdir().unwrap();
    let p = write(&t, "a", b"");
    for scope in [All, First(4), Last(4)] {
        assert_eq!(search(&p, &spec("x", Text), scope).unwrap(), Some(false));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_of_unknown_size_is_unreadable_not_empty() {
    let p = Path::new("/proc/self/status");
    assert!(search(p, &spec("Name", Text), All).is_err());
}

#[test]
fn a_cancelled_search_has_no_answer() {
    let t = tempfile::tempdir().unwrap();
    let p = write(&t, "a", b"needle");
    let cancel = CancelToken::default();
    cancel.cancel();
    let got = contains(&p, &spec("needle", Text), All, &cancel);
    assert_eq!(got.unwrap(), None);
}

#[test]
fn any_case_covers_umlauts_and_other_letters() {
    let t = tempfile::tempdir().unwrap();
    let p = write(&t, "a", "ÄPFEL, Öl und Übermut; ΔΕΛΤΑ, МИР".as_bytes());
    for word in ["äpfel", "Äpfel", "öl", "übermut", "δελτα", "мир", "ä*öl"] {
        assert!(found(&p, &spec(word, Text), All), "{word}");
    }
    let exact = SearchSpec::parse("äpfel", Text, false).unwrap();
    assert!(!found(&p, &exact, All));
    assert!(!found(&p, &spec("apfel", Text), All));

    let wide: Vec<u8> = "ÄPFEL".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let wide = write(&t, "w", &wide);
    assert!(found(&wide, &spec("äpfel", Unicode), All));
}

#[test]
fn any_case_never_mixes_the_bytes_of_two_letters() {
    let t = tempfile::tempdir().unwrap();
    // `р` is D1 80 and `Р` is D0 A0; D1 A0 is another letter.
    let p = write(&t, "a", "Ѡ".as_bytes());
    assert!(!found(&p, &spec("р", Text), All));
}

#[test]
fn a_latin1_search_finds_umlauts_in_both_cases() {
    let t = tempfile::tempdir().unwrap();
    let p = write(&t, "a", b"\xC4PFEL");
    let s = SearchSpec::parse_in("äpfel", Text, true, Charset::Latin1).unwrap();
    assert!(found(&p, &s, All));
    assert!(!found(&p, &spec("äpfel", Text), All));
}
