// SPDX-License-Identifier: GPL-3.0-or-later

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStringExt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tzw_core::filter::{filter_suggestions, Date, Filter, FilterError};
use tzw_core::localtime::Zone;
use tzw_core::tree::FileEntry;

const TODAY: Date = Date {
    y: 2006,
    m: 6,
    d: 15,
};

fn d(y: i32, m: u8, dd: u8) -> Date {
    Date { y, m, d: dd }
}

fn time_of(date: Date) -> SystemTime {
    // Noon UTC of the given day.
    let secs = date.days_since_epoch() * 86_400 + 12 * 3600;
    UNIX_EPOCH + Duration::from_secs(secs as u64)
}

fn entry_full(name: OsString, size: u64, date: Date) -> FileEntry {
    FileEntry {
        name,
        size,
        mtime: time_of(date),
        mode: 0o644,
        id: (0, 0),
        tags: 0,
    }
}

fn entry(name: &str) -> FileEntry {
    entry_full(name.into(), 0, d(2006, 1, 1))
}

fn f(s: &str) -> Filter {
    // File dates in UTC: the tests do not depend on the machine's zone.
    Filter::parse(s, TODAY)
        .unwrap_or_else(|e| panic!("parse {s:?}: {e:?}"))
        .in_zone(Zone::UTC)
}

fn check(filter: &str, yes: &[&str], no: &[&str]) {
    let fl = f(filter);
    for n in yes {
        assert!(fl.matches(&entry(n)), "{filter} should match {n}");
    }
    for n in no {
        assert!(!fl.matches(&entry(n)), "{filter} should not match {n}");
    }
}

fn on(date: Date) -> FileEntry {
    entry_full("x.txt".into(), 0, date)
}

// ---- name specs (1.4.1 / 1.4.2) ----

#[test]
fn question_mark_embedded() {
    check("A?C*.*", &["abc.txt", "ABCD.x"], &["ab.txt"]);
}

#[test]
fn leading_question_marks_are_exact() {
    check("???AB.*", &["123ab.x", "123AB"], &["12ab.x", "1234ab.x"]);
}

#[test]
fn trailing_question_marks_are_exact_or_fewer() {
    check("AB???.*", &["ab.x", "ab123.x"], &["abcdef.x"]);
    check("A*.??", &["a.1", "a.12"], &["a.123"]);
}

#[test]
fn only_question_marks_exclude_zero() {
    // Extension of only '?': at least one character, so no-extension files fail.
    check("A*.??", &["a.1"], &["a"]);
    check("????.JPG", &["a.jpg", "abcd.jpg"], &["abcde.jpg"]);
}

#[test]
fn question_marks_with_negated_filter_give_exact_count() {
    check(
        "????.JPG,-???.JPG",
        &["abcd.jpg"],
        &["abc.jpg", "abcde.jpg"],
    );
}

#[test]
fn question_marks_followed_by_star_mean_or_more() {
    check("A*.????*", &["a.html", "a.htmlx"], &["a.htm"]);
    check("A??*G*.*", &["abcg.x", "abcdgz.x"], &["abg.x", "abc.x"]);
}

#[test]
fn star_question_is_invalid() {
    assert_eq!(
        Filter::parse("*?", TODAY).err(),
        Some(FilterError::StarQuestion)
    );
    assert_eq!(
        Filter::parse("*.GIF,a*?.txt", TODAY).err(),
        Some(FilterError::StarQuestion)
    );
}

#[test]
fn star_with_dot_means_extension_period() {
    check("*.HTM*", &["x.html", "x.htm"], &[".htm", "x.xhtm"]);
}

#[test]
fn star_in_name_part_spans_with_and_without_extension() {
    check("*ZT*.*", &["xztx", "xzt.y", "ZT"], &["abc", "abc.zt"]);
}

#[test]
fn star_does_not_span_the_extension_period() {
    check("a*.txt", &["a.txt", "abc.txt"], &["a.b.c", "abc.doc"]);
    check("a*", &["abc", "a"], &["a.b.c", "b"]);
}

