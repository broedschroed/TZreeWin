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

fn tagged(app: &App) -> Vec<String> {
    let t = app.tree();
    let mut v: Vec<String> = (app.visible_files().iter())
        .map(|r| &t.files(r.dir)[r.idx])
        .filter(|e| t.is_tagged(e))
        .map(|e| e.name.to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// `=TODAY` applied on the 15th, then midnight passes.
fn after_midnight() -> (tempfile::TempDir, App) {
    let (t, mut app) = sample();
    app.set_today(day(15));
    filter(&mut app, "=TODAY");
    assert_eq!(names(&app), ["early.txt"]);
    app.set_today(day(16));
    (t, app)
}

#[test]
fn a_tag_key_after_midnight_does_not_act_on_yesterdays_list() {
    let (_t, mut app) = after_midnight();
    press(&mut app, "t");
    assert_eq!(names(&app), ["late.txt"], "the list follows the date");
    let msg = app.message().expect("a message").to_owned();
    assert!(msg.contains("2026-12-16"), "{msg}");
    // Nothing tagged: neither yesterday's file nor today's.
    let all = app.tree().root();
    assert!(app
        .tree()
        .files(all)
        .iter()
        .all(|e| !app.tree().is_tagged(e)));
    // The next key acts on the new list.
    press(&mut app, "t");
    assert_eq!(tagged(&app), ["late.txt"]);
}

#[test]
fn ctrl_t_after_midnight_tags_nothing() {
    let (_t, mut app) = after_midnight();
    press(&mut app, "C-t");
    assert_eq!(tagged(&app), Vec::<String>::new());
    press(&mut app, "C-t");
    assert_eq!(tagged(&app), ["late.txt"]);
}

#[test]
fn cursor_movement_after_midnight_moves_on_the_new_list() {
    let (_t, mut app) = after_midnight();
    press(&mut app, "Down");
    assert_eq!(names(&app), ["late.txt"]);
    assert_eq!(app.pane().file_row, 0);
}

#[test]
fn the_clock_tick_follows_midnight() {
    let (_t, mut app) = after_midnight();
    assert!(app.tick(), "the list changed: redraw");
    assert_eq!(names(&app), ["late.txt"]);
    assert!(app.message().is_some_and(|m| m.contains("2026-12-16")));
    assert!(!app.tick(), "nothing new");
}

#[test]
fn the_tick_waits_while_a_prompt_is_open() {
    let (_t, mut app) = after_midnight();
    press(&mut app, "f");
    assert!(!app.tick());
    press(&mut app, "Esc");
    app.tick();
    assert_eq!(names(&app), ["late.txt"]);
}
