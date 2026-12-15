// SPDX-License-Identifier: GPL-3.0-or-later

//! The compare logic: matching two file lists by name, size, date and
//! content.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tzw_core::compare::{
    ignore_time_difference, matches, same_content, same_stream, Aborted, BinaryRule, Criteria,
    Identical, Item, SizeRule, Tolerance,
};
use tzw_core::tree::CancelToken;

/// A moment `secs` seconds (negative: before) from the epoch.
fn at(secs: i64) -> SystemTime {
    at_ms(secs * 1000)
}

fn at_ms(ms: i64) -> SystemTime {
    if ms >= 0 {
        UNIX_EPOCH + Duration::from_millis(ms as u64)
    } else {
        UNIX_EPOCH - Duration::from_millis(ms.unsigned_abs())
    }
}

fn item(name: &str, size: u64, secs: i64) -> Item {
    Item {
        name: OsString::from(name),
        size,
        mtime: at(secs),
        path: PathBuf::from("/nonexistent").join(name),
    }
}

/// An item for a real file with `content` in `dir`.
fn file(dir: &Path, name: &str, content: &[u8], secs: i64) -> Item {
    let path = dir.join(name);
    fs::write(&path, content).unwrap();
    Item {
        name: OsString::from(name),
        size: content.len() as u64,
        mtime: at(secs),
        path,
    }
}

fn run(first: &[Item], second: &[Item], c: &Criteria) -> Vec<usize> {
    run_tol(first, second, c, Tolerance::default())
}

fn run_tol(first: &[Item], second: &[Item], c: &Criteria, tol: Tolerance) -> Vec<usize> {
    matches(first, second, c, tol, &CancelToken::default(), &mut |_| {}).unwrap()
}

fn crit() -> Criteria {
    Criteria::default()
}

#[test]
fn identical_name_only() {
    let first = [item("a", 1, 10), item("b", 2, 20), item("c", 3, 30)];
    let second = [item("a", 9, 99), item("c", 3, 30)];
    let c = Criteria {
        identical: Some(Identical::Name),
        ..crit()
    };
    assert_eq!(run(&first, &second, &c), vec![0, 2]);
}

#[test]
fn identical_name_and_size_and_date() {
    let first = [
        item("same", 5, 100),
        item("size", 5, 100),
        item("date", 5, 100),
        item("both", 5, 100),
    ];
    let second = [
        item("same", 5, 100),
        item("size", 6, 100),
        item("date", 5, 101),
        item("both", 6, 101),
    ];
    let with = |i| Criteria {
        identical: Some(i),
        ..crit()
    };
    assert_eq!(run(&first, &second, &with(Identical::NameSize)), vec![0, 2]);
    assert_eq!(run(&first, &second, &with(Identical::NameDate)), vec![0, 1]);
    assert_eq!(
        run(&first, &second, &with(Identical::NameSizeDate)),
        vec![0]
    );
}

#[test]
fn unique_has_no_partner() {
    let first = [item("a", 1, 1), item("b", 1, 1), item("c", 1, 1)];
    let second = [item("b", 7, 7)];
    let c = Criteria {
        unique: true,
        ..crit()
    };
    assert_eq!(run(&first, &second, &c), vec![0, 2]);
    // Unique combines with the others with "or".
    let c = Criteria {
        unique: true,
        identical: Some(Identical::Name),
        ..crit()
    };
    assert_eq!(run(&first, &second, &c), vec![0, 1, 2]);
}

#[test]
fn newer_and_older() {
    let first = [
        item("new", 1, 200),
        item("old", 1, 100),
        item("eq", 1, 150),
        item("alone", 1, 999),
    ];
    let second = [item("new", 1, 100), item("old", 1, 200), item("eq", 1, 150)];
    let newer = Criteria {
        newer: true,
        ..crit()
    };
    let older = Criteria {
        older: true,
        ..crit()
    };
    let both = Criteria {
        newer: true,
        older: true,
        ..crit()
    };
    assert_eq!(run(&first, &second, &newer), vec![0]);
    assert_eq!(run(&first, &second, &older), vec![1]);
    assert_eq!(run(&first, &second, &both), vec![0, 1]);
}

