// SPDX-License-Identifier: GPL-3.0-or-later

//! New date: the input and the change of file and directory times.
//!
//! Every test calls [`zone`] first: it fixes the local time zone of this
//! test process (the only one that changes it) to Central European time
//! with its summer time rule, so no result depends on the machine's zone.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::Path;
use std::sync::Once;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tzw_core::app::{run_request, OpRequest};
use tzw_core::chmod::Target;
use tzw_core::newdate::{parse_input, run, Adjust, DatePlan, DateSpec, Mode, Which};
use tzw_core::ops::{OpReport, Phase};
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};

/// Central European time, summer time from the last Sunday of March 02:00
/// to the last Sunday of October 03:00 (as a rule, so no zone files are
/// needed).
const ZONE: &str = "CET-1CEST,M3.5.0,M10.5.0/3";

extern "C" {
    fn tzset();
}

fn zone() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::env::set_var("TZ", ZONE);
        // SAFETY: called once, before any test of this process reads the
        // local time (every test waits here first).
        unsafe { tzset() };
    });
}

fn at(secs: i64) -> SystemTime {
    if secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(secs as u64)
    } else {
        UNIX_EPOCH - Duration::from_secs(secs.unsigned_abs())
    }
}

fn secs(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

fn set_times(path: &Path, accessed: SystemTime, modified: SystemTime) {
    let f = fs::File::options().write(true).open(path).unwrap();
    f.set_times(
        fs::FileTimes::new()
            .set_accessed(accessed)
            .set_modified(modified),
    )
    .unwrap();
}

fn mtime(path: &Path) -> i64 {
    fs::symlink_metadata(path).unwrap().mtime()
}

fn atime(path: &Path) -> i64 {
    fs::symlink_metadata(path).unwrap().atime()
}

fn logged(root: &Path) -> Tree {
    let mut tree = Tree::new(root.to_path_buf());
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    tree
}

fn target(tree: &Tree, name: &str) -> Target {
    let md = fs::symlink_metadata(tree.path(tree.root()).join(name)).unwrap();
    Target {
        dir: tree.root(),
        name: Some(OsString::from(name)),
        ident: Some((md.dev(), md.ino())),
    }
}

fn sub(tree: &Tree, name: &str) -> DirId {
    *tree
        .children(tree.root())
        .iter()
        .find(|c| tree.dir_name(**c) == name)
        .unwrap()
}

/// A directory with `names` as files, each written at `written` and read at
/// `accessed`, logged.
fn sample(names: &[&str], accessed: i64, written: i64) -> (tempfile::TempDir, Tree) {
    let tmp = tempfile::tempdir().unwrap();
    for n in names {
        let p = tmp.path().join(n);
        fs::write(&p, b"x").unwrap();
        set_times(&p, at(accessed), at(written));
    }
    let tree = logged(tmp.path());
    (tmp, tree)
}

fn plan(tree: &Tree, names: &[&str], text: &str, mode: Mode, which: Which) -> DatePlan {
    DatePlan {
        targets: names.iter().map(|n| target(tree, n)).collect(),
        spec: parse_input(text, mode).unwrap(),
        which,
        untag: false,
    }
}

fn go(tree: &mut Tree, plan: &DatePlan) -> OpReport {
    run(tree, plan, &CancelToken::default(), &mut |_| {})
}

const OLD: i64 = 1_000_000_000;

#[test]
fn set_date_and_time_on_a_file() {
    zone();
    let (tmp, mut tree) = sample(&["a"], OLD, OLD);
    let p = plan(
        &tree,
        &["a"],
        "2026-06-15 12:34:56",
        Mode::Set,
        Which::Written,
    );
    let r = go(&mut tree, &p);
    assert_eq!(r.done, 1, "{:?}", r.failed);
    assert_eq!(mtime(&tmp.path().join("a")), 1781519696);
    assert_eq!(atime(&tmp.path().join("a")), OLD);
    // The other spellings of the same moment.
    for text in [
        "06-15-2026 12:34:56",
        "2026/06/15 12:34:56",
        "6.15.2026 12:34:56",
    ] {
        assert_eq!(
            parse_input(text, Mode::Set),
            parse_input("2026-06-15 12:34:56", Mode::Set),
            "{text}"
        );
    }
    assert_eq!(
        parse_input("2026-06-15 12:34", Mode::Set),
        Ok(DateSpec::Set {
            date: Some((2026, 6, 15)),
            time: Some((12, 34, 0)),
        })
    );
    for bad in [
        "",
        "  ",
        "2026-13-01",
        "2026-02-30",
        "2026-06-15 24:00",
        "12:60",
        "x",
        "2026-06-15 12:00 13:00",
    ] {
        assert!(parse_input(bad, Mode::Set).is_err(), "{bad:?}");
    }
}

#[test]
fn blank_date_keeps_the_day() {
    zone();
    let (tmp, mut tree) = sample(&["a"], OLD, 1581318550); // 2020-02-10 08:09:10
    let p = plan(&tree, &["a"], "17:45", Mode::Set, Which::Written);
    assert_eq!(go(&mut tree, &p).done, 1);
    assert_eq!(mtime(&tmp.path().join("a")), 1581353100); // 2020-02-10 17:45:00
}

#[test]
fn blank_time_keeps_the_time() {
    zone();
    let (tmp, mut tree) = sample(&["a"], OLD, 1581318550); // 2020-02-10 08:09:10
    let p = plan(&tree, &["a"], "2021-07-01", Mode::Set, Which::Written);
    assert_eq!(go(&mut tree, &p).done, 1);
    // In summer time now: the same clock time, an hour less from UTC.
    assert_eq!(mtime(&tmp.path().join("a")), 1625119750); // 2021-07-01 08:09:10
}

#[test]
fn adjust_plus_one_month_clamps_the_day() {
    zone();
    let a = Adjust::parse("+1m").unwrap();
    // 2021-01-31 10:00 -> 2021-02-28 10:00
    assert_eq!(a.apply(at(1612083600)).map(secs), Some(1614502800));
    // 2024-01-31 10:00 -> 2024-02-29 10:00 (leap year)
    assert_eq!(a.apply(at(1706691600)).map(secs), Some(1709197200));
    let (tmp, mut tree) = sample(&["a"], OLD, 1612083600);
    let p = plan(&tree, &["a"], "+1m", Mode::Adjust, Which::Written);
    assert_eq!(go(&mut tree, &p).done, 1);
    assert_eq!(mtime(&tmp.path().join("a")), 1614502800);
}

#[test]
fn adjust_years_and_minutes() {
    zone();
    // 2020-02-29 12:00 -> 2021-02-28 11:55
    let a = Adjust::parse("+1y-5n").unwrap();
    assert_eq!(a.apply(at(1582974000)).map(secs), Some(1614509700));
    // 2021-02-28 11:55 -> 2021-02-25 11:55:10
    let b = Adjust::parse("-3d+10se").unwrap();
    assert_eq!(
        b.apply(at(1614509700)).map(secs),
        Some(1614509700 - 3 * 86400 + 10)
    );
    // Days are calendar days: over the change to summer time the clock
    // time stays. 2026-03-29 01:30 CET + 1 day = 2026-03-30 01:30 CEST.
    let d = Adjust::parse("+1d").unwrap();
    assert_eq!(
        d.apply(at(1774744200)).map(secs),
        Some(1774744200 + 86400 - 3600)
    );
    // Hours are hours.
    let h = Adjust::parse("+24h").unwrap();
    assert_eq!(h.apply(at(1774744200)).map(secs), Some(1774744200 + 86400));
    // Whitespace between the parts is allowed in the input line.
    assert_eq!(
        parse_input(" +1y -5n ", Mode::Adjust),
        Ok(DateSpec::Adjust(a))
    );
}

#[test]
fn even_rounds_up_to_an_even_second() {
    zone();
    let e = Adjust::parse("e").unwrap();
    assert_eq!(e.apply(at(1001)).map(secs), Some(1002));
    assert_eq!(e.apply(at(1002)), Some(at(1002)));
    assert_eq!(
        e.apply(at(1002) + Duration::from_millis(500)),
        Some(at(1004))
    );
    assert_eq!(e.apply(at(-3)), Some(at(-2)));
    let (tmp, mut tree) = sample(&["a"], OLD, OLD + 1);
    let p = plan(&tree, &["a"], "+2se", Mode::Adjust, Which::Written);
    assert_eq!(go(&mut tree, &p).done, 1);
    assert_eq!(mtime(&tmp.path().join("a")), OLD + 4);
}

#[test]
fn adjust_syntax_errors() {
    zone();
    for good in [
        "e",
        "+1y-5n",
        "-3d+10se",
        "+0s",
        "+1y+2m+3d-4h+5n-6s",
        "+1d e",
    ] {
        let text: String = good.split_whitespace().collect();
        assert!(Adjust::parse(&text).is_some(), "{good}");
        assert!(parse_input(good, Mode::Adjust).is_ok(), "{good}");
    }
    for bad in [
        "",
        " ",
        "1d",
        "+1x",
        "+d",
        "+",
        "e+1d",
        "ee",
        "+1d+2d",
        "+1.5d",
        "+e",
        "d+1",
        "+99999999999m",
        "+1D",
    ] {
        let text: String = bad.split_whitespace().collect();
        assert!(Adjust::parse(&text).is_none(), "{bad:?}");
        assert!(parse_input(bad, Mode::Adjust).is_err(), "{bad:?}");
    }
    assert_eq!(
        Adjust::parse("+1y-5n"),
        Some(Adjust {
            years: 1,
            minutes: -5,
            ..Adjust::default()
        })
    );
}

#[test]
fn increment_adds_the_step_per_file() {
    zone();
    let names = ["a", "b", "c"];
    let (tmp, mut tree) = sample(&names, OLD, OLD);
    let p = plan(
        &tree,
        &names,
        "2026-01-01 00:00:00 +1h",
        Mode::Increment,
        Which::Written,
    );
    assert_eq!(go(&mut tree, &p).done, 3);
    for (k, n) in names.iter().enumerate() {
        assert_eq!(mtime(&tmp.path().join(n)), 1767222000 + 3600 * k as i64);
    }
    // Without a start each file starts from its own time.
    let p = plan(&tree, &names, "+1d", Mode::Increment, Which::Written);
    assert_eq!(go(&mut tree, &p).done, 3);
    for (k, n) in names.iter().enumerate() {
        assert_eq!(
            mtime(&tmp.path().join(n)),
            1767222000 + 3600 * k as i64 + 86400 * k as i64
        );
    }
    assert_eq!(
        parse_input("2026-01-01 +1h", Mode::Increment),
        Ok(DateSpec::Increment {
            start_date: Some((2026, 1, 1)),
            start_time: None,
            step: Adjust {
                hours: 1,
                ..Adjust::default()
            },
        })
    );
    for bad in ["", "+1h 2026-01-01", "x", "+1h +2h", "2026-01-01 1h"] {
        assert!(parse_input(bad, Mode::Increment).is_err(), "{bad:?}");
    }
}

#[test]
fn accessed_only_leaves_the_written_time() {
    zone();
    let (tmp, mut tree) = sample(&["a"], OLD, OLD + 7);
    let p = plan(
        &tree,
        &["a"],
        "2026-06-15 12:34:56",
        Mode::Set,
        Which::Accessed,
    );
    assert_eq!(go(&mut tree, &p).done, 1);
    assert_eq!(atime(&tmp.path().join("a")), 1781519696);
    assert_eq!(mtime(&tmp.path().join("a")), OLD + 7);
}

#[test]
fn both_sets_both() {
    zone();
    let (tmp, mut tree) = sample(&["a"], OLD, OLD + 7);
    let p = plan(&tree, &["a"], "2026-06-15 12:34:56", Mode::Set, Which::Both);
    assert_eq!(go(&mut tree, &p).done, 1);
    assert_eq!(atime(&tmp.path().join("a")), 1781519696);
    assert_eq!(mtime(&tmp.path().join("a")), 1781519696);
    // Adjust works on each time from its own value.
    let p = plan(&tree, &["a"], "+1s", Mode::Adjust, Which::Both);
    let (tmp2, mut tree2) = sample(&["a"], OLD, OLD + 7);
    let p2 = DatePlan {
        targets: vec![target(&tree2, "a")],
        ..p
    };
    assert_eq!(go(&mut tree2, &p2).done, 1);
    assert_eq!(atime(&tmp2.path().join("a")), OLD + 1);
    assert_eq!(mtime(&tmp2.path().join("a")), OLD + 8);
}

#[test]
fn a_symbolic_link_is_skipped_with_the_reason() {
    zone();
    let (tmp, _) = sample(&["a"], OLD, OLD);
    symlink("a", tmp.path().join("l")).unwrap();
    let mut tree = logged(tmp.path());
    let link_mtime = mtime(&tmp.path().join("l"));
    let p = plan(&tree, &["l"], "2026-06-15 12:34:56", Mode::Set, Which::Both);
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.skipped), (0, 1));
    assert_eq!(
        r.skip_reasons,
        vec![("symbolic link not changed".to_string(), 1)]
    );
    assert_eq!(mtime(&tmp.path().join("a")), OLD);
    assert_eq!(mtime(&tmp.path().join("l")), link_mtime);
}

