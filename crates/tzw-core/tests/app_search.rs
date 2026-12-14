// SPDX-License-Identifier: GPL-3.0-or-later

//! Ctrl-S in a File Window: search in tagged files.

mod common;

use std::fs;
use std::sync::{Arc, Mutex};

use common::{app_on, press, set_line};
use tzw_core::app::{run_request, App, Effect, OpRequest};
use tzw_core::keys::{Key, KeyCode, Window};
use tzw_core::mounts::Mounts;
use tzw_core::ops::{OpProgress, OpReport, Phase};
use tzw_core::search_tagged::SearchScope;
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_core::view::FileRef;
use tzw_core::viewer::SearchKind;

/// Files `a.txt` to `d.txt`; a and c hold the word "Needle".
fn four() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    for (name, text) in [
        ("a.txt", "a Needle"),
        ("b.txt", "hay"),
        ("c.txt", "needle again"),
        ("d.txt", "more hay"),
    ] {
        fs::write(t.path().join(name), text).unwrap();
    }
    let mut app = app_on(t.path());
    press(&mut app, "Enter");
    (t, app)
}

fn name(app: &App, r: FileRef) -> String {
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
        .map(|&r| name(app, r))
        .collect()
}

/// Opens the prompt, types `text` and presses Enter.
fn enter(app: &mut App, text: &str) -> Vec<Effect> {
    press(app, "C-s");
    set_line(app, text);
    press(app, "Enter")
}

fn request(fx: Vec<Effect>) -> OpRequest {
    fx.into_iter()
        .find_map(|e| match e {
            Effect::StartOp(r) => Some(r),
            _ => None,
        })
        .expect("an operation")
}

fn run(req: &OpRequest, tree: &mut Tree, cancel: &CancelToken) -> (OpReport, Vec<OpProgress>) {
    let mut events = Vec::new();
    let report = run_request(tree, req, cancel, &mut |p| events.push(p));
    (report, events)
}

/// Searches for `text` as the session does.
fn search(app: &mut App, text: &str) {
    let req = request(enter(app, text));
    let mut tree = app.take_tree_for_job(&req);
    let (report, events) = run(&req, &mut tree, &CancelToken::default());
    for p in &events {
        app.job_item(&p.path, p.phase);
    }
    app.finish_job(tree, &report, false);
}

fn label(app: &App) -> String {
    app.prompt().expect("a prompt").label()
}

#[test]
fn non_matching_files_are_untagged() {
    let (_t, mut app) = four();
    press(&mut app, "C-t Down");
    search(&mut app, "needle");
    assert_eq!(tagged(&app), ["a.txt", "c.txt"]);
    assert_eq!(app.message(), Some("2 of 4 contain \"needle\""));
    assert_eq!(app.visible_files().len(), 4);
    assert_eq!(name(&app, app.cursor().file.unwrap()), "b.txt");
}

#[test]
fn the_list_follows_the_search() {
    let (t, mut app) = four();
    press(&mut app, "C-t");
    let req = request(enter(&mut app, "needle"));
    let mut tree = app.take_tree_for_job(&req);
    assert!(app.job_shows_files());
    let (report, events) = run(&req, &mut tree, &CancelToken::default());
    let seen: Vec<(String, Phase)> = events
        .iter()
        .map(|p| {
            let n = p.path.strip_prefix(t.path()).unwrap();
            (n.display().to_string(), p.phase)
        })
        .collect();
    let keep = Phase::End { untag: false };
    let drop = Phase::End { untag: true };
    let want: Vec<(String, Phase)> = [
        ("a.txt", keep),
        ("b.txt", drop),
        ("c.txt", keep),
        ("d.txt", drop),
    ]
    .iter()
    .flat_map(|&(n, end)| [(n.to_string(), Phase::Start), (n.to_string(), end)])
    .collect();
    assert_eq!(seen, want);
    for p in &events[..4] {
        app.job_item(&p.path, p.phase);
    }
    assert_eq!(tagged(&app), ["a.txt", "c.txt", "d.txt"]);
    assert_eq!(name(&app, app.cursor().file.unwrap()), "b.txt");
    app.finish_job(tree, &report, false);
}