#[test]
fn trailing_star_without_period_does_not_span_extension_by_default() {
    // Original default of option I is "No".
    check("abc*", &["abc", "abcd"], &["abc.txt", "abcd.txt", "ab"]);
    check("*", &["a", ".hidden"], &["a.b"]);
}

#[test]
fn trailing_star_without_period_is_star_dot_star_when_option_on() {
    let fl = Filter::parse_with_options("abc*", TODAY, true).unwrap();
    for n in ["abc", "abcd", "abc.txt", "abcd.txt"] {
        assert!(fl.matches(&entry(n)), "{n}");
    }
    assert!(!fl.matches(&entry("ab")));
    let all = Filter::parse_with_options("*", TODAY, true).unwrap();
    assert!(all.matches(&entry("a.b")) && all.is_default());
}

#[test]
fn less_and_greater_are_strict_by_default() {
    // Original default of option J is "No".
    assert!(!f(">s5").matches(&sized(5)));
    assert!(!f("<s5").matches(&sized(5)));
}

#[test]
fn spec_without_period_means_no_extension() {
    check("abc", &["abc", "ABC"], &["abc.txt"]);
    check("abc.", &["abc"], &["abc.txt"]);
}

#[test]
fn trailing_period_after_another_period_is_ignored() {
    check("a.b.", &["a.b"], &["a.b.c", "a"]);
}

#[test]
fn leading_period_belongs_to_name_part() {
    check(".bashrc", &[".bashrc", ".BASHRC"], &["bashrc", "x.bashrc"]);
    check(".*", &[".bashrc", ".a"], &["a.b", ".a.b"]);
    check(".*.*", &[".bashrc", ".a.b"], &["a.b"]);
}

#[test]
fn file_with_leading_period_has_no_extension() {
    check("*.htm", &["x.htm"], &[".htm"]);
    check(".htm", &[".htm"], &["x.htm"]);
    check("*", &[".htm"], &[]);
}

#[test]
fn comma_semicolon_space_separate_specs() {
    check(
        "*.GIF,*.JPG;*.BMP *.PNG",
        &["a.gif", "a.jpg", "a.bmp", "a.png"],
        &["a.txt"],
    );
}

#[test]
fn quoted_spec_keeps_separators() {
    check(
        "\"ABC *XYZ.DOC\"",
        &["abc 1xyz.doc", "ABC XYZ.DOC"],
        &["abc1xyz.doc"],
    );
}

#[test]
fn quoted_leading_dash_is_literal() {
    check("\"-*.TXT\"", &["-a.txt"], &["a.txt"]);
}

#[test]
fn negated_quoted_spec() {
    check(
        "*.*,-\"ABC *XYZ.*\"",
        &["abc.x", "abc1xyz.x"],
        &["abc 1xyz.x"],
    );
}

#[test]
fn character_groups() {
    check(
        "ABC[123].TXT",
        &["abc2.txt", "ABC1.TXT", "abc3.txt"],
        &["abc4.txt"],
    );
    check(
        "??[A-J]*.TXT",
        &["xxc.txt", "xxJ1.txt"],
        &["xxk.txt", "xx.txt"],
    );
}

#[test]
fn unclosed_bracket_is_literal() {
    check("a[b.txt", &["a[b.txt"], &["ab.txt"]);
}

#[test]
fn negative_and_positive_names() {
    check("*.GIF,-A*.*", &["b.gif"], &["a.gif", "b.jpg"]);
}

#[test]
fn only_negative_names_assume_star_dot_star() {
    check("-*.GIF,-*.JPG", &["x.txt", "noext"], &["a.gif", "a.jpg"]);
}

#[test]
fn matching_is_case_insensitive() {
    check("*.TXT", &["a.txt", "A.TxT"], &[]);
    check("*.txt", &["A.TXT"], &[]);
    check("ÄB*.*", &["äbc.x"], &[]);
}

