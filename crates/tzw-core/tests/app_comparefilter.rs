// SPDX-License-Identifier: GPL-3.0-or-later

//! The Compare filter (Alt-D) of the file windows: the list of a Branch,
//! Showall or Global window is reduced to duplicate names, sizes or
//! contents and similar sets; in a Normal File Window Alt-D compares the
//! directory with a second one. Everything happens in temporary
//! directories; no file is changed.

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use common::*;
use tzw_core::app::{
    content_opens, run_content, run_request, App, ContentPlan, Effect, FilterChoice, FilterOption,
    OpRequest, PromptKind,
};
use tzw_core::keys::Window;
use tzw_core::ops::Phase;
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};
use tzw_core::view::{FileRef, Sort, SortKey, WindowKind};

fn at(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
}

/// Creates the files with the given contents.
fn files(root: &Path, list: &[(&str, &str)]) {
    for (name, content) in list {
        let p = root.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, content).unwrap();
    }
}

fn set_mtime(p: &Path, secs: u64) {
    let f = fs::OpenOptions::new().write(true).open(p).unwrap();
    f.set_modified(at(secs)).unwrap();
}

/// The listed files as paths below `base`, in list order.
fn shown_below(app: &App, base: &Path) -> Vec<String> {
    let t = app.tree();
    app.visible_files()
        .iter()
        .map(|r| {
            let p = t.path(r.dir).join(&t.files(r.dir)[r.idx].name);
            p.strip_prefix(base).unwrap().display().to_string()
        })
        .collect()
}

fn shown(app: &App) -> Vec<String> {
    shown_below(app, &root_of(app))
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// The highlighted file below the root.
fn current(app: &App) -> Option<String> {
    let r = app.cursor().file?;
    let t = app.tree();
    let p = t.path(r.dir).join(&t.files(r.dir)[r.idx].name);
    Some(p.strip_prefix(root_of(app)).unwrap().display().to_string())
}

fn kind(app: &App) -> Option<PromptKind> {
    app.prompt().map(|p| p.kind)
}

/// An App on `root` with the Branch window of the root open.
fn branch(root: &Path) -> App {
    let mut app = app_on(root);
    go(&mut app, "");
    press(&mut app, "b");
    assert_eq!(app.window(), &Window::File(WindowKind::Branch));
    app
}

/// Alt-D and the menu key.
fn choose(app: &mut App, key: &str) -> Vec<Effect> {
    press(app, "A-d");
    assert_eq!(kind(app), Some(PromptKind::CompareFilterMenu));
    press(app, key)
}

/// siZe with the 0-byte answer (`y` / `n`) and the tolerance line.
fn size_filter(app: &mut App, zero: &str, tol: &str) -> Vec<Effect> {
    choose(app, "z");
    assert_eq!(
        kind(app),
        Some(PromptKind::CompareFilterOptions {
            option: FilterOption::ZeroBytes(FilterChoice::Size)
        })
    );
    press(app, zero);
    assert!(app.input().is_some(), "the tolerance line");
    set_line(app, tol);
    press(app, "Enter")
}

/// Runs the job among `fx` as the session does, cancelled after the
/// first file if `cancel`; false if there was no job.
fn run_job(app: &mut App, fx: Vec<Effect>, cancel: bool) -> bool {
    let Some(req) = fx.into_iter().find_map(|e| match e {
        Effect::StartOp(r) => Some(r),
        _ => None,
    }) else {
        return false;
    };
    assert!(matches!(req, OpRequest::CompareFilter(_)), "{req:?}");
    let token = CancelToken::default();
    let mut tree = app.take_tree_for_job(&req);
    assert!(app.is_busy());
    let report = run_request(&mut tree, &req, &token, &mut |p| {
        if cancel && matches!(p.phase, Phase::End { .. }) {
            token.cancel();
        }
    });
    app.finish_job(tree, &report, cancel);
    true
}

fn filtering(app: &App) -> bool {
    app.pane().compare_filter.is_some()
}

#[test]
fn duplicate_names_keeps_only_repeated_names() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/x", "b/x", "a/y", "b/z", "c/x", "c/w"]);
    let mut app = branch(t.path());
    // The highlight on b/x stays there.
    while current(&app).as_deref() != Some("b/x") {
        press(&mut app, "Down");
    }
    choose(&mut app, "d");
    assert!(app.prompt().is_none());
    assert_eq!(shown(&app), strs(&["a/x", "b/x", "c/x"]));
    assert_eq!(current(&app).as_deref(), Some("b/x"));
    assert!(filtering(&app));
    assert_eq!(
        app.pane().sort,
        Sort {
            key: SortKey::Name,
            ascending: true
        }
    );
    // Nothing repeats now in a list of unique names: empty, the window
    // stays.
    press(&mut app, "A-d a");
    choose(&mut app, "u");
    assert_eq!(shown(&app), strs(&["c/w", "a/y", "b/z"]));
    choose(&mut app, "d");
    assert!(shown(&app).is_empty());
    assert_eq!(app.message(), Some("No files match"));
    assert_eq!(app.window(), &Window::File(WindowKind::Branch));
    assert_eq!(app.cursor().file, None);
    // Esc in the menu changes nothing.
    press(&mut app, "A-d a");
    let before = shown(&app);
    press(&mut app, "A-d Esc");
    assert!(app.prompt().is_none());
    assert_eq!(shown(&app), before);
}