#[test]
fn only_tagged_listed_files_are_searched() {
    let (_t, mut app) = four();
    press(&mut app, "Down t t t f");
    set_line(&mut app, "a.*,b.*,c.*");
    press(&mut app, "Enter");
    search(&mut app, "needle");
    assert_eq!(app.message(), Some("1 of 2 contain \"needle\""));
    press(&mut app, "f Enter");
    // d.txt was not listed and keeps its tag; a.txt was not tagged.
    assert_eq!(tagged(&app), ["c.txt", "d.txt"]);
}

#[test]
fn without_a_tagged_file_it_beeps() {
    let (_t, mut app) = four();
    assert_eq!(press(&mut app, "C-s"), [Effect::Beep]);
    assert!(app.prompt().is_none());
    assert_eq!(app.message(), Some("No tagged files"));
}

#[test]
fn unreadable_stays_tagged_and_is_counted() {
    let (t, mut app) = four();
    press(&mut app, "C-t");
    fs::remove_file(t.path().join("b.txt")).unwrap();
    let req = request(enter(&mut app, "needle"));
    let mut tree = app.take_tree_for_job(&req);
    let (report, _) = run(&req, &mut tree, &CancelToken::default());
    app.finish_job(tree, &report, false);
    assert_eq!(tagged(&app), ["a.txt", "b.txt", "c.txt"]);
    assert_eq!(
        app.message(),
        Some("2 of 4 contain \"needle\", 1 unreadable")
    );
}

/// The whole job refused (a mount changed) says why, also for one file.
#[test]
fn a_refused_search_says_why() {
    for keys in ["t", "C-t"] {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("a.txt"), "a Needle").unwrap();
        fs::write(t.path().join("b.txt"), "hay").unwrap();
        let points = Arc::new(Mutex::new(Vec::new()));
        let source = points.clone();
        let mounts = Mounts::from_source(Arc::new(move || source.lock().unwrap().clone()));
        let mut tree = Tree::with_mounts(t.path().to_path_buf(), mounts);
        let root = tree.root();
        log_dir(
            &mut tree,
            root,
            true,
            &LogOptions::default(),
            &CancelToken::default(),
            &mut |_| {},
        )
        .unwrap();
        let mut app = App::new(tree);
        press(&mut app, "Enter");
        press(&mut app, keys);
        let before = tagged(&app);
        let req = request(enter(&mut app, "needle"));
        let mut tree = app.take_tree_for_job(&req);
        // A mount on a file drops nothing from the tree.
        points.lock().unwrap().push(t.path().join("a.txt"));
        let (report, events) = run(&req, &mut tree, &CancelToken::default());
        assert!(events.is_empty());
        app.finish_job(tree, &report, false);
        let message = app.message().unwrap();
        let want = format!(
            "Not searched: Not done: the mount at {} changed",
            t.path().join("a.txt").display()
        );
        assert!(message.starts_with(&want), "{message}");
        assert_eq!(tagged(&app), before);
    }
}

#[test]
fn abort_leaves_the_rest_tagged() {
    let (_t, mut app) = four();
    press(&mut app, "C-t");
    let req = request(enter(&mut app, "needle"));
    let mut tree = app.take_tree_for_job(&req);
    let cancel = CancelToken::default();
    let report = run_request(&mut tree, &req, &cancel, &mut |p| {
        // Esc while the second file is handled.
        if p.done == 1 && p.phase == Phase::Start {
            cancel.cancel();
        }
    });
    app.finish_job(tree, &report, true);
    assert_eq!(tagged(&app), ["a.txt", "b.txt", "c.txt", "d.txt"]);
    assert_eq!(
        app.message(),
        Some("Aborted: 1 of 4 contain \"needle\", 3 not searched")
    );
}

#[test]
fn a_window_left_without_tags_in_tags_only_mode_closes() {
    let (_t, mut app) = four();
    press(&mut app, "C-t u C-Enter");
    assert!(app.pane().tags_only);
    search(&mut app, "nothing");
    assert_eq!(*app.window(), Window::Dir);
    assert_eq!(app.message(), Some("0 of 3 contain \"nothing\""));
}

