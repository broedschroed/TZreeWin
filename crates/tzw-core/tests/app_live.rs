// SPDX-License-Identifier: GPL-3.0-or-later

//! The file window follows a running file operation: the App keeps a copy of
//! the tree, the highlight goes to the file being handled and done files lose
//! their tag at once. Directory commands and Refresh keep the busy screen.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{app_on, go, make, press, set_line};
use tzw_core::app::{run_request, App, Effect, OpRequest};
use tzw_core::keys::Window;
use tzw_core::ops::{OpProgress, OpReport, Phase};
use tzw_core::tree::{CancelToken, Tree};
use tzw_core::view::FileRef;

const DONE: Phase = Phase::End { untag: true };
const KEPT: Phase = Phase::End { untag: false };

fn request(fx: Vec<Effect>) -> OpRequest {
    fx.into_iter()
        .find_map(|e| match e {
            Effect::StartOp(r) => Some(r),
            _ => None,
        })
        .expect("an operation")
}

/// Takes the tree for what `keys` start.
fn start(app: &mut App, keys: &str) -> (OpRequest, Tree) {
    let req = request(press(app, keys));
    let tree = app.take_tree_for_job(&req);
    (req, tree)
}

/// Runs the request on the worker's tree and returns its events.
fn run(req: &OpRequest, tree: &mut Tree) -> (OpReport, Vec<OpProgress>) {
    let mut events = Vec::new();
    let report = run_request(tree, req, &CancelToken::default(), &mut |p| events.push(p));
    (report, events)
}

/// `(name, phase)` of the events of source files.
fn pairs(events: &[OpProgress]) -> Vec<(String, Phase)> {
    events
        .iter()
        .map(|p| {
            let name = p.path.file_name().unwrap().to_string_lossy().into_owned();
            (name, p.phase)
        })
        .collect()
}

fn expect(list: &[(&str, Phase)]) -> Vec<(String, Phase)> {
    list.iter().map(|(n, p)| (n.to_string(), *p)).collect()
}

fn name(app: &App, r: FileRef) -> String {
    app.tree().files(r.dir)[r.idx]
        .name
        .to_string_lossy()
        .into_owned()
}

fn listed_names(app: &App) -> Vec<String> {
    app.visible_files().iter().map(|&r| name(app, r)).collect()
}

fn tagged_names(app: &App) -> Vec<String> {
    app.visible_files()
        .iter()
        .filter(|r| app.tree().is_tagged(&app.tree().files(r.dir)[r.idx]))
        .map(|&r| name(app, r))
        .collect()
}

fn current(app: &App) -> String {
    name(app, app.cursor().file.expect("a highlighted file"))
}

/// Files a to e in a File Window of two rows, all tagged, `b` highlighted.
fn five() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a", "b", "c", "d", "e", "dst/"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t Down");
    app.set_page_rows(2);
    (t, app)
}

fn at(t: &tempfile::TempDir, n: &str) -> PathBuf {
    t.path().join(n)
}

#[test]
fn highlight_follows_the_job() {
    let (t, mut app) = five();
    let (_req, _tree) = start(&mut app, "C-d F4 y");
    assert!(app.is_busy() && app.job_shows_files());
    assert_eq!(listed_names(&app), ["a", "b", "c", "d", "e"]);
    app.job_item(&at(&t, "d"), Phase::Start);
    assert_eq!(current(&app), "d");
    assert_eq!(app.pane().scroll, 2);
    app.job_item(&at(&t, "a"), Phase::Start);
    assert_eq!(current(&app), "a");
    assert_eq!(app.pane().scroll, 0);
    // Paging keeps working on the copy.
    app.job_item(&at(&t, "e"), Phase::Start);
    app.set_page_rows(5);
    assert_eq!(app.pane().scroll, 0);
    // Unknown paths are ignored.
    app.job_item(&at(&t, "nothing"), Phase::Start);
    app.job_item(Path::new("/"), DONE);
    assert_eq!(current(&app), "e");
}

#[test]
fn a_finished_file_loses_its_tag_at_once() {
    let (t, mut app) = five();
    let (_req, _tree) = start(&mut app, "C-d F4 y");
    assert_eq!(app.stats().tagged, 5);
    assert_eq!(app.scope_stats().1.tagged, 5);
    app.job_item(&at(&t, "a"), Phase::Start);
    assert_eq!(tagged_names(&app).len(), 5);
    app.job_item(&at(&t, "a"), DONE);
    assert_eq!(tagged_names(&app), ["b", "c", "d", "e"]);
    assert_eq!(app.stats().tagged, 4);
    assert_eq!(app.scope_stats().1.tagged, 4);
}