#[test]
fn a_vanished_file_is_reported_and_the_run_goes_on() {
    zone();
    let (tmp, mut tree) = sample(&["a", "b"], OLD, OLD);
    let p = plan(
        &tree,
        &["a", "b"],
        "2026-06-15 12:34:56",
        Mode::Set,
        Which::Written,
    );
    fs::remove_file(tmp.path().join("a")).unwrap();
    let r = go(&mut tree, &p);
    assert_eq!(r.done, 1);
    assert_eq!(r.failed.len(), 1);
    assert_eq!(r.failed[0].0, tmp.path().join("a"));
    assert_eq!(mtime(&tmp.path().join("b")), 1781519696);
}

#[test]
fn cancel_stops_the_run() {
    zone();
    let names = ["a", "b", "c"];
    let (tmp, mut tree) = sample(&names, OLD, OLD);
    let side = tree.tag_side();
    let root = tree.root();
    for f in tree.files_mut(root) {
        f.set_tagged_on(side, true);
    }
    let mut p = plan(
        &tree,
        &names,
        "2026-06-15 12:34:56",
        Mode::Set,
        Which::Written,
    );
    p.untag = true;
    let cancel = CancelToken::default();
    let mut events = Vec::new();
    let r = run(&mut tree, &p, &cancel, &mut |e| {
        if matches!(e.phase, Phase::End { .. }) {
            cancel.cancel();
        }
        events.push((e.done, e.phase));
    });
    assert_eq!(r.done, 1);
    assert_eq!(
        events,
        vec![(0, Phase::Start), (1, Phase::End { untag: true })]
    );
    assert_eq!(mtime(&tmp.path().join("a")), 1781519696);
    assert_eq!(mtime(&tmp.path().join("b")), OLD);
    assert_eq!(mtime(&tmp.path().join("c")), OLD);
    let tagged: Vec<bool> = tree.files(root).iter().map(|f| f.tagged_on(side)).collect();
    assert_eq!(tagged, vec![false, true, true]);
}

