// SPDX-License-Identifier: GPL-3.0-or-later

//! The internal viewer model (manual 3.8): file access, line structure,
//! display modes, hex rows, searching, bookmarks and robustness.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tzw_core::viewer::{Hit, Mode, SearchKind, SearchSpec, Viewer, SEARCH_CHUNK};

fn file(dir: &Path, name: &str, data: &[u8]) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, data).unwrap();
    p
}

fn open(data: &[u8]) -> (tempfile::TempDir, Viewer) {
    let t = tempfile::tempdir().unwrap();
    let p = file(t.path(), "f", data);
    let v = Viewer::open(&p).unwrap();
    (t, v)
}

/// Indexes the whole file (bounded steps as the UI would do).
fn index_all(v: &mut Viewer) -> usize {
    for _ in 0..10_000 {
        if let Some(n) = v.line_count() {
            return n;
        }
        v.index_more(&mut || true);
    }
    panic!("index never completed");
}

fn row_texts(v: &Viewer, w: usize, h: usize) -> Vec<String> {
    v.rows(w, h).iter().map(|r| r.text()).collect()
}

#[test]
fn crlf_lf_and_lone_cr_end_lines() {
    let (_t, mut v) = open(b"one\r\ntwo\nthree\rfour");
    assert_eq!(v.line(0), "one");
    assert_eq!(v.line(1), "two");
    assert_eq!(v.line(2), "three");
    assert_eq!(v.line(3), "four");
    assert_eq!(index_all(&mut v), 4);
    assert_eq!(v.mode(), Mode::Alpha);
    assert_eq!(row_texts(&v, 40, 10), ["one", "two", "three", "four"]);
}

#[test]
fn trailing_terminator_does_not_add_a_line() {
    let (_t, mut v) = open(b"a\r\nb\r\n");
    assert_eq!(index_all(&mut v), 2);
    assert_eq!(row_texts(&v, 40, 10), ["a", "b"]);
}

#[test]
fn sparse_100_mb_file_opens_fast_without_reading_it() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("zeros");
    let f = fs::File::create(&p).unwrap();
    let len = 100 * 1024 * 1024;
    f.set_len(len as u64).unwrap();
    drop(f);
    let start = Instant::now();
    let mut v = Viewer::open(&p).unwrap();
    let rows = v.rows(80, 40);
    v.set_mode(Mode::Hex);
    let last = v.hex_row(len / 16 - 1);
    v.goto_offset(len - 1);
    let elapsed = start.elapsed();
    assert!(elapsed < Duration::from_secs(1), "took {elapsed:?}");
    assert!(!rows.is_empty());
    assert_eq!(last.offset, len - 16);
    assert_eq!(last.bytes, vec![0u8; 16]);
    assert_eq!(v.len(), len);
    // Nothing was indexed beyond what was displayed.
    assert_eq!(v.line_count(), None);
}