#[test]
fn size_smaller_larger_differ() {
    let first = [
        item("s", 1, 0),
        item("l", 9, 0),
        item("e", 5, 0),
        item("x", 1, 0),
    ];
    let second = [item("s", 5, 0), item("l", 5, 0), item("e", 5, 0)];
    let with = |r| Criteria {
        size: Some(r),
        ..crit()
    };
    assert_eq!(run(&first, &second, &with(SizeRule::Smaller)), vec![0]);
    assert_eq!(run(&first, &second, &with(SizeRule::Larger)), vec![1]);
    assert_eq!(run(&first, &second, &with(SizeRule::Differ)), vec![0, 1]);
}

#[test]
fn binary_same_and_different() {
    let d1 = tempfile::tempdir().unwrap();
    let d2 = tempfile::tempdir().unwrap();
    let first = [
        file(d1.path(), "same", b"hello", 0),
        file(d1.path(), "diff", b"hello", 0),
        file(d1.path(), "len", b"hello", 0),
        file(d1.path(), "alone", b"hello", 0),
    ];
    let second = [
        file(d2.path(), "same", b"hello", 0),
        file(d2.path(), "diff", b"hellO", 0),
        file(d2.path(), "len", b"hello!", 0),
    ];
    let with = |r| Criteria {
        binary: Some(r),
        ..crit()
    };
    assert_eq!(run(&first, &second, &with(BinaryRule::Same)), vec![0]);
    assert_eq!(
        run(&first, &second, &with(BinaryRule::Different)),
        vec![1, 2]
    );
}

#[test]
fn binary_and_size_combine_with_and() {
    let d1 = tempfile::tempdir().unwrap();
    let d2 = tempfile::tempdir().unwrap();
    // Same date everywhere; "a" differs in content only, "b" in content
    // and size, "c" in size only (content is not equal either, then).
    let first = [
        file(d1.path(), "a", b"aaaa", 5),
        file(d1.path(), "b", b"bbbb", 5),
        file(d1.path(), "c", b"cc", 5),
    ];
    let second = [
        file(d2.path(), "a", b"aaab", 5),
        file(d2.path(), "b", b"bbbbbb", 5),
        file(d2.path(), "c", b"cc", 5),
    ];
    let c = Criteria {
        size: Some(SizeRule::Differ),
        binary: Some(BinaryRule::Different),
        ..crit()
    };
    assert_eq!(run(&first, &second, &c), vec![1]);
    let c = Criteria {
        identical: Some(Identical::NameDate),
        binary: Some(BinaryRule::Different),
        ..crit()
    };
    assert_eq!(run(&first, &second, &c), vec![0, 1]);
    let c = Criteria {
        identical: Some(Identical::NameDate),
        binary: Some(BinaryRule::Same),
        ..crit()
    };
    assert_eq!(run(&first, &second, &c), vec![2]);
}

#[test]
fn binary_with_unique_combines_with_or() {
    let d1 = tempfile::tempdir().unwrap();
    let d2 = tempfile::tempdir().unwrap();
    let first = [
        file(d1.path(), "same", b"x", 0),
        file(d1.path(), "diff", b"x", 0),
        file(d1.path(), "alone", b"x", 0),
    ];
    let second = [
        file(d2.path(), "same", b"x", 0),
        file(d2.path(), "diff", b"y", 0),
    ];
    let c = Criteria {
        unique: true,
        binary: Some(BinaryRule::Same),
        ..crit()
    };
    assert_eq!(run(&first, &second, &c), vec![0, 2]);
}