#[test]
fn the_tree_entry_gets_the_new_mtime() {
    zone();
    let (_tmp, mut tree) = sample(&["a"], OLD, OLD);
    let p = plan(
        &tree,
        &["a"],
        "2026-06-15 12:34:56",
        Mode::Set,
        Which::Written,
    );
    assert_eq!(go(&mut tree, &p).done, 1);
    assert_eq!(tree.files(tree.root())[0].mtime, at(1781519696));
}

#[test]
fn dates_before_1970_and_after_2038() {
    zone();
    let (tmp, mut tree) = sample(&["a", "b"], OLD, OLD);
    let p = plan(
        &tree,
        &["a"],
        "1950-05-05 05:05:05",
        Mode::Set,
        Which::Written,
    );
    assert_eq!(go(&mut tree, &p).done, 1);
    assert_eq!(mtime(&tmp.path().join("a")), -620423695);
    let p = plan(&tree, &["b"], "01-01-2100 00:00", Mode::Set, Which::Written);
    assert_eq!(go(&mut tree, &p).done, 1);
    assert_eq!(mtime(&tmp.path().join("b")), 4102441200);
    // Adjust across both ends.
    let back = Adjust::parse("-150y").unwrap();
    let there = back.apply(at(4102441200)).unwrap();
    assert_eq!(
        Adjust::parse("+150y").unwrap().apply(there),
        Some(at(4102441200))
    );
    assert!(secs(there) < 0);
}

