// SPDX-License-Identifier: GPL-3.0-or-later

//! Ctrl-F7 / F8 / F9 (tag branch) and Tab in the filter prompt. Everything
//! happens in temporary directories.

mod common;

use std::fs;
use std::time::{Duration, UNIX_EPOCH};

use common::{press, set_line};
use tzw_core::app::App;
use tzw_core::filter::Date;
use tzw_core::keys::{Key, KeyCode};
use tzw_core::localtime::Zone;
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};

fn app_of(p: &std::path::Path) -> App {
    let mut tree = Tree::new(p.to_path_buf());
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
    let mut app = App::new(tree);
    // The suggested date does not depend on the machine's zone.
    app.set_zone(Zone::UTC);
    app
}

/// root: r.txt; a: f.txt g.bin; a/a1: h.txt; b: i.txt. The highlight is on
/// `a`.
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir_all(p.join("a/a1")).unwrap();
    fs::create_dir(p.join("b")).unwrap();
    for n in ["r.txt", "a/f.txt", "a/g.bin", "a/a1/h.txt", "b/i.txt"] {
        fs::write(p.join(n), n).unwrap();
    }
    let mut app = app_of(p);
    press(&mut app, "Down");
    (t, app)
}

fn ctrl_f(app: &mut App, n: u8) {
    app.handle_key(Key::ctrl(KeyCode::F(n)));
}

/// The tagged files of the whole tree, sorted.
fn tagged(app: &App) -> Vec<String> {
    let tree = app.tree();
    let mut out: Vec<String> = tree
        .attached_dirs()
        .into_iter()
        .flat_map(|d| {
            tree.files(d)
                .iter()
                .filter(|f| tree.is_tagged(f))
                .map(|f| f.name.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    out.sort();
    out
}

#[test]
fn ctrl_f7_tags_the_branch_only() {
    let (_t, mut app) = sample();
    let row = app.cursor().row;
    ctrl_f(&mut app, 7);
    assert_eq!(tagged(&app), ["f.txt", "g.bin", "h.txt"]);
    assert_eq!(app.cursor().row, row, "the highlight stays");
}

#[test]
fn ctrl_f8_untags() {
    let (_t, mut app) = sample();
    app.handle_key(Key::ctrl(KeyCode::Char('t')));
    ctrl_f(&mut app, 8);
    assert_eq!(tagged(&app), ["i.txt", "r.txt"]);
}

#[test]
fn ctrl_f9_inverts() {
    let (_t, mut app) = sample();
    press(&mut app, "t Up"); // tags the files of `a`, moves on to `a1`
    press(&mut app, "Home Down");
    ctrl_f(&mut app, 9);
    assert_eq!(tagged(&app), ["h.txt"]);
    ctrl_f(&mut app, 9);
    assert_eq!(tagged(&app), ["f.txt", "g.bin"]);
}

#[test]
fn collapsed_directories_are_included() {
    let (_t, mut app) = sample();
    app.handle_key(Key::plain(KeyCode::F(6)));
    assert_eq!(app.dir_rows().len(), 3, "a1 is hidden");
    ctrl_f(&mut app, 7);
    assert_eq!(tagged(&app), ["f.txt", "g.bin", "h.txt"]);
}

#[test]
fn the_filter_limits_branch_tags() {
    let (_t, mut app) = sample();
    press(&mut app, "f");
    set_line(&mut app, "*.txt");
    press(&mut app, "Enter");
    ctrl_f(&mut app, 7);
    assert_eq!(tagged(&app), ["f.txt", "h.txt"]);
}

/// One file `note.txt`, 1234 bytes, modified 2026-12-14.
fn note() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("note.txt");
    fs::write(&path, vec![0; 1234]).unwrap();
    let day = Date {
        y: 2026,
        m: 12,
        d: 14,
    };
    let secs = day.days_since_epoch() as u64 * 86_400 + 12 * 3600;
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
    let app = app_of(t.path());
    (t, app)
}

fn line(app: &App) -> String {
    app.input().expect("a prompt").1.text.clone()
}

const FORMS: [&str; 5] = ["note.txt", "note.*", "*.txt", "=s1234", "=2026-12-14"];

#[test]
fn tab_cycles_the_five_suggestions() {
    let (_t, mut app) = note();
    press(&mut app, "Enter f");
    for want in FORMS.iter().chain(&FORMS[..1]) {
        press(&mut app, "Tab");
        assert_eq!(line(&app), *want);
    }
    press(&mut app, "Enter");
    assert_eq!(app.pane().filter_text, "note.txt");
}

#[test]
fn shift_tab_starts_at_the_last_suggestion() {
    let (_t, mut app) = note();
    press(&mut app, "Enter f");
    for want in FORMS.iter().rev().chain(&FORMS[4..]) {
        press(&mut app, "S-Tab");
        assert_eq!(line(&app), *want);
    }
    press(&mut app, "Tab");
    assert_eq!(line(&app), FORMS[0]);
}

#[test]
fn tab_after_typing_starts_at_the_first_suggestion() {
    let (_t, mut app) = note();
    press(&mut app, "Enter f");
    set_line(&mut app, "*.txt");
    press(&mut app, "Tab");
    assert_eq!(line(&app), FORMS[0]);
    set_line(&mut app, "zzz");
    press(&mut app, "S-Tab");
    assert_eq!(line(&app), FORMS[4]);
}

#[test]
fn tab_does_nothing_in_the_directory_window() {
    let (_t, mut app) = note();
    press(&mut app, "f");
    press(&mut app, "Tab S-Tab");
    assert_eq!(line(&app), "");
}
