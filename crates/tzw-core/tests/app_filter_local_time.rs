// SPDX-License-Identifier: GPL-3.0-or-later

//! The date filter, `TODAY` and the suggested date go by local time, as the
//! file windows show it. The zone is fixed, so the machine's does not
//! matter.

mod common;

use std::fs;
use std::time::{Duration, UNIX_EPOCH};

use common::*;
use tzw_core::app::App;
use tzw_core::filter::Date;
use tzw_core::localtime::Zone;

/// `late.txt` 2026-12-15 23:30 UTC (16.12. 00:30 at UTC+1), `early.txt`
/// 2026-12-15 08:00 UTC; the app in UTC+1, in the file window.
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["late.txt", "early.txt"]);
    for (n, secs) in [("late.txt", 1_797_377_400), ("early.txt", 1_797_321_600)] {
        fs::File::options()
            .write(true)
            .open(t.path().join(n))
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }
    let mut app = app_on(t.path());
    app.set_zone(Zone::Fixed(3600));
    press(&mut app, "Enter");
    (t, app)
}

fn names(app: &App) -> Vec<String> {
    let t = app.tree();
    let mut v: Vec<String> = (app.visible_files().iter())
        .map(|r| t.files(r.dir)[r.idx].name.to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn filter(app: &mut App, text: &str) {
    press(app, "f");
    set_line(app, text);
    press(app, "Enter");
}

fn day(d: u8) -> Date {
    Date { y: 2026, m: 12, d }
}

#[test]
fn a_date_spec_matches_the_local_date() {
    let (_t, mut app) = sample();
    filter(&mut app, "=2026-12-16");
    assert_eq!(names(&app), ["late.txt"]);
    filter(&mut app, "=2026-12-15");
    assert_eq!(names(&app), ["early.txt"]);
}

#[test]
fn tab_suggests_the_local_date() {
    let (_t, mut app) = sample();
    filter(&mut app, "late.txt");
    press(&mut app, "f");
    press(&mut app, "S-Tab");
    assert_eq!(app.input().unwrap().1.text, "=2026-12-16");
}

#[test]
fn today_is_the_local_date() {
    let (_t, mut app) = sample();
    app.set_today(day(16));
    filter(&mut app, "=TODAY");
    assert_eq!(names(&app), ["late.txt"]);
}

#[test]
fn an_active_today_filter_follows_midnight_on_the_next_refresh() {
    let (_t, mut app) = sample();
    app.set_today(day(15));
    filter(&mut app, "=TODAY");
    assert_eq!(names(&app), ["early.txt"]);
    // Midnight passes.
    app.set_today(day(16));
    app.refresh();
    assert_eq!(names(&app), ["late.txt"]);
    assert_eq!(app.pane().filter.today(), Some(day(16)));
    assert_eq!(app.pane().filter_text, "=TODAY", "the text stays");
}

#[test]
fn without_a_fixed_date_today_is_the_clock_in_the_zone() {
    let (_t, app) = sample();
    assert_eq!(app.today(), Zone::Fixed(3600).today());
}