#[test]
fn a_step_of_zero_gives_every_file_the_same_time() {
    zone();
    let names = ["a", "b", "c"];
    let (tmp, mut tree) = sample(&names, OLD, OLD);
    let p = plan(
        &tree,
        &names,
        "2026-03-03 03:03:03 +0s",
        Mode::Increment,
        Which::Written,
    );
    assert_eq!(go(&mut tree, &p).done, 3);
    for n in names {
        assert_eq!(mtime(&tmp.path().join(n)), 1772503383);
    }
    // No step at all is a step of zero, too.
    assert_eq!(
        parse_input("2026-03-03 03:03:03", Mode::Increment),
        Ok(DateSpec::Increment {
            start_date: Some((2026, 3, 3)),
            start_time: Some((3, 3, 3)),
            step: Adjust::default(),
        })
    );
}

#[test]
fn an_overflow_is_an_error_for_that_file_only() {
    zone();
    let huge = Adjust::parse("+9223372036854775807s").unwrap();
    assert_eq!(huge.apply(at(OLD)), None);
    assert_eq!(Adjust::parse("+2147483647y").unwrap().apply(at(OLD)), None);
    assert_eq!(
        Adjust::parse("-9223372036854775807d")
            .unwrap()
            .apply(at(OLD)),
        None
    );
    // An increment that overflows only from some file on.
    let names = ["a", "b", "c"];
    let (tmp, mut tree) = sample(&names, OLD, OLD);
    let p = plan(
        &tree,
        &names,
        "+4611686018427387904s",
        Mode::Increment,
        Which::Written,
    );
    let r = go(&mut tree, &p);
    assert_eq!(r.done, 1);
    assert_eq!(r.failed.len(), 2);
    assert_eq!(mtime(&tmp.path().join("a")), OLD);
    assert_eq!(mtime(&tmp.path().join("b")), OLD);
}