#[test]
fn case_option_changes_matching() {
    let first = [
        item("Readme.TXT", 1, 0),
        item("Ärger", 1, 0),
        item("x", 1, 0),
    ];
    let second = [item("README.txt", 1, 0), item("äRGER", 1, 0)];
    let sensitive = Criteria {
        identical: Some(Identical::Name),
        ..crit()
    };
    assert!(sensitive.case_sensitive);
    assert_eq!(run(&first, &second, &sensitive), Vec::<usize>::new());
    let insensitive = Criteria {
        case_sensitive: false,
        ..sensitive
    };
    assert_eq!(run(&first, &second, &insensitive), vec![0, 1]);
    // Two names on the second side that fold to the same: the first one
    // in listing order is the partner.
    let second = [item("readme.txt", 1, 50), item("README.TXT", 1, 0)];
    let c = Criteria {
        identical: Some(Identical::NameDate),
        case_sensitive: false,
        ..crit()
    };
    assert_eq!(run(&first, &second, &c), Vec::<usize>::new());
}

#[test]
fn non_utf8_names_compare_as_bytes() {
    let raw = |b: &[u8]| Item {
        name: OsString::from_vec(b.to_vec()),
        size: 1,
        mtime: at(0),
        path: PathBuf::from("/nonexistent"),
    };
    let first = [raw(b"a\xffB"), raw(b"a\xfeB"), raw(b"\xe4")];
    let second = [raw(b"A\xffb"), raw(b"a\xfeB")];
    let c = Criteria {
        identical: Some(Identical::Name),
        ..crit()
    };
    assert_eq!(run(&first, &second, &c), vec![1]);
    // Without case, non-UTF-8 names are folded in ASCII only: 0xff stays.
    let c = Criteria {
        case_sensitive: false,
        ..c
    };
    assert_eq!(run(&first, &second, &c), vec![0, 1]);
    // Latin-1 "ä" (0xe4) is not "Ä" (0xc4) without UTF-8.
    let second = [raw(b"\xc4")];
    assert_eq!(run(&first, &second, &c), Vec::<usize>::new());
}

#[test]
fn empty_criteria_matches_nothing() {
    let c = Criteria::default();
    assert!(c.is_empty());
    assert!(c.case_sensitive);
    let first = [item("a", 1, 0), item("b", 1, 0)];
    let second = [item("a", 1, 0)];
    assert_eq!(run(&first, &second, &c), Vec::<usize>::new());
    // The case option alone selects nothing either.
    let c = Criteria {
        case_sensitive: false,
        ..crit()
    };
    assert!(c.is_empty());
    assert!(!Criteria {
        unique: true,
        ..crit()
    }
    .is_empty());
}

#[test]
fn two_second_tolerance() {
    let tol = Tolerance {
        two_seconds: true,
        one_hour: false,
    };
    let none = Tolerance::default();
    assert!(ignore_time_difference(at(100), at(100), none));
    assert!(!ignore_time_difference(at(100), at_ms(100_001), none));
    assert!(ignore_time_difference(at(100), at(102), tol));
    assert!(ignore_time_difference(at(102), at(100), tol));
    assert!(!ignore_time_difference(at(100), at_ms(102_001), tol));
    assert!(!ignore_time_difference(at(0), at(3600), tol));
    // Newer and Older follow the tolerance.
    let first = [item("a", 1, 102)];
    let second = [item("a", 1, 100)];
    let newer = Criteria {
        newer: true,
        ..crit()
    };
    assert_eq!(run(&first, &second, &newer), vec![0]);
    assert_eq!(run_tol(&first, &second, &newer, tol), Vec::<usize>::new());
}