#[test]
fn hex_row_shows_offset_16_bytes_and_ascii() {
    let (_t, mut v) = open(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcd");
    v.set_mode(Mode::Hex);
    let r = v.hex_row(1);
    assert_eq!(r.offset, 16);
    assert_eq!(r.bytes, b"QRSTUVWXYZ012345");
    assert_eq!(
        r.format(8, true),
        "00000010  51 52 53 54 55 56 57 58  59 5A 30 31 32 33 34 35  QRSTUVWXYZ012345"
    );
    let partial = v.hex_row(2);
    assert_eq!(partial.bytes, b"6789abcd");
    assert_eq!(
        partial.format(8, true),
        "00000020  36 37 38 39 61 62 63 64                           6789abcd"
    );
    assert!(v.hex_row(3).bytes.is_empty());
    assert_eq!(
        row_texts(&v, 80, 5)[0],
        "00000000  41 42 43 44 45 46 47 48  49 4A 4B 4C 4D 4E 4F 50  ABCDEFGHIJKLMNOP"
    );
}

#[test]
fn hex_ascii_column_masks_or_shows_oem_glyphs() {
    let (_t, mut v) = open(&[0x00, 0x01, 0x41, 0x7F, 0x80, 0xE1, 0x0A]);
    v.set_mode(Mode::Hex);
    let r = v.hex_row(0);
    assert!(
        r.format(8, true).ends_with("  ..A⌂..."),
        "{}",
        r.format(8, true)
    );
    // Without the mask the bytes show as OEM (code page 437) glyphs.
    assert!(
        r.format(8, false).ends_with(" ☺A⌂Çß◙"),
        "{}",
        r.format(8, false)
    );
}

#[test]
fn search_forward_and_backward() {
    let (_t, mut v) = open(b"foo bar foo baz FOO");
    assert_eq!(v.find(b"foo", 0, true, false), Some(0));
    assert_eq!(v.find(b"foo", 1, true, false), Some(8));
    assert_eq!(v.find(b"foo", 9, true, false), None);
    assert_eq!(v.find(b"foo", 9, true, true), Some(16));
    assert_eq!(v.find(b"foo", 16, false, false), Some(8));
    assert_eq!(v.find(b"foo", 8, false, false), Some(0));
    assert_eq!(v.find(b"foo", 0, false, false), None);
    assert_eq!(v.find(b"FOO", 19, false, true), Some(16));
    assert_eq!(v.hit(), Some((16, 19)));
}

#[test]
fn search_hex_bytes() {
    let (_t, mut v) = open(&[0, 1, 2, 0xDE, 0xAD, 0xBE, 0xEF, 0xDE, 0xAD]);
    assert_eq!(v.find(&[0xDE, 0xAD], 0, true, false), Some(3));
    assert_eq!(v.find(&[0xDE, 0xAD], 4, true, false), Some(7));
    let spec = SearchSpec::parse("de ad be", SearchKind::Hex, false).unwrap();
    assert_eq!(v.search(&spec, 0, true), Some(3));
    assert!(SearchSpec::parse("d", SearchKind::Hex, false).is_err());
    assert!(SearchSpec::parse("zz", SearchKind::Hex, false).is_err());
    assert!(SearchSpec::parse("", SearchKind::Text, false).is_err());
}

#[test]
fn search_unicode_finds_utf16le() {
    let mut data = b"xx".to_vec();
    for u in "Hello".encode_utf16() {
        data.extend_from_slice(&u.to_le_bytes());
    }
    let (_t, mut v) = open(&data);
    let spec = SearchSpec::parse("hello", SearchKind::Unicode, true).unwrap();
    assert_eq!(v.search(&spec, 0, true), Some(2));
    let exact = SearchSpec::parse("hello", SearchKind::Unicode, false).unwrap();
    assert_eq!(v.search(&exact, 0, true), None);
}

#[test]
fn search_finds_matches_across_chunk_borders() {
    let mut data = vec![b'.'; SEARCH_CHUNK + 100];
    data[SEARCH_CHUNK - 2..SEARCH_CHUNK + 2].copy_from_slice(b"WXYZ");
    let (_t, mut v) = open(&data);
    assert_eq!(v.find(b"WXYZ", 0, true, false), Some(SEARCH_CHUNK - 2));
    let len = data.len();
    assert_eq!(v.find(b"WXYZ", len, false, false), Some(SEARCH_CHUNK - 2));
}

#[test]
fn embedded_asterisk_matches_within_one_line_only() {
    let (_t, mut v) = open(b"foo\nbaz\nfoo bar baz\n");
    let spec = SearchSpec::parse("foo*baz", SearchKind::Text, false).unwrap();
    assert_eq!(v.search(&spec, 0, true), Some(8));
    assert_eq!(v.hit(), Some((8, 19)));
    // A leading or trailing asterisk makes every asterisk literal.
    let lit = SearchSpec::parse("*foo*baz", SearchKind::Text, false).unwrap();
    assert_eq!(v.search(&lit, 0, true), None);
}

#[test]
fn bookmarks_remember_the_position() {
    let (_t, mut v) = open(&vec![b'x'; 10_000]);
    v.set_mode(Mode::Hex);
    v.goto_offset(5000);
    assert_eq!(v.top(), 4992);
    v.set_bookmark(3);
    v.goto_offset(0);
    assert_eq!(v.top(), 0);
    assert!(v.goto_bookmark(3));
    assert_eq!(v.top(), 4992);
    assert!(!v.goto_bookmark(4));
    assert_eq!(v.top(), 4992);
}

#[test]
fn invalid_utf8_shows_replacement_characters() {
    let (_t, v) = open(b"ok \xff\xfe end\n");
    assert_eq!(v.line(0), "ok \u{FFFD}\u{FFFD} end");
    assert_eq!(row_texts(&v, 40, 3), ["ok \u{FFFD}\u{FFFD} end"]);
}

#[test]
fn tabs_expand_and_control_characters_show_as_glyphs() {
    let (_t, mut v) = open(b"a\tb\x01\n");
    v.set_mode(Mode::Alpha);
    assert_eq!(row_texts(&v, 40, 3), ["a       b☺"]);
    v.set_tab_width(4);
    assert_eq!(row_texts(&v, 40, 3), ["a   b☺"]);
    v.set_mask(true);
    // Mask: bytes below 0x20 become blanks (nulls).
    assert_eq!(row_texts(&v, 40, 3), ["a b "]);
}

#[test]
fn dump_junk_and_wrap_modes() {
    let (_t, mut v) = open(b"ab\ncd\x00ef\nghijklmnop\n");
    v.set_mode(Mode::Dump);
    // 20 columns: 8 offset digits and a blank leave 11 bytes per row.
    assert_eq!(
        row_texts(&v, 20, 5),
        ["00000000 ab◙cd ef◙gh", "0000000B ijklmnop◙"]
    );
    v.set_mode(Mode::Junk);
    assert_eq!(row_texts(&v, 8, 5), ["abcdefgh", "ijklmnop"]);
    v.set_mode(Mode::Wrap);
    assert_eq!(
        row_texts(&v, 4, 9),
        ["ab", "cd e", "f", "ghij", "klmn", "op"]
    );
}

#[test]
fn auto_mode_picks_hex_for_binary_and_alpha_for_text() {
    let (_t, mut v) = open(b"plain text\n");
    v.set_mode(Mode::Auto);
    assert_eq!(v.mode(), Mode::Alpha);
    let (_t2, mut b) = open(&[0, 1, 2, 3, 0, 0, 0xff, 7]);
    b.set_mode(Mode::Auto);
    assert_eq!(b.mode(), Mode::Hex);
}

#[test]
fn long_lines_are_split_into_capped_rows() {
    let cap = tzw_core::viewer::LINE_CAP;
    let mut data = vec![b'x'; cap * 2 + 5];
    data.extend_from_slice(b"\nend\n");
    let (_t, v) = open(&data);
    let rows = v.rows(10, 10);
    let offsets: Vec<usize> = rows.iter().map(|r| r.offset).collect();
    assert_eq!(offsets, [0, cap, 2 * cap, 2 * cap + 6]);
    assert_eq!(rows[3].text(), "end");
}

#[test]
fn scrolling_down_then_up_returns_to_the_same_rows() {
    let cap = tzw_core::viewer::LINE_CAP;
    let mut data = Vec::new();
    data.extend_from_slice(b"a\r\n\r\nb\rc\n");
    data.extend(std::iter::repeat_n(b'y', cap + 3));
    data.extend_from_slice(b"\nlast");
    let (_t, mut v) = open(&data);
    for mode in [Mode::Alpha, Mode::Wrap, Mode::Dump, Mode::Hex, Mode::Junk] {
        v.set_mode(mode);
        v.set_size(40, 2);
        v.goto_offset(0);
        let mut tops = vec![v.top()];
        loop {
            v.scroll(1);
            if v.top() == *tops.last().unwrap() {
                break;
            }
            tops.push(v.top());
            assert!(tops.len() < 100_000, "{mode:?} never reached the end");
        }
        assert!(tops.len() > 3, "{mode:?} did not scroll: {tops:?}");
        for (i, want) in tops.iter().enumerate().rev().skip(1) {
            v.scroll(-1);
            assert_eq!(v.top(), *want, "{mode:?} step {i}");
        }
    }
}

#[test]
fn rows_mark_search_hits() {
    let (_t, mut v) = open(b"xx foo yy foo\n");
    assert_eq!(v.find(b"foo", 0, true, false), Some(3));
    let row = &v.rows(40, 2)[0];
    let marks: String = row
        .cells
        .iter()
        .map(|c| match c.hit {
            Hit::None => '.',
            Hit::Other => 'o',
            Hit::Current => 'C',
        })
        .collect();
    assert_eq!(marks, "...CCC....ooo");
}

#[test]
fn file_truncated_underneath_does_not_crash() {
    let t = tempfile::tempdir().unwrap();
    let p = file(t.path(), "shrinks", &vec![b'x'; 3 * 4096 + 7]);
    let mut v = Viewer::open(&p).unwrap();
    assert_eq!(v.rows(40, 5)[0].text().len(), tzw_core::viewer::LINE_CAP);
    assert!(!v.changed_on_disk());
    fs::OpenOptions::new()
        .write(true)
        .open(&p)
        .unwrap()
        .set_len(10)
        .unwrap();
    // Every access is clamped to the current size.
    let rows = v.rows(40, 5);
    assert!(rows.iter().all(|r| r.offset < 10));
    assert!(v.line(0).len() <= 10);
    assert_eq!(v.find(b"xx", 20, true, false), None);
    v.set_mode(Mode::Hex);
    assert!(v.hex_row(100).bytes.is_empty());
    v.goto_offset(9000);
    v.scroll(5);
    assert!(v.changed_on_disk());
    // Even a raw access past the new end (the race the size check cannot
    // close) reads zeros instead of killing the process with SIGBUS.
    assert_eq!(v.debug_read_unchecked(8192), 0);
    // Reloading picks up the new size.
    v.reload().unwrap();
    assert_eq!(v.len(), 10);
    assert!(!v.changed_on_disk());
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn non_utf8_file_names_open() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join(OsStr::from_bytes(b"caf\xe9.txt"));
    fs::write(&p, b"hello\n").unwrap();
    let v = Viewer::open(&p).unwrap();
    assert_eq!(v.path(), p.as_path());
    assert_eq!(v.line(0), "hello");
}

#[test]
fn empty_file_directory_and_missing_file() {
    let (t, mut v) = open(b"");
    assert!(v.rows(40, 5).is_empty());
    assert_eq!(index_all(&mut v), 0);
    assert_eq!(v.line(0), "");
    assert!(v.hex_row(0).bytes.is_empty());
    assert_eq!(v.find(b"a", 0, true, false), None);
    for k in [-3, 3] {
        v.scroll(k);
    }
    v.set_mode(Mode::Hex);
    assert!(v.rows(40, 5).is_empty());
    assert!(Viewer::open(t.path()).is_err());
    assert!(Viewer::open(&t.path().join("missing")).is_err());
}

#[test]
fn line_count_indexes_in_bounded_steps() {
    let mut data = Vec::new();
    for i in 0..200_000 {
        data.extend_from_slice(format!("line {i}\n").as_bytes());
    }
    let (_t, mut v) = open(&data);
    assert_eq!(v.line_count(), None);
    // One unit of work: a single 64 KiB block.
    v.index_more(&mut || false);
    assert_eq!(v.line_count(), None);
    assert_eq!(index_all(&mut v), 200_000);
    assert_eq!(v.line(123_456), "line 123456");
    v.goto_line(150_000);
    assert_eq!(v.rows(40, 1)[0].text(), "line 149999");
}

#[test]
fn fifo_is_refused_without_blocking() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("pipe");
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
    // SAFETY: a valid NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(Viewer::open(&p).map(|_| ()));
    });
    let res = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("opening a FIFO blocked");
    assert!(res.is_err());
}