#[test]
fn invalid_utf8_names_do_not_panic() {
    let e = entry_full(
        OsString::from_vec(b"\xff\xfe.txt".to_vec()),
        1,
        d(2006, 1, 1),
    );
    assert!(f("*.txt").matches(&e));
    assert!(!f("*.doc").matches(&e));
    assert!(f("*.*").matches(&e));
    assert!(f(">l3").matches(&e));
}

// ---- label, all, default, invert ----

#[test]
fn label_is_extracted() {
    let fl = f("Pics: *.GIF,*.JPG");
    assert_eq!(fl.label(), Some("Pics"));
    assert!(fl.matches(&entry("a.jpg")));
    assert!(!fl.matches(&entry("a.txt")));
    assert_eq!(f("*.GIF").label(), None);
    let q = f("\"Pics: *.GIF,*.JPG,*.BMP\"");
    assert_eq!(q.label(), Some("Pics"));
    assert!(q.matches(&entry("a.bmp")));
}

#[test]
fn all_and_default() {
    assert!(Filter::all().is_default());
    assert!(Filter::all().matches(&entry("whatever")));
    assert!(!f("*").is_default());
    assert!(!f("*.txt").is_default());
    assert!(!f("*.*,-*.gif").is_default());
    assert!(!f("*.*,>s5").is_default());
    assert!(!Filter::all().inverted().is_default());
}

#[test]
fn inverted_reverses_result() {
    let fl = f("*.txt").inverted();
    assert!(!fl.matches(&entry("a.txt")));
    assert!(fl.matches(&entry("a.doc")));
    let back = fl.inverted();
    assert!(back.matches(&entry("a.txt")));
}

#[test]
fn empty_filter_is_an_error() {
    assert_eq!(Filter::parse("", TODAY).err(), Some(FilterError::Empty));
    assert_eq!(
        Filter::parse("  , ;", TODAY).err(),
        Some(FilterError::Empty)
    );
    assert_eq!(
        Filter::parse("Pics:", TODAY).err(),
        Some(FilterError::Empty)
    );
}

// ---- date specs ----

#[test]
fn date_or_semantics() {
    let fl = f("<5-1-06,>5-31-06");
    assert!(fl.matches(&on(d(2006, 4, 30))));
    assert!(fl.matches(&on(d(2006, 6, 1))));
    assert!(!fl.matches(&on(d(2006, 5, 10))));
    let same = f("-=>5-1-06,-<=5-31-06");
    assert!(same.matches(&on(d(2006, 4, 30))));
    assert!(!same.matches(&on(d(2006, 5, 10))));
}

#[test]
fn date_range_is_and() {
    let fl = f("=>5-1-06,=<5-31-06");
    assert!(fl.matches(&on(d(2006, 5, 10))));
    assert!(fl.matches(&on(d(2006, 5, 1))));
    assert!(fl.matches(&on(d(2006, 5, 31))));
    assert!(!fl.matches(&on(d(2006, 4, 30))));
    assert!(!fl.matches(&on(d(2006, 6, 1))));
}

#[test]
fn date_negated_range_and_not_equal() {
    let fl = f("-<5-1-06,->5-31-06,<>5-10-06");
    assert!(fl.matches(&on(d(2006, 5, 11))));
    assert!(!fl.matches(&on(d(2006, 5, 10))));
    assert!(!fl.matches(&on(d(2006, 6, 1))));
}

#[test]
fn date_separators_and_four_digit_year() {
    for s in ["=5/10/2006", "=5.10.06", "=05-10-2006"] {
        let fl = f(s);
        assert!(fl.matches(&on(d(2006, 5, 10))), "{s}");
        assert!(!fl.matches(&on(d(2006, 5, 11))), "{s}");
    }
}

#[test]
fn two_digit_year_pivot() {
    assert!(f("=1-1-99").matches(&on(d(1999, 1, 1))));
    assert!(f("=1-1-70").matches(&on(d(1970, 1, 1))));
    assert!(f("=1-1-69").matches(&on(d(2069, 1, 1))));
    assert!(f("=1-1-00").matches(&on(d(2000, 1, 1))));
}