#[test]
fn one_hour_tolerance_is_exact() {
    let hour = Tolerance {
        two_seconds: false,
        one_hour: true,
    };
    let both = Tolerance {
        two_seconds: true,
        one_hour: true,
    };
    assert!(ignore_time_difference(at(0), at(3600), hour));
    assert!(ignore_time_difference(at(3600), at(0), hour));
    assert!(!ignore_time_difference(at(0), at(3601), hour));
    assert!(!ignore_time_difference(at(0), at_ms(3_600_001), hour));
    assert!(!ignore_time_difference(at(0), at(1), hour));
    assert!(!ignore_time_difference(at(0), at(7200), hour));
    // With both: one hour give or take two seconds.
    assert!(ignore_time_difference(at(0), at(3602), both));
    assert!(ignore_time_difference(at(0), at(3598), both));
    assert!(!ignore_time_difference(at(0), at(3603), both));
    let first = [item("a", 1, 3600)];
    let second = [item("a", 1, 0)];
    let c = Criteria {
        identical: Some(Identical::NameDate),
        ..crit()
    };
    assert_eq!(run_tol(&first, &second, &c, hour), vec![0]);
}

#[test]
fn times_before_1970() {
    let tol = Tolerance {
        two_seconds: true,
        one_hour: true,
    };
    assert!(ignore_time_difference(at(-1), at(1), tol));
    assert!(ignore_time_difference(at(-3600), at(0), tol));
    assert!(!ignore_time_difference(at(-5), at(-1), tol));
    let first = [item("a", 1, -100), item("b", 1, -200)];
    let second = [item("a", 1, -200), item("b", 1, 100)];
    let newer = Criteria {
        newer: true,
        ..crit()
    };
    let older = Criteria {
        older: true,
        ..crit()
    };
    assert_eq!(run(&first, &second, &newer), vec![0]);
    assert_eq!(run(&first, &second, &older), vec![1]);
}

#[test]
fn an_unreadable_file_counts_as_different() {
    let d1 = tempfile::tempdir().unwrap();
    let d2 = tempfile::tempdir().unwrap();
    let real = file(d1.path(), "real", b"data", 0);
    // A link to an equal file is not followed.
    let target = d2.path().join("target");
    fs::write(&target, b"data").unwrap();
    let link = d2.path().join("link");
    symlink(&target, &link).unwrap();
    let missing = d2.path().join("missing");
    let cancel = CancelToken::default();
    assert_eq!(same_content(&real.path, &target, &cancel), Ok(true));
    assert_eq!(same_content(&real.path, &link, &cancel), Ok(false));
    assert_eq!(same_content(&link, &real.path, &cancel), Ok(false));
    assert_eq!(same_content(&real.path, &missing, &cancel), Ok(false));
    assert_eq!(same_content(&real.path, d2.path(), &cancel), Ok(false));
    let first = [
        real.clone(),
        Item {
            name: "x".into(),
            ..real.clone()
        },
    ];
    let second = [
        Item {
            path: link,
            ..real.clone()
        },
        Item {
            name: "x".into(),
            path: missing,
            ..real
        },
    ];
    let with = |r| Criteria {
        binary: Some(r),
        ..crit()
    };
    assert_eq!(
        run(&first, &second, &with(BinaryRule::Same)),
        Vec::<usize>::new()
    );
    assert_eq!(
        run(&first, &second, &with(BinaryRule::Different)),
        vec![0, 1]
    );
}

#[test]
fn cancel_stops_reading() {
    let d1 = tempfile::tempdir().unwrap();
    let d2 = tempfile::tempdir().unwrap();
    let big = vec![7u8; 300 * 1024];
    let first = [file(d1.path(), "a", &big, 0), file(d1.path(), "b", b"x", 0)];
    let second = [file(d2.path(), "a", &big, 0), file(d2.path(), "b", b"x", 0)];
    let cancel = CancelToken::default();
    cancel.cancel();
    assert_eq!(
        same_content(&first[0].path, &second[0].path, &cancel),
        Err(Aborted)
    );
    let c = Criteria {
        binary: Some(BinaryRule::Same),
        ..crit()
    };
    let r = matches(
        &first,
        &second,
        &c,
        Tolerance::default(),
        &cancel,
        &mut |_| {},
    );
    assert_eq!(r, Err(Aborted));
    // Cancelled while reading: the stream stops after the block it is in.
    let cancel = CancelToken::default();
    let mut a = Counting::new(&big, Some(cancel.clone()));
    let mut b = Counting::new(&big, None);
    assert_eq!(same_stream(&mut a, &mut b, &cancel), Err(Aborted));
    assert!(a.read < big.len());
}