// ---------------------------------------------------------------------------
// Fix round 1: performance, on-demand indexing, bounded work
// ---------------------------------------------------------------------------

#[test]
fn dense_hits_are_marked_fast_and_correctly() {
    // Minified-JSON-like: 16 KiB lines full of quotes.
    let line = format!("{}\n", "\"a".repeat(8 * 1024));
    let (_t, mut v) = open(line.repeat(40).as_bytes());
    v.set_mode(Mode::Alpha);
    assert_eq!(v.find(b"\"", 0, true, false), Some(0));
    let start = Instant::now();
    let rows = v.rows(118, 10);
    let elapsed = start.elapsed();
    // Generous for loaded debug builds (the marking takes milliseconds);
    // it still catches a marking pass that rescans the line per hit.
    assert!(elapsed < Duration::from_secs(10), "took {elapsed:?}");
    let marks: String = rows[0].cells[..8]
        .iter()
        .map(|c| match c.hit {
            Hit::None => '.',
            Hit::Other => 'o',
            Hit::Current => 'C',
        })
        .collect();
    assert_eq!(marks, "C.o.o.o.");
    // The last cell of a row and a cell of a later row are marked too.
    let last = rows[0].cells.last().unwrap();
    assert_eq!((last.ch, last.hit), ('a', Hit::None));
    assert_eq!(rows[3].cells[2].hit, Hit::Other);
}