#[test]
fn the_prompt_shows_and_cycles_its_settings() {
    let (_t, mut app) = four();
    press(&mut app, "C-t C-s");
    assert_eq!(
        label(&app),
        "Search tagged (text, any case, whole file, UTF-8):"
    );
    // F2 is the case option here, not the Browse Window.
    press(&mut app, "F2 F4");
    assert!(app.browse().is_none());
    assert_eq!(
        label(&app),
        "Search tagged (hex, case sensitive, whole file):"
    );
    // No piece, no size.
    assert_eq!(press(&mut app, "F6"), [Effect::Beep]);
    press(&mut app, "F4 F4 F2 F5");
    assert_eq!(
        label(&app),
        "Search tagged (text, any case, first 4 KB, UTF-8):"
    );
    for kb in [8, 16, 32, 64, 4, 8] {
        press(&mut app, "F6");
        assert_eq!(
            label(&app),
            format!("Search tagged (text, any case, first {kb} KB, UTF-8):")
        );
    }
    press(&mut app, "F5");
    assert_eq!(
        label(&app),
        "Search tagged (text, any case, last 8 KB, UTF-8):"
    );
    set_line(&mut app, "x");
    match request(press(&mut app, "Enter")) {
        OpRequest::Search { scope, spec, items } => {
            assert_eq!(scope, SearchScope::Last(8));
            assert_eq!(spec.kind, SearchKind::Text);
            assert_eq!(items.len(), 4);
        }
        other => panic!("{other:?}"),
    }
    press(&mut app, "C-s F5 F5 F5");
    assert_eq!(
        label(&app),
        "Search tagged (text, any case, whole file, UTF-8):"
    );
    press(&mut app, "Esc");
    assert!(app.prompt().is_none());
    assert_eq!(tagged(&app).len(), 4);
}

#[test]
fn an_invalid_string_beeps_with_the_error() {
    let (_t, mut app) = four();
    press(&mut app, "C-t C-s F4");
    set_line(&mut app, "zz");
    assert_eq!(press(&mut app, "Enter"), [Effect::Beep]);
    assert_eq!(
        label(&app),
        "Hex string: pairs of hex digits separated by spaces:"
    );
    press(&mut app, "Backspace");
    assert_eq!(label(&app), "Search tagged (hex, any case, whole file):");
    set_line(&mut app, "");
    assert_eq!(press(&mut app, "Enter"), [Effect::Beep]);
    assert_eq!(label(&app), "Empty search string:");
}

#[test]
fn the_history_is_that_of_the_viewer() {
    let (_t, mut app) = four();
    press(&mut app, "C-t");
    search(&mut app, "needle");
    assert_eq!(app.histories().view_search.recent(), Some("needle"));
    press(&mut app, "C-s Up");
    let (rows, _) = app.history_window().expect("the history window");
    assert_eq!(rows[0].text, "needle");
    press(&mut app, "Enter");
    assert_eq!(app.input().unwrap().1.text, "needle");
}

#[test]
fn viewer_gets_the_search_string() {
    let (t, mut app) = four();
    press(&mut app, "C-t");
    search(&mut app, "needle");
    app.open_viewer(&t.path().join("a.txt"));
    app.handle_key(Key::char('+'));
    let v = app.viewer().unwrap();
    assert_eq!(v.hit(), Some((2, 8)));
    let st = v.search_state();
    assert_eq!(st.kind, SearchKind::Text);
    assert!(st.case_insensitive);
    // Its settings are what the next prompt starts with.
    app.handle_key(Key::char('f'));
    app.handle_key(Key::plain(KeyCode::F(2)));
    app.handle_key(Key::char('x'));
    app.handle_key(Key::plain(KeyCode::Enter));
    app.handle_key(Key::plain(KeyCode::Esc));
    press(&mut app, "C-t C-s");
    assert_eq!(
        label(&app),
        "Search tagged (text, case sensitive, whole file, UTF-8):"
    );
}