#[test]
fn size_with_tolerance_and_zero_byte_option() {
    let t = tempfile::tempdir().unwrap();
    let k = |n: usize| "k".repeat(n);
    files(
        t.path(),
        &[
            ("a", &k(100)),
            ("b", &k(100)),
            ("c", &k(150)),
            ("d", ""),
            ("e", ""),
            ("f", &k(1000)),
        ],
    );
    let mut app = branch(t.path());
    size_filter(&mut app, "n", "0");
    assert_eq!(shown(&app), strs(&["a", "b"]));
    assert_eq!(app.pane().sort.key, SortKey::Size);
    press(&mut app, "A-d a");
    size_filter(&mut app, "y", "0");
    assert_eq!(shown(&app), strs(&["d", "e", "a", "b"]));
    press(&mut app, "A-d a");
    size_filter(&mut app, "y", "50");
    assert_eq!(shown(&app), strs(&["d", "e", "a", "b", "c"]));
    press(&mut app, "A-d a");
    size_filter(&mut app, "n", "1K");
    assert_eq!(shown(&app), strs(&["a", "b", "c", "f"]));
    // A line that is no size: beep, the line stays open.
    press(&mut app, "A-d a");
    choose(&mut app, "z");
    press(&mut app, "n");
    set_line(&mut app, "x1");
    assert_eq!(press(&mut app, "Enter"), [Effect::Beep]);
    assert!(app.input().is_some());
    press(&mut app, "Esc");
    assert!(app.prompt().is_none());
    assert_eq!(shown(&app).len(), 6);
    assert!(!filtering(&app));
}

#[test]
fn content_runs_as_a_job_and_keeps_equal_files() {
    let t = tempfile::tempdir().unwrap();
    files(
        t.path(),
        &[
            ("a/p", "hello"),
            ("b/q", "hello"),
            ("c/r", "world"),
            ("d/s", "hello!"),
            ("e/n", ""),
            ("f/m", ""),
        ],
    );
    let mut app = branch(t.path());
    let fx = choose(&mut app, "c");
    assert!(fx.iter().all(|e| !matches!(e, Effect::StartOp(_))));
    assert_eq!(
        kind(&app),
        Some(PromptKind::CompareFilterOptions {
            option: FilterOption::ZeroBytes(FilterChoice::Content)
        })
    );
    let fx = press(&mut app, "n");
    assert!(run_job(&mut app, fx, false));
    assert!(!app.is_busy());
    assert_eq!(shown(&app), strs(&["a/p", "b/q"]));
    assert!(filtering(&app));
    assert_eq!(app.pane().sort.key, SortKey::Size);
    assert!(
        app.message().unwrap_or_default().contains('2'),
        "{:?}",
        app.message()
    );
    // With the 0-byte files.
    press(&mut app, "A-d a");
    let fx = choose(&mut app, "c");
    assert!(fx.iter().all(|e| !matches!(e, Effect::StartOp(_))));
    let fx = press(&mut app, "y");
    assert!(run_job(&mut app, fx, false));
    assert_eq!(shown(&app), strs(&["f/m", "e/n", "a/p", "b/q"]));
    // Nothing of equal size left to read: no job, at once.
    press(&mut app, "A-d a");
    choose(&mut app, "d");
    assert!(shown(&app).is_empty());
    let fx = choose(&mut app, "c");
    assert!(fx.iter().all(|e| !matches!(e, Effect::StartOp(_))));
    let fx = press(&mut app, "n");
    assert!(!run_job(&mut app, fx, false));
    assert!(shown(&app).is_empty());
    assert_eq!(app.message(), Some("No files match"));
}