#[test]
fn a_failed_file_keeps_it() {
    let (t, mut app) = five();
    let (req, mut tree) = start(&mut app, "C-d F4 y");
    fs::remove_file(at(&t, "b")).unwrap();
    let (report, events) = run(&req, &mut tree);
    assert_eq!((report.done, report.failed.len()), (4, 1));
    for p in &events {
        app.job_item(&p.path, p.phase);
    }
    assert_eq!(tagged_names(&app), ["b"]);
    app.finish_job(tree, &report, false);
    assert_eq!(listed_names(&app), ["b"]);
    assert_eq!(tagged_names(&app), ["b"]);
}

#[test]
fn the_list_keeps_moved_files_until_the_end() {
    let (t, mut app) = five();
    press(&mut app, "C-m");
    set_line(&mut app, &at(&t, "dst").display().to_string());
    let (req, mut tree) = start(&mut app, "Enter n");
    let (report, events) = run(&req, &mut tree);
    for p in &events {
        app.job_item(&p.path, p.phase);
    }
    assert!(!at(&t, "a").exists());
    assert_eq!(listed_names(&app), ["a", "b", "c", "d", "e"]);
    assert!(tagged_names(&app).is_empty());
    app.finish_job(tree, &report, false);
    // Nothing is left: back to the Directory Window.
    assert_eq!(*app.window(), Window::Dir);
}

#[test]
fn highlight_returns_after_the_job() {
    let (t, mut app) = five();
    // At the top of the window: not where scrolling back to it would end.
    press(&mut app, "Down Down C-PgDn");
    assert_eq!((current(&app).as_str(), app.pane().scroll), ("d", 3));
    press(&mut app, "C-c");
    set_line(&mut app, &at(&t, "dst").display().to_string());
    let (req, mut tree) = start(&mut app, "Enter n");
    let (report, events) = run(&req, &mut tree);
    app.job_item(&events[0].path, events[0].phase);
    assert_eq!((current(&app).as_str(), app.pane().scroll), ("a", 0));
    app.finish_job(tree, &report, false);
    assert!(!app.job_shows_files());
    assert_eq!((current(&app).as_str(), app.pane().scroll), ("d", 3));
}

#[test]
fn highlight_stays_on_the_row_of_a_vanished_file() {
    let (_t, mut app) = five();
    let (req, mut tree) = start(&mut app, "d y");
    let (report, events) = run(&req, &mut tree);
    for p in &events {
        app.job_item(&p.path, p.phase);
    }
    app.finish_job(tree, &report, false);
    assert_eq!(listed_names(&app), ["a", "c", "d", "e"]);
    assert_eq!(current(&app), "c");
}

#[test]
fn directory_commands_still_show_the_busy_screen() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["sub/", "a"]);
    let mut app = app_on(t.path());
    go(&mut app, "sub");
    press(&mut app, "d");
    let (_req, tree) = start(&mut app, "y");
    assert!(app.is_busy() && !app.job_shows_files());
    assert_eq!(app.tree().dir_count(), 1);
    app.job_item(&t.path().join("a"), Phase::Start);
    app.finish_job(tree, &OpReport::default(), false);

    // Refresh in a file window too.
    press(&mut app, "Up Enter");
    let (_req, tree) = start(&mut app, "F3");
    assert!(app.is_busy() && !app.job_shows_files());
    app.finish_job(tree, &OpReport::default(), false);
    assert!(!app.is_busy());
}

#[test]
fn a_tags_only_list_keeps_done_files_until_the_end() {
    let (t, mut app) = five();
    press(&mut app, "Esc C-Enter");
    let (_req, _tree) = start(&mut app, "C-d F4 y");
    app.job_item(&at(&t, "a"), DONE);
    assert!(app.pane().tags_only);
    assert_eq!(listed_names(&app), ["a", "b", "c", "d", "e"]);
}

#[test]
fn a_split_side_keeps_its_own_tags() {
    let (t, mut app) = five();
    press(&mut app, "F8");
    let (_req, _tree) = start(&mut app, "C-d F4 y");
    let first = app.visible_files()[0];
    assert!(app.inactive_tagged(first));
    assert_eq!(app.inactive_listed_tagged(), 5);
    app.job_item(&at(&t, "a"), DONE);
    assert!(app.inactive_tagged(first));
    assert_eq!(app.stats().tagged, 4);
}

