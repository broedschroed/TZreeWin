// SPDX-License-Identifier: GPL-3.0-or-later

//! New date (N, Ctrl-N, N in the directory window): the prompt, its keys and
//! the job it starts. Everything happens in temporary directories.
//!
//! Every test calls [`zone`] first: it fixes the local time zone of this
//! test process to UTC, so the times shown do not depend on the machine.

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::Once;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::*;
use tzw_core::app::{App, Effect, OpRequest};
use tzw_core::keys::Window;
use tzw_core::newdate::{DateSpec, Which};

extern "C" {
    fn tzset();
}

fn zone() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::env::set_var("TZ", "UTC0");
        // SAFETY: called once, before any test of this process reads the
        // local time (every test waits here first).
        unsafe { tzset() };
    });
}

/// 2020-09-13 12:26:40 UTC.
const A_TIME: u64 = 1_600_000_000;
/// 2021-01-01 00:00:00 UTC.
const B_TIME: u64 = 1_609_459_200;

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap().as_secs()
}

fn set_times(path: &Path, accessed: SystemTime, modified: SystemTime) {
    let f = fs::File::open(path).unwrap();
    f.set_times(
        fs::FileTimes::new()
            .set_accessed(accessed)
            .set_modified(modified),
    )
    .unwrap();
}

fn written(path: &Path) -> u64 {
    secs(fs::symlink_metadata(path).unwrap().modified().unwrap())
}

fn accessed(path: &Path) -> u64 {
    secs(fs::symlink_metadata(path).unwrap().accessed().unwrap())
}

fn label(app: &App) -> String {
    app.input().expect("a prompt").0
}

fn line(app: &App) -> String {
    app.input().expect("a prompt").1.text.clone()
}

fn current_name(app: &App) -> String {
    let r = app.cursor().file.expect("a highlighted file");
    app.tree().files(r.dir)[r.idx]
        .name
        .to_string_lossy()
        .into_owned()
}

fn tagged(app: &App) -> Vec<String> {
    let t = app.tree();
    app.visible_files()
        .iter()
        .filter(|r| t.is_tagged(&t.files(r.dir)[r.idx]))
        .map(|r| t.files(r.dir)[r.idx].name.to_string_lossy().into_owned())
        .collect()
}

/// `a.txt` (written at [`A_TIME`]), `b.txt` ([`B_TIME`]), a directory `d`
/// (written at [`B_TIME`]) and a link `l` to `a.txt`.
fn sample() -> (tempfile::TempDir, App) {
    zone();
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt", "b.txt", "d/inner"]);
    symlink(t.path().join("a.txt"), t.path().join("l")).unwrap();
    set_times(&t.path().join("a.txt"), at(A_TIME), at(A_TIME));
    set_times(&t.path().join("b.txt"), at(B_TIME), at(B_TIME));
    set_times(&t.path().join("d"), at(B_TIME), at(B_TIME));
    let app = app_on(t.path());
    (t, app)
}

#[test]
fn n_opens_the_prompt_with_the_written_time() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter n");
    assert_eq!(label(&app), "New date (set, written) of a.txt:");
    assert_eq!(line(&app), "2020-09-13 12:26:40");
}

#[test]
fn enter_starts_a_date_job_for_the_file() {
    let (t, mut app) = sample();
    press(&mut app, "Enter n");
    set_line(&mut app, "2019-05-06 07:08:09");
    let fx = press(&mut app, "Enter");
    let plan = fx
        .iter()
        .find_map(|e| match e {
            Effect::StartOp(OpRequest::Date(p)) => Some(p.clone()),
            _ => None,
        })
        .expect("a date job");
    assert_eq!(plan.targets.len(), 1);
    assert_eq!(plan.which, Which::Written);
    assert!(!plan.untag);
    assert!(matches!(plan.spec, DateSpec::Set { .. }));
    assert!(app.input().is_none());
    run_effects(&mut app, fx);
    // 2019-05-06 07:08:09 UTC.
    assert_eq!(written(&t.path().join("a.txt")), 1_557_126_489);
    assert_eq!(accessed(&t.path().join("a.txt")), A_TIME);
    assert_eq!(written(&t.path().join("b.txt")), B_TIME);
    assert_eq!(app.message(), Some("1 dated"));
    assert_eq!(app.histories().newdate.entries(), ["2019-05-06 07:08:09"]);
}