#[test]
fn unique_names() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/x", "b/x", "a/y", "c/z"]);
    let mut app = branch(t.path());
    choose(&mut app, "u");
    assert_eq!(shown(&app), strs(&["a/y", "c/z"]));
    assert_eq!(app.pane().sort.key, SortKey::Name);
}

#[test]
fn identical_dates() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/x", "b/x", "c/x", "a/y", "b/y"]);
    for (f, s) in [
        ("a/x", 1000),
        ("b/x", 1000),
        ("c/x", 2000),
        ("a/y", 1000),
        ("b/y", 3000),
    ] {
        set_mtime(&t.path().join(f), s);
    }
    let mut app = branch(t.path());
    choose(&mut app, "i");
    assert_eq!(sorted(shown(&app)), strs(&["a/x", "b/x"]));
}

#[test]
fn newest_and_oldest_keep_all_copies_with_the_same_date() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/x", "b/x", "c/x", "a/y"]);
    for (f, s) in [("a/x", 1000), ("b/x", 2000), ("c/x", 2000), ("a/y", 5)] {
        set_mtime(&t.path().join(f), s);
    }
    let mut app = branch(t.path());
    choose(&mut app, "n");
    assert_eq!(sorted(shown(&app)), strs(&["b/x", "c/x"]));
    press(&mut app, "A-d a");
    choose(&mut app, "o");
    assert_eq!(shown(&app), strs(&["a/x"]));
}

#[test]
fn a_second_filter_only_narrows() {
    let t = tempfile::tempdir().unwrap();
    files(
        t.path(),
        &[
            ("a/x", "1"),
            ("b/x", "22"),
            ("a/y", "333"),
            ("b/y", "444"),
            ("c/w", "5"),
        ],
    );
    let mut app = branch(t.path());
    choose(&mut app, "d");
    assert_eq!(shown(&app), strs(&["a/x", "b/x", "a/y", "b/y"]));
    // c/w has the size of a/x but is no longer listed.
    size_filter(&mut app, "n", "0");
    assert_eq!(shown(&app), strs(&["a/y", "b/y"]));
    assert!(filtering(&app));
}

#[test]
fn all_files_restores_the_list_and_the_sort() {
    let t = tempfile::tempdir().unwrap();
    files(
        t.path(),
        &[("a/x", "1"), ("b/x", "22"), ("a/y", "333"), ("c/w", "4444")],
    );
    let mut app = branch(t.path());
    press(&mut app, "A-s s");
    let by_size = Sort {
        key: SortKey::Size,
        ascending: true,
    };
    assert_eq!(app.pane().sort, by_size);
    let full = shown(&app);
    assert_eq!(full, strs(&["a/x", "b/x", "a/y", "c/w"]));
    press(&mut app, "Home Down");
    assert_eq!(current(&app).as_deref(), Some("b/x"));
    choose(&mut app, "u");
    assert_eq!(app.pane().sort.key, SortKey::Name);
    assert_eq!(shown(&app), strs(&["c/w", "a/y"]));
    // The highlight was on a file no longer listed: the first row.
    assert_eq!(current(&app).as_deref(), Some("c/w"));
    choose(&mut app, "a");
    assert!(!filtering(&app));
    assert_eq!(app.pane().sort, by_size);
    assert_eq!(shown(&app), full);
    assert_eq!(current(&app).as_deref(), Some("c/w"));
    // A sort chosen while the filter is on stays.
    choose(&mut app, "d");
    press(&mut app, "A-s d");
    assert!(!filtering(&app));
    assert_eq!(app.pane().sort.key, SortKey::Date);
    assert_eq!(shown(&app).len(), 4);
}

#[test]
fn the_indicator_shows_while_active() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/x", "b/x", "a/y"]);
    let mut app = branch(t.path());
    assert!(!filtering(&app));
    choose(&mut app, "d");
    assert!(filtering(&app));
    // An empty result is still the filter.
    choose(&mut app, "u");
    assert!(filtering(&app));
    choose(&mut app, "a");
    assert!(!filtering(&app));
}