#[test]
fn today_specs() {
    let lt = f("<TODAY");
    assert!(lt.matches(&on(d(2006, 6, 14))));
    assert!(!lt.matches(&on(d(2006, 6, 15))));
    let eq1 = f("=TODAY-1");
    assert!(eq1.matches(&on(d(2006, 6, 14))));
    assert!(!eq1.matches(&on(d(2006, 6, 15))));
    assert!(f("=today").matches(&on(d(2006, 6, 15))));
    // Crossing a month and a leap-year boundary.
    let fl = Filter::parse("=TODAY-1", d(2008, 3, 1))
        .unwrap()
        .in_zone(Zone::UTC);
    assert!(fl.matches(&on(d(2008, 2, 29))));
}

#[test]
fn bad_dates() {
    for s in [
        "=13-1-06",
        "=2-30-06",
        "=0-1-06",
        "=1-1-6",
        "=1-1",
        "=abc",
        "=",
        "=TODAY-x",
        "<>>1-1-06",
    ] {
        assert_eq!(
            Filter::parse(s, TODAY).err(),
            Some(FilterError::BadDate),
            "{s}"
        );
    }
}

#[test]
fn date_from_system_time_is_utc() {
    let t = UNIX_EPOCH + Duration::from_secs(1_150_329_600); // 2006-06-15 00:00:00 UTC
    assert_eq!(Date::from_system_time(t), d(2006, 6, 15));
    assert_eq!(
        Date::from_system_time(t - Duration::from_secs(1)),
        d(2006, 6, 14)
    );
    assert_eq!(Date::from_system_time(UNIX_EPOCH), d(1970, 1, 1));
    assert_eq!(
        Date::from_system_time(UNIX_EPOCH - Duration::from_secs(1)),
        d(1969, 12, 31)
    );
}

#[test]
fn date_days_roundtrip() {
    for date in [
        d(1970, 1, 1),
        d(2000, 2, 29),
        d(2006, 6, 15),
        d(1969, 12, 31),
    ] {
        assert_eq!(Date::from_days(date.days_since_epoch()), date);
    }
    assert_eq!(d(1970, 1, 2).days_since_epoch(), 1);
}

// ---- size and length specs ----

fn sized(size: u64) -> FileEntry {
    entry_full("a.txt".into(), size, d(2006, 1, 1))
}

#[test]
fn size_specs() {
    let fl = f("=>s200000");
    assert!(fl.matches(&sized(200_000)));
    assert!(fl.matches(&sized(300_000)));
    assert!(!fl.matches(&sized(199_999)));
    let small = f("<S1000");
    assert!(small.matches(&sized(999)));
    assert!(!small.matches(&sized(1000)));
}

#[test]
fn size_range_and_not_equal() {
    let fl = f("=>s10000,<=s100000");
    assert!(fl.matches(&sized(10_000)));
    assert!(fl.matches(&sized(100_000)));
    assert!(!fl.matches(&sized(9_999)));
    assert!(!fl.matches(&sized(100_001)));
    let ne = f("<>s5");
    assert!(ne.matches(&sized(4)));
    assert!(!ne.matches(&sized(5)));
}

#[test]
fn bad_sizes() {
    for s in [
        "<s",
        "<sx",
        "<s-1",
        "<l",
        "<fabc",
        "<r99999999999999999999999",
    ] {
        assert_eq!(
            Filter::parse(s, TODAY).err(),
            Some(FilterError::BadSize),
            "{s}"
        );
    }
}

#[test]
fn name_length_spec() {
    let long = format!("{}.txt", "a".repeat(47)); // 51 characters
    assert_eq!(long.chars().count(), 51);
    assert!(f(">l50").matches(&entry(&long)));
    assert!(!f(">l51").matches(&entry(&long)));
    assert!(f("=l51").matches(&entry(&long)));
    // Characters, not bytes.
    assert!(f("=l6").matches(&entry("äö.txt")));
}