/// A reader over a byte slice that counts the bytes handed out and, if
/// given a token, cancels it on the first read.
struct Counting<'a> {
    data: &'a [u8],
    pos: usize,
    read: usize,
    cancel_on_read: Option<CancelToken>,
}

impl<'a> Counting<'a> {
    fn new(data: &'a [u8], cancel_on_read: Option<CancelToken>) -> Self {
        Counting {
            data,
            pos: 0,
            read: 0,
            cancel_on_read,
        }
    }
}

impl Read for Counting<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(c) = &self.cancel_on_read {
            c.cancel();
        }
        let n = buf.len().min(self.data.len() - self.pos);
        buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        self.read += n;
        Ok(n)
    }
}

#[test]
fn same_size_files_are_read_once() {
    let a_data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    let mut b_data = a_data.clone();
    let cancel = CancelToken::default();
    let mut a = Counting::new(&a_data, None);
    let mut b = Counting::new(&b_data, None);
    assert_eq!(same_stream(&mut a, &mut b, &cancel), Ok(true));
    assert_eq!(a.read, a_data.len());
    assert_eq!(b.read, b_data.len());
    // A difference in the first block stops the reading there.
    b_data[10] ^= 1;
    let mut a = Counting::new(&a_data, None);
    let mut b = Counting::new(&b_data, None);
    assert_eq!(same_stream(&mut a, &mut b, &cancel), Ok(false));
    assert!(a.read <= 64 * 1024);
    assert!(b.read <= 64 * 1024);
    // Through files: equal and different large pairs give the right answer
    // with several partners on one side sharing one file on the other.
    let d1 = tempfile::tempdir().unwrap();
    let d2 = tempfile::tempdir().unwrap();
    let first = [
        file(d1.path(), "a", &a_data, 0),
        file(d1.path(), "b", &a_data, 0),
    ];
    let second = [
        file(d2.path(), "a", &a_data, 0),
        file(d2.path(), "b", &b_data, 0),
    ];
    let c = Criteria {
        binary: Some(BinaryRule::Same),
        ..crit()
    };
    let mut seen = Vec::new();
    let r = matches(
        &first,
        &second,
        &c,
        Tolerance::default(),
        &cancel,
        &mut |n| seen.push(n),
    );
    assert_eq!(r, Ok(vec![0]));
    assert_eq!(seen, vec![1, 2]);
}

#[test]
fn zero_byte_files() {
    let d1 = tempfile::tempdir().unwrap();
    let d2 = tempfile::tempdir().unwrap();
    let first = [file(d1.path(), "e", b"", 0), file(d1.path(), "f", b"", 0)];
    let second = [file(d2.path(), "e", b"", 0), file(d2.path(), "f", b"x", 0)];
    let cancel = CancelToken::default();
    assert_eq!(
        same_content(&first[0].path, &second[0].path, &cancel),
        Ok(true)
    );
    let same = Criteria {
        binary: Some(BinaryRule::Same),
        ..crit()
    };
    assert_eq!(run(&first, &second, &same), vec![0]);
    let differ = Criteria {
        size: Some(SizeRule::Differ),
        ..crit()
    };
    assert_eq!(run(&first, &second, &differ), vec![1]);
    // Empty lists.
    assert_eq!(run(&[], &second, &same), Vec::<usize>::new());
    let unique = Criteria {
        unique: true,
        ..crit()
    };
    assert_eq!(run(&first, &[], &unique), vec![0, 1]);
}