#[test]
fn a_refresh_ends_the_filter() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/x", "b/x", "a/y"]);
    let mut app = branch(t.path());
    press(&mut app, "A-s e");
    let by_ext = app.pane().sort;
    choose(&mut app, "d");
    assert_eq!(shown(&app).len(), 2);
    // F3 reads the directories again.
    act(&mut app, "F3");
    assert!(!filtering(&app));
    assert_eq!(app.pane().sort, by_ext);
    assert_eq!(shown(&app).len(), 3);
    // Tags-Only.
    choose(&mut app, "d");
    press(&mut app, "t C-Enter");
    assert!(!filtering(&app));
    press(&mut app, "C-Enter");
    assert_eq!(shown(&app).len(), 3);
    // Leaving the window.
    choose(&mut app, "d");
    press(&mut app, "Esc");
    assert!(!filtering(&app));
    assert_eq!(app.pane().sort, by_ext);
    press(&mut app, "b");
    assert_eq!(shown(&app).len(), 3);
    // A tree change (a relog of a directory).
    choose(&mut app, "d");
    let root = app.tree().root();
    let sub = {
        let mut tree = Tree::new(t.path().to_path_buf());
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
    };
    assert!(app.install_log(root, sub));
    assert!(!filtering(&app));
    assert_eq!(shown(&app).len(), 3);
}

#[test]
fn tags_stay_through_the_filter() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/x", "b/x", "a/y"]);
    let mut app = branch(t.path());
    // Tag a/y (the last row by name).
    press(&mut app, "End t");
    let tagged = |app: &App| {
        let t = app.tree();
        let mut out = Vec::new();
        for d in t.attached_dirs() {
            for f in t.files(d) {
                if t.is_tagged(f) {
                    let p = t.path(d).join(&f.name);
                    out.push(p.strip_prefix(root_of(app)).unwrap().display().to_string());
                }
            }
        }
        out.sort();
        out
    };
    assert_eq!(tagged(&app), strs(&["a/y"]));
    choose(&mut app, "d");
    assert_eq!(tagged(&app), strs(&["a/y"]));
    // Ctrl-T on the result tags the listed files only.
    press(&mut app, "C-t");
    assert!(filtering(&app));
    assert_eq!(tagged(&app), strs(&["a/x", "a/y", "b/x"]));
    choose(&mut app, "a");
    assert_eq!(tagged(&app), strs(&["a/x", "a/y", "b/x"]));
}

#[test]
fn esc_in_the_content_job_leaves_the_list() {
    let t = tempfile::tempdir().unwrap();
    files(
        t.path(),
        &[
            ("a/p", "hello"),
            ("b/p", "hello"),
            ("c/p", "world"),
            ("a/q", "other"),
        ],
    );
    let mut app = branch(t.path());
    choose(&mut app, "d");
    let before = shown(&app);
    assert_eq!(before, strs(&["a/p", "b/p", "c/p"]));
    let sort = app.pane().sort;
    choose(&mut app, "c");
    let fx = press(&mut app, "n");
    assert!(run_job(&mut app, fx, true));
    assert_eq!(shown(&app), before);
    assert!(filtering(&app));
    assert_eq!(app.pane().sort, sort);
    let msg = app.message().unwrap_or_default();
    assert!(msg.contains("aborted"), "{msg}");
}