#[test]
fn path_length_specs_use_matches_with() {
    let e = entry("a.txt");
    assert!(f(">f250").matches_with(&e, 251, 5));
    assert!(!f(">f250").matches_with(&e, 250, 5));
    assert!(f(">r10").matches_with(&e, 5, 11));
    assert!(!f(">r10").matches_with(&e, 500, 10));
}

#[test]
fn needs_path_lengths_only_for_f_and_r_specs() {
    assert!(!Filter::all().needs_path_lengths());
    assert!(!f("*.txt,>s10,>l3").needs_path_lengths());
    assert!(f(">f250").needs_path_lengths());
    assert!(f("*.txt <r10").needs_path_lengths());
    assert!(f(">f250").inverted().needs_path_lengths());
}

#[test]
fn types_combine_with_and() {
    let fl = f("*.TXT,=5-10-06,<s1000");
    let e = |name: &str, size: u64, date: Date| entry_full(name.into(), size, date);
    assert!(fl.matches(&e("a.txt", 999, d(2006, 5, 10))));
    assert!(!fl.matches(&e("a.doc", 999, d(2006, 5, 10))));
    assert!(!fl.matches(&e("a.txt", 1000, d(2006, 5, 10))));
    assert!(!fl.matches(&e("a.txt", 999, d(2006, 5, 11))));
}

#[test]
fn long_combined_example() {
    let fl = f("*.GIF,*.JPG,*.BMP,-*XYZ.*,<5-1-06,>5-31-06,=>s10000,<=s100000");
    let e = |name: &str, size: u64, date: Date| entry_full(name.into(), size, date);
    assert!(fl.matches(&e("a.gif", 20_000, d(2006, 4, 1))));
    assert!(!fl.matches(&e("aXYZ.gif", 20_000, d(2006, 4, 1))));
    assert!(!fl.matches(&e("a.gif", 20_000, d(2006, 5, 5))));
    assert!(!fl.matches(&e("a.gif", 200_000, d(2006, 4, 1))));
}

#[test]
fn inverted_applies_to_whole_filter() {
    let fl = f("*.txt,<s100").inverted();
    let e = entry_full("a.txt".into(), 50, d(2006, 1, 1));
    assert!(!fl.matches(&e));
    let e = entry_full("a.txt".into(), 500, d(2006, 1, 1));
    assert!(fl.matches(&e));
}

// --- Final review F1: matching time is polynomial in the number of `*` ---

#[test]
fn many_stars_match_in_bounded_time() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut results = Vec::new();
        for k in [8usize, 12, 20] {
            let spec = "*a".repeat(k) + "*b.*";
            let f = Filter::parse(&spec, TODAY).unwrap();
            let name = "a".repeat(60) + ".txt";
            let hit = Filter::parse(&("*a".repeat(k) + "*.txt"), TODAY).unwrap();
            let e = entry_full(OsString::from(name), 1, TODAY);
            results.push((f.matches(&e), hit.matches(&e)));
        }
        let _ = tx.send(results);
    });
    let results = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("wildcard matching is exponential");
    assert_eq!(results, vec![(false, true); 3]);
}

#[test]
fn wildcard_semantics_with_optional_characters_and_classes() {
    let m = |spec: &str, name: &str| {
        Filter::parse(spec, TODAY)
            .unwrap()
            .matches(&entry_full(OsString::from(name), 1, TODAY))
    };
    // Trailing `?` are optional, a `?`-only section keeps one mandatory.
    assert!(m("ab??.*", "ab.x"));
    assert!(m("ab??.*", "abcd.x"));
    assert!(!m("ab??.*", "abcde.x"));
    assert!(m("?.*", "a.x"));
    assert!(!m("?.*", ".x") && !m("?.*", "ab.x"));
    // Stars around classes and literals, backtracking needed.
    assert!(m("*[0-9]*x*.*", "ab1cx9x.t"));
    assert!(!m("*[0-9]*x*.*", "abcx.t"));
    assert!(m("*ab*ab.*", "xabyabab.c"));
    assert!(!m("*ab*ab.*", "xaby.c"));
    assert!(m("a*b?.*", "a__b.c") && m("a*b?.*", "a__bz.c"));
}