#[test]
fn ctrl_n_works_on_the_tagged_files_and_untags_them() {
    let (t, mut app) = sample();
    press(&mut app, "Enter C-t C-n");
    assert_eq!(label(&app), "New date (set, written) of 3 tagged files:");
    // Set mode starts with the time of the first one.
    assert_eq!(line(&app), "2020-09-13 12:26:40");
    press(&mut app, "F9 F9");
    assert_eq!(
        label(&app),
        "New date (increment, written) of 3 tagged files:"
    );
    set_line(&mut app, "2020-01-01 00:00:00 +1d");
    act(&mut app, "Enter");
    // In list order: a.txt, b.txt, then the link (skipped).
    assert_eq!(written(&t.path().join("a.txt")), 1_577_836_800);
    assert_eq!(written(&t.path().join("b.txt")), 1_577_836_800 + 86_400);
    assert_eq!(tagged(&app), ["l"]);
    let m = app.message().unwrap();
    assert!(m.starts_with("2 dated, 1 skipped"), "{m}");
}

#[test]
fn n_in_the_directory_window_dates_the_directory() {
    let (t, mut app) = sample();
    go(&mut app, "d");
    press(&mut app, "n");
    assert_eq!(label(&app), "New date (set, written) of d:");
    assert_eq!(line(&app), "2021-01-01 00:00:00");
    set_line(&mut app, "2019-05-06 07:08:09");
    act(&mut app, "Enter");
    assert_eq!(written(&t.path().join("d")), 1_557_126_489);
    assert_eq!(*app.window(), Window::Dir);
}

#[test]
fn f6_puts_now() {
    let (t, mut app) = sample();
    press(&mut app, "Enter n C-Backspace F6");
    let text = line(&app);
    assert_eq!(text.len(), "2020-09-13 12:26:40".len(), "{text}");
    let before = secs(SystemTime::now());
    act(&mut app, "Enter");
    let got = written(&t.path().join("a.txt"));
    let after = secs(SystemTime::now());
    assert!(before - 2 <= got && got <= after, "{got} {before} {after}");
    // Not in adjust mode.
    press(&mut app, "n F9");
    assert_eq!(press(&mut app, "F6"), [Effect::Beep]);
    assert_eq!(line(&app), "");
}

#[test]
fn tab_puts_the_original_time() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter n");
    set_line(&mut app, "1999-01-01");
    press(&mut app, "Tab");
    assert_eq!(line(&app), "2020-09-13 12:26:40");
    // The time F7 chose.
    press(&mut app, "Esc Down n");
    set_line(&mut app, "x");
    press(&mut app, "F7 Tab");
    assert_eq!(line(&app), "2021-01-01 00:00:00");
    // Not in adjust mode.
    press(&mut app, "F9");
    assert_eq!(press(&mut app, "Tab"), [Effect::Beep]);
    assert_eq!(line(&app), "");
}

#[test]
fn f7_cycles_the_timestamps_and_the_label() {
    let (t, mut app) = sample();
    press(&mut app, "Enter n");
    set_line(&mut app, "2019-05-06 07:08:09");
    press(&mut app, "F7");
    assert_eq!(label(&app), "New date (set, accessed) of a.txt:");
    assert_eq!(line(&app), "2019-05-06 07:08:09");
    press(&mut app, "F7");
    assert_eq!(label(&app), "New date (set, all) of a.txt:");
    press(&mut app, "F7");
    assert_eq!(label(&app), "New date (set, written) of a.txt:");
    press(&mut app, "F7");
    act(&mut app, "Enter");
    assert_eq!(accessed(&t.path().join("a.txt")), 1_557_126_489);
    assert_eq!(written(&t.path().join("a.txt")), A_TIME);
}