#[test]
fn global_scope_options() {
    let base = tempfile::tempdir().unwrap();
    files(
        base.path(),
        &[
            ("one/p/x", "1"),
            ("one/q/x", "1"),
            ("one/y", "1"),
            ("one/r/w", "1"),
            ("one/s/w", "1"),
            ("two/p/x", "1"),
            ("two/z/y", "1"),
            ("two/v", "1"),
        ],
    );
    let log = |tree: &mut Tree, d| {
        log_dir(
            tree,
            d,
            true,
            &LogOptions::default(),
            &CancelToken::default(),
            &mut |_| {},
        )
        .unwrap();
    };
    let mut tree = Tree::new(base.path().join("one"));
    let r = tree.root();
    log(&mut tree, r);
    let two = tree.add_drive(base.path().join("two"));
    log(&mut tree, two);
    let mut app = App::new(tree);
    press(&mut app, "g");
    assert_eq!(app.window(), &Window::File(WindowKind::Global));
    let list = |app: &App| sorted(shown_below(app, base.path()));
    assert_eq!(list(&app).len(), 8);
    let scope = |app: &mut App, choice: &str, which: &str| {
        choose(app, choice);
        let c = if choice == "d" {
            FilterChoice::Duplicate
        } else {
            FilterChoice::Unique
        };
        assert_eq!(
            kind(app),
            Some(PromptKind::CompareFilterOptions {
                option: FilterOption::Scope(c)
            })
        );
        press(app, which);
        assert!(app.prompt().is_none());
    };
    // All: drive and path do not count.
    scope(&mut app, "d", "a");
    assert_eq!(
        list(&app),
        strs(&["one/p/x", "one/q/x", "one/r/w", "one/s/w", "one/y", "two/p/x", "two/z/y"])
    );
    press(&mut app, "A-d a");
    // Across drives: a partner on another drive.
    scope(&mut app, "d", "d");
    assert_eq!(
        list(&app),
        strs(&["one/p/x", "one/q/x", "one/y", "two/p/x", "two/z/y"])
    );
    press(&mut app, "A-d a");
    // Matching paths: on another drive at the same path.
    scope(&mut app, "d", "p");
    assert_eq!(list(&app), strs(&["one/p/x", "two/p/x"]));
    press(&mut app, "A-d a");
    // Unique across drives: no partner on another drive.
    scope(&mut app, "u", "d");
    assert_eq!(list(&app), strs(&["one/r/w", "one/s/w", "two/v"]));
    press(&mut app, "A-d a");
    scope(&mut app, "u", "a");
    assert_eq!(list(&app), strs(&["two/v"]));
    press(&mut app, "A-d a");
    // Esc in the scope menu changes nothing.
    choose(&mut app, "d");
    press(&mut app, "Esc");
    assert!(app.prompt().is_none());
    assert!(!filtering(&app));
    // Showall and Branch windows ask no scope.
    press(&mut app, "Esc s");
    choose(&mut app, "d");
    assert!(app.prompt().is_none());
    assert_eq!(
        list(&app),
        strs(&["one/p/x", "one/q/x", "one/r/w", "one/s/w"])
    );
}

#[test]
fn normal_window_alt_d_asks_for_a_second_directory() {
    let t = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    make(t.path(), &["a/x", "a/y"]);
    make(other.path(), &["x"]);
    let mut app = app_on(t.path());
    go(&mut app, "a");
    press(&mut app, "Enter");
    assert_eq!(app.window(), &Window::File(WindowKind::Normal));
    press(&mut app, "A-d");
    assert_eq!(kind(&app), Some(PromptKind::CompareDest));
    assert_eq!(app.prompt().unwrap().label(), "Compare a with:");
    press(&mut app, "Esc");
    assert!(app.prompt().is_none());
    assert_eq!(app.window(), &Window::File(WindowKind::Normal));
    // The whole way: the names of the second directory are tagged.
    press(&mut app, "A-d");
    set_line(&mut app, &other.path().display().to_string());
    press(&mut app, "Enter");
    assert!(matches!(
        kind(&app),
        Some(PromptKind::CompareOptions { .. })
    ));
    press(&mut app, "i");
    let fx = press(&mut app, "Enter");
    let req = fx
        .into_iter()
        .find_map(|e| match e {
            Effect::StartOp(r) => Some(r),
            _ => None,
        })
        .expect("a job");
    assert!(matches!(req, OpRequest::Compare(_)), "{req:?}");
    run_effects(&mut app, vec![Effect::StartOp(req)]);
    let t2 = app.tree();
    let a = find(&app, "a").unwrap();
    let tagged: Vec<_> = (t2.files(a).iter())
        .filter(|f| t2.is_tagged(f))
        .map(|f| f.name.to_string_lossy().into_owned())
        .collect();
    assert_eq!(tagged, ["x"]);
    assert!(!filtering(&app));
    assert_eq!(app.window(), &Window::File(WindowKind::Normal));
}