// ---- year-first dates ----

#[test]
fn dates_are_read_year_first_too() {
    let file = on(d(2026, 12, 14));
    let other = on(d(2026, 12, 13));
    for s in ["=2026-12-14", "=12-14-2026", "=2026/12/14", "=2026.12.14"] {
        assert!(f(s).matches(&file), "{s}");
        assert!(!f(s).matches(&other), "{s}");
    }
    assert!(f("<2026-12-14").matches(&other));
    assert!(!f("<2026-12-14").matches(&file));
    for s in ["=2026-13-01", "=2026-02-30", "=26-12-14", "=2026-12"] {
        assert_eq!(Filter::parse(s, TODAY), Err(FilterError::BadDate), "{s}");
    }
}

// ---- suggestions from a file ----

#[test]
fn suggestions_of_a_plain_name() {
    let s = filter_suggestions(
        OsStr::new("note.txt"),
        1234,
        time_of(d(2026, 12, 14)),
        Zone::UTC,
    );
    assert_eq!(s, ["note.txt", "note.*", "*.txt", "=s1234", "=2026-12-14"]);
}

#[test]
fn every_suggestion_matches_its_file() {
    let mut names: Vec<OsString> = [
        "note.txt",
        "Makefile",
        ".bashrc",
        ".config.old",
        "my file.txt",
        "a b.c d",
        "a,b.txt",
        "a;b.t;t",
        "a:b.txt",
        "ab:",
        ":a",
        "a:b:c d",
        "x.a:b",
        "[1].txt",
        "a[b.c]d",
        "a[].[",
        "x].]",
        "[:].txt",
        "-x.txt",
        "-",
        "<a.txt",
        "=b",
        ">c d.e",
        "a*b.txt",
        "a?.?b",
        "*",
        "??",
        "say \"hi\".txt",
        "\"",
        "\"\".\"",
        "trail.",
        "a..",
        "a.b.",
        "...",
        "..x",
        " lead.txt ",
        "Label: x, y.txt",
        "tab\there",
        "Grün Ärger.ÖL",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    names.push(OsString::from_vec(b"bad\xff.n\xfe".to_vec()));
    let date = d(2026, 12, 14);
    for name in names {
        let file = entry_full(name.clone(), 77, date);
        for s in filter_suggestions(&file.name, file.size, file.mtime, Zone::UTC) {
            for case in [false, true] {
                // As the filter line reads it.
                let fl = Filter::parse_cased(s.trim(), TODAY, case)
                    .unwrap_or_else(|e| panic!("{name:?}: {s:?}: {e:?}"))
                    .in_zone(Zone::UTC);
                assert!(fl.matches(&file), "{name:?}: {s:?} does not match");
                assert_eq!(fl.label(), None, "{name:?}: {s:?} has a label");
                assert!(!fl.is_default(), "{name:?}: {s:?}");
            }
        }
    }
}

#[test]
fn suggested_names_are_literal() {
    for (name, near) in [
        ("a*b.txt", "axxb.txt"),
        ("a?.txt", "ab.txt"),
        ("[12].txt", "1.txt"),
        ("a b.txt", "a.txt"),
        ("-x", "y"),
        ("a:b", "b"),
        ("a..", "a"),
    ] {
        let s = filter_suggestions(OsStr::new(name), 0, time_of(TODAY), Zone::UTC);
        assert!(f(&s[0]).matches(&entry(name)), "{name}: {}", s[0]);
        assert!(!f(&s[0]).matches(&entry(near)), "{name}: {}", s[0]);
    }
}

// ---- local time (the file windows show local time) ----

/// 2026-12-15 23:30 UTC: 16.12. 00:30 at UTC+1, 15.12. 18:30 at UTC-5.
fn late_evening_utc() -> FileEntry {
    FileEntry {
        mtime: UNIX_EPOCH + Duration::from_secs(1_797_377_400),
        ..entry("x.txt")
    }
}

#[test]
fn date_specs_use_the_local_date_of_the_file() {
    let e = late_evening_utc();
    let at = |s: &str, zone| f(s).in_zone(zone).matches(&e);
    let cet = Zone::Fixed(3600);
    assert!(at("=2026-12-16", cet));
    assert!(!at("=2026-12-15", cet));
    assert!(at(">2026-12-15", cet));
    assert!(at("=2026-12-15", Zone::UTC));
    assert!(at("=2026-12-15", Zone::Fixed(-5 * 3600)));
    assert!(!at("=2026-12-16", Zone::Fixed(-5 * 3600)));
}

#[test]
fn the_suggested_date_is_the_local_date() {
    let e = late_evening_utc();
    let s = filter_suggestions(&e.name, 0, e.mtime, Zone::Fixed(3600));
    assert_eq!(s[4], "=2026-12-16");
    let s = filter_suggestions(&e.name, 0, e.mtime, Zone::UTC);
    assert_eq!(s[4], "=2026-12-15");
}

#[test]
fn today_can_be_resolved_again() {
    let mut fl = Filter::parse("=TODAY,<TODAY-9,-=TODAY-1,=2006-01-01", TODAY)
        .unwrap()
        .in_zone(Zone::UTC);
    assert_eq!(fl.today(), Some(TODAY));
    assert!(fl.matches(&on(d(2006, 6, 15))));
    assert!(!fl.matches(&on(d(2006, 6, 16))));
    fl.rebase_today(d(2006, 6, 16));
    assert_eq!(fl.today(), Some(d(2006, 6, 16)));
    assert!(fl.matches(&on(d(2006, 6, 16))));
    assert!(!fl.matches(&on(d(2006, 6, 15))));
    assert!(fl.matches(&on(d(2006, 6, 6))));
    assert!(!fl.matches(&on(d(2006, 6, 7))));
    assert!(fl.matches(&on(d(2006, 1, 1))), "fixed dates stay");
    // Equal to the filter parsed on the new day.
    let fresh = Filter::parse("=TODAY,<TODAY-9,-=TODAY-1,=2006-01-01", d(2006, 6, 16))
        .unwrap()
        .in_zone(Zone::UTC);
    assert_eq!(fl, fresh);
}

#[test]
fn rebasing_today_groups_the_specs_anew() {
    // On the 16th `>=TODAY,<=2026-12-16` is one range (16th only); on the
    // 17th the two specs no longer form a range and are OR-ed, as when
    // typed on the 17th.
    let spec = ">=TODAY,<=2026-12-16";
    let on16 = |s: &str| {
        Filter::parse(s, d(2026, 12, 16))
            .unwrap()
            .in_zone(Zone::UTC)
    };
    let mut fl = on16(spec);
    assert!(fl.matches(&on(d(2026, 12, 16))));
    assert!(!fl.matches(&on(d(2026, 12, 1))));
    fl.rebase_today(d(2026, 12, 17));
    let fresh = Filter::parse(spec, d(2026, 12, 17))
        .unwrap()
        .in_zone(Zone::UTC);
    assert_eq!(fl, fresh);
    for day in [1, 16, 17, 30] {
        let e = on(d(2026, 12, day));
        assert_eq!(fl.matches(&e), fresh.matches(&e), "{day}");
        assert!(fl.matches(&e), "{day}");
    }
    // And back: a range again.
    fl.rebase_today(d(2026, 12, 16));
    assert_eq!(fl, on16(spec));
}

#[test]
fn a_filter_without_today_does_not_change() {
    let mut fl = f("=2006-06-15 *.txt");
    assert_eq!(fl.today(), None);
    let before = fl.clone();
    fl.rebase_today(d(2007, 1, 1));
    assert_eq!(fl, before);
}