#[test]
fn summer_time_gaps_and_overlaps_give_a_time() {
    zone();
    // 02:30 on 2026-03-29 does not exist: the clock jumps from 02:00 to
    // 03:00. Whichever side is taken, the result is within the hour.
    let gap = parse_input("2026-03-29 02:30", Mode::Set).unwrap();
    let (tmp, mut tree) = sample(&["a"], OLD, OLD);
    let p = DatePlan {
        targets: vec![target(&tree, "a")],
        spec: gap,
        which: Which::Written,
        untag: false,
    };
    assert_eq!(go(&mut tree, &p).done, 1);
    let t = mtime(&tmp.path().join("a"));
    assert!((1774744200..=1774747800).contains(&t), "{t}");
    // 02:30 on 2026-10-25 happens twice: one of the two.
    let p = plan(&tree, &["a"], "2026-10-25 02:30", Mode::Set, Which::Written);
    assert_eq!(go(&mut tree, &p).done, 1);
    let t = mtime(&tmp.path().join("a"));
    assert!([1792884600 + 3600, 1792884600 + 7200].contains(&t), "{t}");
    // A file in the second 02:30 keeps it under a change of seconds only.
    let second = at(1792884600 + 7200);
    assert_eq!(
        Adjust::parse("+1s").unwrap().apply(second),
        Some(at(1792884600 + 7201))
    );
}

#[test]
fn a_directory_gets_its_date() {
    zone();
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("d")).unwrap();
    let mut tree = logged(tmp.path());
    let d = sub(&tree, "d");
    let md = fs::symlink_metadata(tmp.path().join("d")).unwrap();
    let p = DatePlan {
        targets: vec![Target {
            dir: d,
            name: None,
            ident: Some((md.dev(), md.ino())),
        }],
        spec: parse_input("2026-06-15 12:34:56", Mode::Set).unwrap(),
        which: Which::Written,
        untag: false,
    };
    assert_eq!(go(&mut tree, &p).done, 1);
    assert_eq!(mtime(&tmp.path().join("d")), 1781519696);
}

#[test]
fn the_request_runs_as_a_job() {
    zone();
    let (tmp, mut tree) = sample(&["a", "b"], OLD, OLD);
    let req = OpRequest::Date(plan(
        &tree,
        &["a", "b"],
        "2026-06-15 12:34:56",
        Mode::Set,
        Which::Written,
    ));
    assert_eq!(req.verb(), "dated");
    assert_eq!(req.activity(), "Setting dates");
    assert_eq!((req.len(), req.total()), (2, Some(2)));
    assert_eq!(req.paths(&tree), vec![tmp.path().to_path_buf()]);
    let mut ends = 0;
    let r = run_request(&mut tree, &req, &CancelToken::default(), &mut |e| {
        ends += usize::from(matches!(e.phase, Phase::End { untag: false }));
    });
    assert_eq!((r.done, ends), (2, 2));
    assert_eq!(mtime(&tmp.path().join("b")), 1781519696);
}

#[test]
fn a_target_not_identified_at_the_start_says_so() {
    zone();
    let (tmp, mut tree) = sample(&["a"], OLD, OLD);
    let mut p = plan(
        &tree,
        &["a"],
        "2026-06-15 12:34:56",
        Mode::Set,
        Which::Written,
    );
    p.targets[0].ident = None;
    let r = go(&mut tree, &p);
    assert_eq!(r.done, 0);
    assert_eq!(r.failed.len(), 1);
    let e = r.failed[0].1.to_string();
    assert!(e.contains("could not be opened"), "{e}");
    assert!(!e.contains("changed meanwhile"), "{e}");
    assert_eq!(mtime(&tmp.path().join("a")), OLD);
}