#[test]
fn f9_cycles_the_modes_and_clears_the_line() {
    let (_t, mut app) = sample();
    // One file: set and adjust only.
    press(&mut app, "Enter n F9");
    assert_eq!(label(&app), "New date (adjust, written) of a.txt:");
    assert_eq!(line(&app), "");
    press(&mut app, "F9");
    assert_eq!(label(&app), "New date (set, written) of a.txt:");
    assert_eq!(line(&app), "2020-09-13 12:26:40");
    press(&mut app, "Esc");
    // Tagged files: increment too.
    press(&mut app, "C-t C-n F9");
    assert_eq!(label(&app), "New date (adjust, written) of 3 tagged files:");
    set_line(&mut app, "+1d");
    press(&mut app, "F9");
    assert_eq!(
        label(&app),
        "New date (increment, written) of 3 tagged files:"
    );
    assert_eq!(line(&app), "");
    press(&mut app, "F9");
    assert_eq!(label(&app), "New date (set, written) of 3 tagged files:");
}

#[test]
fn f5_recalls_the_last_line() {
    let (t, mut app) = sample();
    press(&mut app, "Enter n");
    assert_eq!(press(&mut app, "F5"), [Effect::Beep], "nothing yet");
    press(&mut app, "F9");
    set_line(&mut app, "+1h");
    act(&mut app, "Enter");
    assert_eq!(written(&t.path().join("a.txt")), A_TIME + 3600);
    press(&mut app, "Down n");
    assert_eq!(label(&app), "New date (set, written) of b.txt:");
    press(&mut app, "F5");
    // The line and the mode it was given in.
    assert_eq!(line(&app), "+1h");
    assert_eq!(label(&app), "New date (adjust, written) of b.txt:");
    act(&mut app, "Enter");
    assert_eq!(written(&t.path().join("b.txt")), B_TIME + 3600);
}

#[test]
fn f8_takes_the_other_sides_time_in_a_split_screen() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter n");
    assert_eq!(press(&mut app, "F8"), [Effect::Beep], "not split");
    press(&mut app, "Esc F8 Tab Down Tab");
    assert!(app.is_split());
    assert_eq!(current_name(&app), "a.txt");
    press(&mut app, "n");
    assert_eq!(line(&app), "2020-09-13 12:26:40");
    press(&mut app, "F8");
    assert_eq!(line(&app), "2021-01-01 00:00:00");
}

#[test]
fn a_bad_line_keeps_the_prompt_and_shows_the_error() {
    let (t, mut app) = sample();
    press(&mut app, "Enter n");
    set_line(&mut app, "2019-13-01");
    let fx = press(&mut app, "Enter");
    assert_eq!(fx, [Effect::Beep]);
    let l = label(&app);
    assert!(l.starts_with("Error: "), "{l}");
    assert!(l.ends_with("New date (set, written) of a.txt:"), "{l}");
    assert_eq!(line(&app), "2019-13-01");
    assert_eq!(written(&t.path().join("a.txt")), A_TIME);
    assert!(app.histories().newdate.entries().is_empty());
}

#[test]
fn esc_cancels() {
    let (t, mut app) = sample();
    press(&mut app, "Enter n");
    set_line(&mut app, "2019-05-06");
    let fx = press(&mut app, "Esc");
    assert!(!fx.iter().any(|e| matches!(e, Effect::StartOp(_))));
    assert!(app.input().is_none());
    assert_eq!(written(&t.path().join("a.txt")), A_TIME);
    // The next command starts afresh.
    press(&mut app, "n");
    assert_eq!(label(&app), "New date (set, written) of a.txt:");
}

