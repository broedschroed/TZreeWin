// SPDX-License-Identifier: GPL-3.0-or-later

//! `Zone::Local` takes summer time per file. This binary holds a single
//! test: it sets `TZ` for the whole process (a POSIX rule, no time-zone
//! database needed), so the result does not depend on the machine.

use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tzw_core::filter::{filter_suggestions, Date, Filter};
use tzw_core::localtime::Zone;
use tzw_core::tree::FileEntry;

extern "C" {
    /// POSIX: reads `TZ` again (not bound by the `libc` crate).
    fn tzset();
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn file(mtime: SystemTime) -> FileEntry {
    FileEntry {
        name: "x.txt".into(),
        size: 0,
        mtime,
        mode: 0o644,
        id: (0, 0),
        tags: 0,
    }
}

#[test]
fn local_zone_uses_the_offset_of_each_moment() {
    // Central Europe: UTC+1, summer UTC+2 (last Sunday of March to last
    // Sunday of October).
    std::env::set_var("TZ", "CET-1CEST,M3.5.0,M10.5.0/3");
    // SAFETY: no other thread of this process reads the environment or the
    // time zone (one test in this binary).
    unsafe { tzset() };

    let summer = at(1_784_154_600); // 2026-07-15 22:30 UTC = 07-16 00:30 CEST
    let winter = at(1_797_377_400); // 2026-12-15 23:30 UTC = 12-16 00:30 CET
    let pre_summer = at(1_784_151_000); // 2026-07-15 21:30 UTC = 23:30 CEST
    assert_eq!(Zone::Local.offset_at(1_784_154_600), 7200);
    assert_eq!(Zone::Local.offset_at(1_797_377_400), 3600);
    let d = |y, m, d| Date { y, m, d };
    assert_eq!(Zone::Local.date(summer), d(2026, 7, 16));
    assert_eq!(Zone::Local.date(winter), d(2026, 12, 16));
    assert_eq!(Zone::Local.date(pre_summer), d(2026, 7, 15));

    // The filter and the suggestion agree with that, whatever the
    // offset today is.
    let today = d(2026, 12, 16);
    let f = |s: &str| Filter::parse(s, today).unwrap().in_zone(Zone::Local);
    assert!(f("=2026-07-16").matches(&file(summer)));
    assert!(!f("=2026-07-15").matches(&file(summer)));
    assert!(f("=2026-07-15").matches(&file(pre_summer)));
    assert!(f("=2026-12-16").matches(&file(winter)));
    assert!(f("=TODAY").matches(&file(winter)));
    let s = filter_suggestions("x.txt".as_ref(), 0, summer, Zone::Local);
    assert_eq!(s[4], "=2026-07-16");
}