#[test]
fn idle_ticks_do_no_index_work() {
    let data: String = (0..100_000).map(|i| format!("line {i}\n")).collect();
    let (_t, mut v) = open(data.as_bytes());
    assert!(!v.tick(Duration::from_millis(50)));
    assert_eq!(v.indexed_bytes(), 0);
    assert_eq!(v.line_count(), None);
    // Line mode wants the line number of the highlighted row only.
    v.set_line_mode(true);
    v.goto_offset(300_000);
    v.tick(Duration::from_secs(5));
    let covered = v.indexed_bytes();
    assert!(
        covered >= v.cursor_offset() && covered < data.len(),
        "{covered}"
    );
    assert!(!v.tick(Duration::from_secs(5)), "nothing more to do");
    assert_eq!(v.indexed_bytes(), covered);
}

#[test]
fn work_stops_when_the_budget_says_so() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("zeros");
    let f = fs::File::create(&p).unwrap();
    f.set_len(64 * SEARCH_CHUNK as u64).unwrap();
    drop(f);
    let mut v = Viewer::open(&p).unwrap();
    let spec = SearchSpec::parse("x", SearchKind::Text, false).unwrap();
    v.begin_search(&spec, 0, true);
    assert_eq!(v.pending_position(), Some(0));
    // The budget allows two more units after the first.
    let mut left = 2;
    let mut more = || {
        left -= 1;
        left >= 0
    };
    assert!(v.work(&mut more));
    assert_eq!(v.pending_position(), Some(3 * SEARCH_CHUNK));
    assert!(v.work(&mut || false));
    assert_eq!(v.pending_position(), Some(4 * SEARCH_CHUNK));
    while v.is_pending() {
        v.work(&mut || true);
    }
    assert_eq!(v.message(), Some("Not found: x"));
}