#[test]
fn a_reset_after_an_internal_error_leaves_the_copy() {
    let (t, mut app) = five();
    let (req, mut tree) = start(&mut app, "C-d F4 y");
    app.job_item(&at(&t, "c"), Phase::Start);
    app.reset_after_error();
    assert!(app.job_shows_files());
    assert_eq!(current(&app), "c");
    let (report, _) = run(&req, &mut tree);
    app.finish_job(tree, &report, false);
    assert_eq!(*app.window(), Window::Dir);
}

#[test]
fn refresh_does_not_close_a_window_emptied_by_the_filter() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter f");
    set_line(&mut app, "*.zzz");
    press(&mut app, "Enter");
    let window = *app.window();
    let (req, mut tree) = start(&mut app, "F3");
    let (report, _) = run(&req, &mut tree);
    app.finish_job(tree, &report, false);
    assert_eq!(*app.window(), window);
}

#[test]
fn only_a_side_that_had_files_is_closed() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt"]);
    let mut app = app_on(t.path());
    // The other side: a File Window the filter has emptied.
    press(&mut app, "Enter F8 Tab f");
    set_line(&mut app, "*.zzz");
    press(&mut app, "Enter Tab");
    let window = *app.window();
    let (req, mut tree) = start(&mut app, "d y");
    let (report, _) = run(&req, &mut tree);
    app.finish_job(tree, &report, false);
    assert_eq!(*app.window(), Window::Dir);
    assert_eq!(app.inactive_pane().unwrap().window, window);
}

// -- the events ---------------------------------------------------------------

#[test]
fn rename_sends_a_pair_per_file_and_keeps_tags() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a", "b", "c"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t C-r");
    set_line(&mut app, "*.x");
    let (req, mut tree) = start(&mut app, "Enter");
    fs::write(at(&t, "b.x"), "in the way").unwrap();
    let (report, events) = run(&req, &mut tree);
    assert_eq!((report.done, report.conflicts.len()), (2, 1));
    let each = [("a", Phase::Start), ("a", KEPT), ("b", Phase::Start)];
    let rest = [("b", KEPT), ("c", Phase::Start), ("c", KEPT)];
    assert_eq!(pairs(&events), expect(&[each, rest].concat()));
}

#[test]
fn pack_ends_the_files_once_the_archive_is_in_place() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a", "b"]);
    std::os::unix::fs::symlink("a", t.path().join("l")).unwrap();
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t C-F5");
    set_line(&mut app, "out.zip");
    let (req, mut tree) = start(&mut app, "Enter");
    let out = at(&t, "out.zip");
    let mut events = Vec::new();
    let report = run_request(&mut tree, &req, &CancelToken::default(), &mut |p| {
        if p.phase == DONE {
            assert!(out.exists());
        }
        events.push(p);
    });
    assert_eq!((report.done, report.skipped), (2, 1));
    let writing = [("a", Phase::Start), ("b", Phase::Start)];
    let after = [("a", DONE), ("b", DONE), ("l", Phase::Start), ("l", KEPT)];
    assert_eq!(pairs(&events), expect(&[&writing[..], &after[..]].concat()));
}

#[test]
fn extract_sends_a_pair_per_archive() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a", "dst/"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter F5");
    set_line(&mut app, "in.zip");
    let (req, mut tree) = start(&mut app, "Enter");
    let (report, _) = run(&req, &mut tree);
    app.finish_job(tree, &report, false);
    press(&mut app, "End");
    let req = OpRequest::Unpack {
        items: vec![app.cursor().file.unwrap()],
        archives: vec![at(&t, "in.zip")],
        dest: at(&t, "dst"),
        conflict: tzw_core::ops::Conflict::Skip,
    };
    let mut tree = app.take_tree_for_job(&req);
    let (report, events) = run(&req, &mut tree);
    assert_eq!(report.done, 1);
    let zip = at(&t, "in.zip");
    let of_archive: Vec<Phase> = events
        .iter()
        .filter(|p| p.path == zip)
        .map(|p| p.phase)
        .collect();
    assert_eq!(of_archive, [Phase::Start, DONE]);
    // The members are only named for the progress text.
    assert!(events
        .iter()
        .filter(|p| p.path != zip)
        .all(|p| p.phase == KEPT));
}

#[test]
fn attributes_send_a_pair_per_file() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a", "b"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t C-a");
    set_line(&mut app, "600");
    let (req, mut tree) = start(&mut app, "Enter");
    assert!(app.job_shows_files());
    fs::remove_file(at(&t, "b")).unwrap();
    let (report, events) = run(&req, &mut tree);
    assert_eq!((report.done, report.failed.len()), (1, 1));
    let both = [
        ("a", Phase::Start),
        ("a", DONE),
        ("b", Phase::Start),
        ("b", KEPT),
    ];
    assert_eq!(pairs(&events), expect(&both));
}