/// 400 files of one size that differ in their first bytes, three equal
/// copies among them, and three larger files with the same head of which
/// two are equal: each file is opened only a few times.
#[test]
fn many_files_of_one_size_are_read_a_few_times_each() {
    let t = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    let mut add = |name: String, content: Vec<u8>| {
        let p = t.path().join(&name);
        fs::write(&p, content).unwrap();
        files.push(p);
    };
    for i in 0..400 {
        let mut c = format!("{i:06}").into_bytes();
        c.resize(100, b'.');
        add(format!("f{i}"), c);
    }
    for i in 0..3 {
        let mut c = b"same".to_vec();
        c.resize(100, b'.');
        add(format!("dup{i}"), c);
    }
    for (i, last) in b"aab".iter().copied().enumerate() {
        let mut c = vec![b'h'; 8000];
        c[7999] = last;
        add(format!("long{i}"), c);
    }
    let plan = ContentPlan {
        files: (files.iter().enumerate())
            .map(|(i, p)| {
                let size = fs::metadata(p).unwrap().len();
                (
                    FileRef {
                        dir: DirId(0),
                        idx: i,
                    },
                    p.clone(),
                    size,
                )
            })
            .collect(),
    };
    let n = plan.files.len();
    let before = content_opens();
    let started = std::time::Instant::now();
    let mut events = 0;
    let report = run_content(&plan, &CancelToken::default(), &mut |_| events += 1);
    let opens = content_opens() - before;
    assert!(opens <= 3 * n, "{opens} opens for {n} files");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(events, n);
    let mut kept: Vec<usize> = report.kept.unwrap().iter().map(|r| r.idx).collect();
    kept.sort();
    assert_eq!(kept, [400, 401, 402, 403, 404]);
    // Esc while it runs: no result.
    let token = CancelToken::default();
    let report = run_content(&plan, &token, &mut |p| {
        if p.done == 10 {
            token.cancel();
        }
    });
    assert!(report.kept.is_none());
}

#[test]
fn a_delete_keeps_the_filter() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/x", "b/x", "c/x", "a/y"]);
    let mut app = branch(t.path());
    press(&mut app, "A-s e");
    let by_ext = app.pane().sort;
    choose(&mut app, "d");
    assert_eq!(shown(&app), strs(&["a/x", "b/x", "c/x"]));
    press(&mut app, "Home Down");
    assert_eq!(current(&app).as_deref(), Some("b/x"));
    act(&mut app, "d y");
    assert!(!t.path().join("b/x").exists());
    assert!(filtering(&app));
    assert_eq!(shown(&app), strs(&["a/x", "c/x"]));
    assert_eq!(current(&app).as_deref(), Some("c/x"));
    assert_eq!(app.pane().sort.key, SortKey::Name);
    // The sort from before comes back with All files.
    choose(&mut app, "a");
    assert!(!filtering(&app));
    assert_eq!(app.pane().sort, by_ext);
    assert_eq!(shown(&app).len(), 3);
}

#[test]
fn deleting_the_last_listed_file_closes_the_window() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/x", "b/x", "a/y"]);
    let mut app = branch(t.path());
    choose(&mut app, "d");
    act(&mut app, "d y");
    assert!(filtering(&app));
    assert_eq!(shown(&app), strs(&["b/x"]));
    act(&mut app, "d y");
    assert_eq!(app.window(), &Window::Dir);
    assert!(!filtering(&app));
    assert_eq!(app.pane().sort.key, SortKey::Name);
}

#[test]
fn a_rename_ends_the_filter() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/x", "b/x", "a/y"]);
    let mut app = branch(t.path());
    press(&mut app, "A-s e");
    let by_ext = app.pane().sort;
    choose(&mut app, "d");
    press(&mut app, "r");
    set_line(&mut app, "q");
    let fx = press(&mut app, "Enter");
    run_effects(&mut app, fx);
    assert!(t.path().join("a/q").exists() || t.path().join("b/q").exists());
    assert!(!filtering(&app));
    assert_eq!(app.pane().sort, by_ext);
    assert_eq!(shown(&app).len(), 3);
}

#[cfg(unix)]
#[test]
fn content_with_zero_byte_files_leaves_out_fifos() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let t = tempfile::tempdir().unwrap();
    files(t.path(), &[("a/e", ""), ("b/f", "")]);
    let fifo = t.path().join("c/pipe");
    fs::create_dir_all(fifo.parent().unwrap()).unwrap();
    let c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let mut app = branch(t.path());
    assert!(
        shown(&app).contains(&"c/pipe".to_string()),
        "{:?}",
        shown(&app)
    );
    choose(&mut app, "c");
    let fx = press(&mut app, "y");
    let plan = fx
        .iter()
        .find_map(|e| match e {
            Effect::StartOp(OpRequest::CompareFilter(p)) => Some(p.clone()),
            _ => None,
        })
        .expect("a Content job");
    let paths: Vec<_> = plan.files.iter().map(|f| f.1.clone()).collect();
    assert!(!paths.contains(&fifo), "{paths:?}");
    assert_eq!(paths.len(), 2, "{paths:?}");
    let before = content_opens();
    assert!(run_job(&mut app, fx, false));
    assert_eq!(content_opens() - before, 2, "only the two files are opened");
    assert_eq!(shown(&app), strs(&["a/e", "b/f"]));
}