#[test]
fn wildcard_search_checks_the_file_size_once_per_step() {
    let text = "the quick brown fox jumps over the lazy dog\n".repeat(100_000);
    let (_t, mut v) = open(text.as_bytes());
    let spec = SearchSpec::parse("e*Q", SearchKind::Text, false).unwrap();
    let before = v.fstat_count();
    assert_eq!(v.search(&spec, 0, true), None);
    let steps = text.len().div_ceil(SEARCH_CHUNK) as u64;
    let used = v.fstat_count() - before;
    assert!(
        used <= 2 * steps + 2,
        "{used} size checks for {steps} steps"
    );
}

#[test]
fn wildcard_and_backward_matches_across_chunk_borders() {
    let mut data = vec![b'.'; 3 * SEARCH_CHUNK];
    let p = SEARCH_CHUNK - 3;
    data[p..p + 9].copy_from_slice(b"ab-----yz");
    let q = 2 * SEARCH_CHUNK + 10;
    data[q..q + 4].copy_from_slice(b"WXYZ");
    let (_t, mut v) = open(&data);
    let spec = SearchSpec::parse("ab*yz", SearchKind::Text, false).unwrap();
    assert_eq!(v.search(&spec, 0, true), Some(p));
    assert_eq!(v.hit(), Some((p, p + 9)));
    assert_eq!(v.search(&spec, data.len(), false), Some(p));
    // Backward: the first step covers q+1 .. q+1+CHUNK, the match is just
    // before it.
    assert_eq!(v.find(b"WXYZ", q + 1 + SEARCH_CHUNK, false, false), Some(q));
}

#[test]
fn long_line_cut_keeps_utf8_characters_whole() {
    let cap = tzw_core::viewer::LINE_CAP;
    let mut data = vec![b'x'; cap - 1];
    data.extend_from_slice("日end\n".as_bytes());
    let (_t, mut v) = open(&data);
    v.set_mode(Mode::Alpha);
    let rows = v.rows(20, 5);
    assert_eq!(rows[0].offset, 0);
    assert_eq!(rows[0].text().len(), cap - 1);
    assert_eq!(rows[1].offset, cap - 1);
    assert_eq!(rows[1].text(), "日end");
    assert!(rows.iter().all(|r| !r.text().contains('\u{FFFD}')));
    v.set_size(20, 1);
    v.scroll(1);
    assert_eq!(v.top(), cap - 1);
    v.scroll(-1);
    assert_eq!(v.top(), 0);
}

#[test]
fn hex_strings_reject_signs_and_other_characters() {
    assert!(SearchSpec::parse("+1 02", SearchKind::Hex, false).is_err());
    assert!(SearchSpec::parse("-1", SearchKind::Hex, false).is_err());
    assert!(SearchSpec::parse("0x 41", SearchKind::Hex, false).is_err());
    assert!(SearchSpec::parse("4142", SearchKind::Hex, false).is_ok());
}

#[test]
fn files_over_4_gib_page_to_the_end() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("huge");
    let f = fs::File::create(&p).unwrap();
    let len: usize = 5 << 30;
    f.set_len(len as u64).unwrap();
    drop(f);
    let mut v = Viewer::open(&p).unwrap();
    assert_eq!(v.mode(), Mode::Hex);
    v.set_size(80, 3);
    v.end();
    assert_eq!(v.top(), len - 3 * 16);
    v.page_down();
    assert_eq!(v.top(), len - 3 * 16);
    let rows = v.rows(80, 3);
    assert!(
        rows[2].text().starts_with("13FFFFFF0  00 00"),
        "{}",
        rows[2].text()
    );
    v.page_up();
    assert_eq!(v.top(), len - 6 * 16);
}