#[test]
fn n_without_a_file_beeps() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter");
    assert_eq!(press(&mut app, "C-n"), [Effect::Beep]);
    assert_eq!(app.message(), Some("No tagged files"));
    assert!(app.input().is_none());
    // A link has no times of its own to set.
    press(&mut app, "End");
    assert_eq!(current_name(&app), "l");
    assert_eq!(press(&mut app, "n"), [Effect::Beep]);
    assert!(app.input().is_none());
    assert!(app.message().unwrap().contains("ymbolic link"));
}

#[test]
fn a_relog_while_the_prompt_is_open_cancels_it() {
    let (t, mut app) = sample();
    press(&mut app, "Enter n");
    let fresh = logged(t.path(), true);
    let root = app.tree().root();
    app.install_log(root, fresh);
    assert!(app.input().is_none());
    assert_eq!(app.message(), Some(tzw_core::app::STALE_MSG));
}

#[test]
fn a_date_sorted_list_follows_the_new_date() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter A-s d");
    let names = |app: &App| -> Vec<String> {
        let t = app.tree();
        (app.visible_files().iter())
            .map(|r| t.files(r.dir)[r.idx].name.to_string_lossy().into_owned())
            .collect()
    };
    let before = names(&app);
    let a = before.iter().position(|n| n == "a.txt").unwrap();
    let b = before.iter().position(|n| n == "b.txt").unwrap();
    assert!(a < b, "{before:?}");
    while current_name(&app) != "a.txt" {
        press(&mut app, "Down");
    }
    press(&mut app, "n");
    set_line(&mut app, "2030-01-01 00:00:00");
    act(&mut app, "Enter");
    let after = names(&app);
    let a = after.iter().position(|n| n == "a.txt").unwrap();
    let b = after.iter().position(|n| n == "b.txt").unwrap();
    assert!(a > b, "{after:?}");
    assert_eq!(current_name(&app), "a.txt", "the highlight goes along");
}

fn nanos(path: &Path) -> u32 {
    fs::symlink_metadata(path)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos()
}

fn starts_a_job(fx: &[Effect]) -> bool {
    fx.iter().any(|e| matches!(e, Effect::StartOp(_)))
}

#[test]
fn enter_on_the_unchanged_time_changes_nothing() {
    let (t, mut app) = sample();
    let a = t.path().join("a.txt");
    // Part of a second the line cannot show.
    let fine = at(A_TIME) + Duration::from_millis(500);
    set_times(&a, fine, fine);
    press(&mut app, "Enter n");
    let fx = press(&mut app, "Enter");
    assert!(!starts_a_job(&fx), "{fx:?}");
    assert!(app.input().is_none());
    assert_eq!(app.message(), Some("Date unchanged"));
    assert_eq!(nanos(&a), 500_000_000);
    // Tab puts the same time back: unchanged as well.
    press(&mut app, "n");
    set_line(&mut app, "1999-01-01");
    let fx = press(&mut app, "Tab Enter");
    assert!(!starts_a_job(&fx), "{fx:?}");
    assert_eq!(app.message(), Some("Date unchanged"));
}

#[test]
fn the_written_time_for_the_accessed_one_is_a_change() {
    let (t, mut app) = sample();
    let a = t.path().join("a.txt");
    set_times(&a, at(B_TIME), at(A_TIME));
    press(&mut app, "Enter n F7");
    let fx = press(&mut app, "Enter");
    assert!(starts_a_job(&fx), "{fx:?}");
    run_effects(&mut app, fx);
    assert_eq!(accessed(&a), A_TIME);
}

#[test]
fn ctrl_n_on_the_first_files_time_sets_all_to_it() {
    let (t, mut app) = sample();
    press(&mut app, "Enter C-t C-n");
    assert_eq!(line(&app), "2020-09-13 12:26:40");
    let fx = press(&mut app, "Enter");
    assert!(starts_a_job(&fx), "{fx:?}");
    run_effects(&mut app, fx);
    assert_eq!(written(&t.path().join("b.txt")), A_TIME);
}
