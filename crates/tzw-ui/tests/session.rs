// SPDX-License-Identifier: GPL-3.0-or-later

//! `Session`: the App plus background log jobs (no display needed).

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tzw_core::app::{App, Effect};
use tzw_core::keys::{Key, KeyCode, Mods, Window};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_ui::session::{Logger, Session};

fn logged(path: &Path) -> Tree {
    let mut t = Tree::new(path.to_path_buf());
    let root = t.root();
    log_dir(
        &mut t,
        root,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    t
}

/// Polls until no job runs (fails after 10 s).
fn wait_idle(s: &mut Session) {
    let start = Instant::now();
    while s.busy() {
        s.poll();
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "job did not finish"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Polls until `pred` holds (fails after 10 s).
fn wait_for(s: &mut Session, pred: impl Fn(&Session) -> bool) {
    let start = Instant::now();
    while !pred(s) {
        s.poll();
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "condition not reached"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A logger that reports `progress` files, then blocks until cancelled and
/// returns a tree with one file `partial.txt` in the root. `started` is set
/// once it runs.
fn blocking_logger(progress: u64, started: Arc<AtomicBool>) -> Logger {
    Box::new(move |path, cancel, report| {
        report(progress);
        started.store(true, Ordering::SeqCst);
        while !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut t = Tree::new(path.to_path_buf());
        let root = t.root();
        t.files_mut(root).push(tzw_core::tree::FileEntry {
            name: "partial.txt".into(),
            size: 0,
            mtime: std::time::SystemTime::UNIX_EPOCH,
            mode: 0o100644,
            id: (0, 0),
            tags: 0,
        });
        t
    })
}

fn message(s: &Session) -> String {
    s.app().message().unwrap_or("").to_string()
}

#[test]
fn initial_log_runs_in_the_background_and_installs_the_tree() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("sub")).unwrap();
    fs::write(tmp.path().join("a.txt"), "x").unwrap();
    fs::write(tmp.path().join("sub/b.txt"), "x").unwrap();
    let mut s = Session::new(App::new(Tree::new(tmp.path().to_path_buf())));
    assert!(s.start_initial_log());
    assert!(s.busy());
    wait_idle(&mut s);
    assert_eq!(s.app().visible_files().len(), 1);
    assert_eq!(s.app().dir_rows().len(), 2);
    assert!(message(&s).contains("1 files logged"), "{}", message(&s));
}

#[test]
fn unreadable_start_directory_shows_a_message() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("missing");
    let mut s = Session::new(App::new(Tree::new(missing)));
    s.start_initial_log();
    wait_idle(&mut s);
    assert!(message(&s).starts_with("Cannot read "), "{}", message(&s));
}

#[test]
fn start_log_effect_relogs_the_branch() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "x").unwrap();
    let mut s = Session::new(App::new(logged(tmp.path())));
    fs::write(tmp.path().join("new.txt"), "x").unwrap();
    let fx = s.handle_key(Key::char('*'));
    assert_eq!(fx, vec![Effect::Redraw]);
    assert!(s.busy());
    wait_idle(&mut s);
    assert_eq!(s.app().visible_files().len(), 2);
}

#[test]
fn progress_appears_on_the_message_line() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = Session::new(App::new(Tree::new(tmp.path().to_path_buf())));
    let root = s.app().tree().root();
    s.start_job_with(root, false, blocking_logger(4242, Arc::default()));
    wait_for(&mut s, |s| message(s).contains("4242"));
    assert!(message(&s).contains("Esc"), "{}", message(&s));
    // A key clears the App's message; the progress comes back at once.
    s.handle_key(Key::plain(KeyCode::Down));
    assert!(message(&s).contains("4242"), "{}", message(&s));
    s.handle_key(Key::plain(KeyCode::Esc));
    wait_idle(&mut s);
}

#[test]
fn esc_cancels_a_relog_and_keeps_the_old_tree() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "x").unwrap();
    let mut s = Session::new(App::new(logged(tmp.path())));
    let root = s.app().tree().root();
    let started = Arc::new(AtomicBool::new(false));
    s.start_job_with(root, false, blocking_logger(1, started.clone()));
    wait_for(&mut s, |_| started.load(Ordering::SeqCst));
    // Keys work on the old tree while the job runs.
    s.handle_key(Key::char('t'));
    assert!(s.app().tree().files(root)[0].tagged_on(0));
    assert_eq!(s.handle_key(Key::plain(KeyCode::Esc)), vec![Effect::Redraw]);
    wait_idle(&mut s);
    let names: Vec<_> = s
        .app()
        .tree()
        .files(root)
        .iter()
        .map(|f| f.name.clone())
        .collect();
    assert_eq!(names, vec!["a.txt"]);
    assert!(message(&s).contains("aborted"), "{}", message(&s));
}

#[test]
fn cancelled_initial_log_keeps_what_was_logged() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = Session::new(App::new(Tree::new(tmp.path().to_path_buf())));
    let root = s.app().tree().root();
    s.start_job_with(root, true, blocking_logger(1, Arc::default()));
    s.handle_key(Key::plain(KeyCode::Esc));
    wait_idle(&mut s);
    assert_eq!(s.app().visible_files().len(), 1);
    assert!(message(&s).contains("aborted"), "{}", message(&s));
}

#[test]
fn second_log_while_busy_is_refused_with_a_message() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = Session::new(App::new(Tree::new(tmp.path().to_path_buf())));
    let root = s.app().tree().root();
    s.start_job_with(root, false, blocking_logger(1, Arc::default()));
    assert!(!s.start_log(root));
    s.handle_key(Key::char('*'));
    assert!(message(&s).contains("in progress"), "{}", message(&s));
    s.handle_key(Key::plain(KeyCode::Esc));
    wait_idle(&mut s);
}

#[test]
fn esc_goes_to_an_open_prompt_first() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = Session::new(App::new(Tree::new(tmp.path().to_path_buf())));
    let root = s.app().tree().root();
    s.start_job_with(root, false, blocking_logger(1, Arc::default()));
    s.handle_key(Key::char('f'));
    assert!(s.app().prompt().is_some());
    s.handle_key(Key::plain(KeyCode::Esc));
    assert!(s.app().prompt().is_none());
    assert!(s.busy());
    s.handle_key(Key::plain(KeyCode::Esc));
    wait_idle(&mut s);
}

#[test]
fn quit_cancels_a_running_job() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = Session::new(App::new(Tree::new(tmp.path().to_path_buf())));
    let root = s.app().tree().root();
    s.start_job_with(root, false, blocking_logger(1, Arc::default()));
    s.handle_key(Key::char('q'));
    assert_eq!(s.handle_key(Key::char('y')), vec![Effect::Quit]);
    // The blocking logger only returns once cancelled.
    wait_idle(&mut s);
}

#[test]
fn v_opens_the_viewer_and_esc_leaves_it() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "first line\nsecond\n").unwrap();
    let mut s = Session::new(App::new(logged(tmp.path())));
    s.handle_key(Key::plain(KeyCode::Enter));
    assert_eq!(s.handle_key(Key::char('v')), vec![Effect::Redraw]);
    assert_eq!(s.app().window(), &Window::Viewer);
    assert!(s.app().message().is_none());
    s.handle_key(Key::plain(KeyCode::Esc));
    assert!(matches!(s.app().window(), Window::File(_)));
}

#[test]
fn viewer_open_failure_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("gone.txt");
    fs::write(&p, "x").unwrap();
    let mut s = Session::new(App::new(logged(tmp.path())));
    s.handle_key(Key::plain(KeyCode::Enter));
    fs::remove_file(&p).unwrap();
    let fx = s.handle_key(Key::char('v'));
    assert!(fx.contains(&Effect::Beep));
    assert!(
        message(&s).starts_with("Cannot view gone.txt"),
        "{}",
        message(&s)
    );
    assert!(matches!(s.app().window(), Window::File(_)));
}

#[test]
fn viewer_clipboard_effect_reaches_the_front_end() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "first line\nsecond\n").unwrap();
    let mut s = Session::new(App::new(logged(tmp.path())));
    s.handle_key(Key::plain(KeyCode::Enter));
    s.handle_key(Key::char('v'));
    s.handle_key(Key::char('l'));
    let fx = s.handle_key(Key::plain(KeyCode::F(4)));
    assert!(
        fx.contains(&Effect::Clipboard("first line\n".into())),
        "{fx:?}"
    );
}

#[test]
fn poll_continues_a_long_viewer_search() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("big.bin");
    let f = fs::File::create(&p).unwrap();
    let len = 40 * tzw_core::viewer::SEARCH_CHUNK as u64;
    f.set_len(len).unwrap();
    drop(f);
    let mut s = Session::new(App::new(logged(tmp.path())));
    s.handle_key(Key::plain(KeyCode::Enter));
    s.handle_key(Key::char('v'));
    s.handle_key(Key::char('f'));
    s.handle_key(Key::char('z'));
    s.handle_key(Key::plain(KeyCode::Enter));
    assert!(s.app().viewer().unwrap().is_pending());
    wait_for(&mut s, |s| !s.app().viewer().unwrap().is_pending());
    assert_eq!(s.app().viewer().unwrap().message(), Some("Not found: z"));
}

#[test]
fn a_log_finishing_while_the_viewer_is_open_keeps_the_viewer() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "x").unwrap();
    let mut s = Session::new(App::new(logged(tmp.path())));
    let root = s.app().tree().root();
    let started = Arc::new(AtomicBool::new(false));
    s.start_job_with(root, true, blocking_logger(1, started.clone()));
    s.handle_key(Key::plain(KeyCode::Enter));
    s.handle_key(Key::char('v'));
    assert_eq!(s.app().window(), &Window::Viewer);
    // Keys go to the viewer while the log runs.
    s.handle_key(Key::char('h'));
    assert_eq!(
        s.app().viewer().unwrap().mode(),
        tzw_core::viewer::Mode::Hex
    );
    assert!(s.busy());
    s.request_close();
    wait_idle(&mut s);
    assert_eq!(s.app().window(), &Window::Viewer);
    s.handle_key(Key::plain(KeyCode::Esc));
    assert!(matches!(s.app().window(), Window::File(_)));
}

#[test]
fn esc_in_a_file_window_closes_it_and_leaves_the_log_running() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "x").unwrap();
    let mut s = Session::new(App::new(logged(tmp.path())));
    let root = s.app().tree().root();
    s.start_job_with(root, true, blocking_logger(1, Arc::default()));
    s.handle_key(Key::plain(KeyCode::Enter));
    assert!(matches!(s.app().window(), Window::File(_)));
    s.handle_key(Key::plain(KeyCode::Esc));
    assert_eq!(s.app().window(), &Window::Dir);
    s.poll();
    assert!(s.busy(), "the log keeps running");
    // Now in the directory window, Esc has nothing else to do: it aborts.
    s.handle_key(Key::plain(KeyCode::Esc));
    wait_idle(&mut s);
    assert!(message(&s).contains("aborted"), "{}", message(&s));
}

#[test]
fn esc_closes_the_statistics_window_and_leaves_the_log_running() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = Session::new(App::new(logged(tmp.path())));
    let root = s.app().tree().root();
    s.start_job_with(root, true, blocking_logger(1, Arc::default()));
    s.handle_key(Key::char('/'));
    assert!(s.app().statistics().is_some());
    s.handle_key(Key::plain(KeyCode::Esc));
    assert!(s.app().statistics().is_none());
    s.poll();
    assert!(s.busy(), "the log keeps running");
    s.handle_key(Key::plain(KeyCode::Esc));
    wait_idle(&mut s);
}

// ---------------------------------------------------------------------------
// File operations (Effect::StartOp)
// ---------------------------------------------------------------------------

use tzw_core::app::OpRequest;
use tzw_core::ops::{OpProgress, OpReport, Phase};
use tzw_ui::session::OpRunner;

/// Replaces the open input line with `text`.
fn set_line(s: &mut Session, text: &str) {
    s.handle_key(Key::ctrl(KeyCode::Backspace));
    for c in text.chars() {
        s.handle_key(Key::char(c));
    }
}

fn root_names(s: &Session) -> Vec<String> {
    let root = s.app().tree().root();
    s.app()
        .tree()
        .files(root)
        .iter()
        .map(|f| f.name.to_string_lossy().into_owned())
        .collect()
}

fn tagged_names(s: &Session) -> Vec<String> {
    let root = s.app().tree().root();
    s.app()
        .tree()
        .files(root)
        .iter()
        .filter(|f| f.tagged_on(0))
        .map(|f| f.name.to_string_lossy().into_owned())
        .collect()
}

/// A runner that reports `done/total`, then blocks until cancelled and
/// reports `done` files done.
fn blocking_runner(done: usize, total: usize, started: Arc<AtomicBool>) -> OpRunner {
    Box::new(move |_tree, _req, cancel, progress| {
        progress(OpProgress {
            done,
            total,
            path: "/x/current.txt".into(),
            phase: Phase::End { untag: false },
        });
        started.store(true, Ordering::SeqCst);
        while !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        OpReport {
            done,
            ..OpReport::default()
        }
    })
}

/// a.txt b.txt in the root, empty dst/; the Normal File Window is open.
fn op_fixture() -> (tempfile::TempDir, Session) {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("dst")).unwrap();
    fs::write(tmp.path().join("a.txt"), "a").unwrap();
    fs::write(tmp.path().join("b.txt"), "b").unwrap();
    let mut s = Session::new(App::new(logged(tmp.path())));
    s.handle_key(Key::plain(KeyCode::Enter));
    (tmp, s)
}

/// Starts a Ctrl-Delete of all files with `runner` and waits until the
/// runner signalled `started`.
fn start_blocking_delete(s: &mut Session, started: &Arc<AtomicBool>, runner: OpRunner) {
    let req = OpRequest::Files(tzw_core::ops::OpPlan {
        kind: tzw_core::ops::OpKind::Delete,
        items: s.app().visible_files().to_vec(),
        dest: Default::default(),
        layout: tzw_core::ops::DestLayout::Flat,
        conflict: tzw_core::ops::Conflict::Ask,
        target_names: Vec::new(),
    });
    assert!(s.start_op_with(req, runner));
    wait_for(s, |_| started.load(Ordering::SeqCst));
}

#[test]
fn start_op_copies_on_a_worker_and_gives_the_tree_back() {
    let (tmp, mut s) = op_fixture();
    let dst = tmp.path().join("dst");
    s.handle_key(Key::char('c'));
    s.handle_key(Key::plain(KeyCode::Enter));
    set_line(&mut s, &dst.display().to_string());
    let fx = s.handle_key(Key::plain(KeyCode::Enter));
    assert_eq!(fx, vec![Effect::Redraw]);
    assert!(s.busy());
    wait_idle(&mut s);
    assert!(!s.app().is_busy());
    assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "a");
    assert_eq!(message(&s), "1 copied");
    assert_eq!(s.app().visible_files().len(), 2);
}

fn type_text(s: &mut Session, text: &str) {
    for c in text.chars() {
        s.handle_key(Key::char(c));
    }
}

#[test]
fn typing_over_the_selected_as_text_names_the_copy() {
    let (tmp, mut s) = op_fixture();
    let dst = tmp.path().join("dst");
    s.handle_key(Key::char('c'));
    type_text(&mut s, "new.txt"); // no clearing first: the name is selected
    s.handle_key(Key::plain(KeyCode::Enter));
    set_line(&mut s, &dst.display().to_string());
    s.handle_key(Key::plain(KeyCode::Enter));
    wait_idle(&mut s);
    assert_eq!(fs::read_to_string(dst.join("new.txt")).unwrap(), "a");
    assert!(!dst.join("a.txt").exists());
    assert!(!dst.join("a.txtnew.txt").exists());
}

#[test]
fn typing_over_the_selected_mask_renames_all_tagged_files() {
    let (tmp, mut s) = op_fixture();
    let dst = tmp.path().join("dst");
    s.handle_key(Key::ctrl(KeyCode::Char('t')));
    s.handle_key(Key::ctrl(KeyCode::Char('c')));
    type_text(&mut s, "*.bak");
    s.handle_key(Key::plain(KeyCode::Enter));
    set_line(&mut s, &dst.display().to_string());
    s.handle_key(Key::plain(KeyCode::Enter)); // To:
    s.handle_key(Key::plain(KeyCode::Enter)); // replace menu: ask
    wait_idle(&mut s);
    let mut names: Vec<String> = fs::read_dir(&dst)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["a.bak", "b.bak"]);
}

#[test]
fn ctrl_move_updates_lists_and_keeps_conflicts_tagged() {
    let (tmp, mut s) = op_fixture();
    let dst = tmp.path().join("dst");
    fs::write(dst.join("b.txt"), "old").unwrap();
    s.handle_key(Key::ctrl(KeyCode::Char('t')));
    s.handle_key(Key::ctrl(KeyCode::Char('m')));
    s.handle_key(Key::plain(KeyCode::Enter));
    set_line(&mut s, &dst.display().to_string());
    s.handle_key(Key::plain(KeyCode::Enter));
    // "No": existing files are not replaced (conflicts).
    s.handle_key(Key::char('n'));
    wait_idle(&mut s);
    assert!(dst.join("a.txt").exists());
    assert!(!tmp.path().join("a.txt").exists());
    assert_eq!(fs::read_to_string(dst.join("b.txt")).unwrap(), "old");
    assert_eq!(root_names(&s), vec!["b.txt"]);
    assert_eq!(tagged_names(&s), vec!["b.txt"]);
    assert_eq!(s.app().visible_files().len(), 1);
    assert!(
        message(&s).starts_with("1 moved, 1 conflict"),
        "{}",
        message(&s)
    );
}

#[test]
fn rename_runs_through_the_session() {
    let (tmp, mut s) = op_fixture();
    s.handle_key(Key::char('r'));
    set_line(&mut s, "z.txt");
    s.handle_key(Key::plain(KeyCode::Enter));
    wait_idle(&mut s);
    assert!(tmp.path().join("z.txt").exists());
    assert_eq!(root_names(&s), vec!["b.txt", "z.txt"]);
    assert_eq!(message(&s), "1 renamed");
}

#[test]
fn progress_of_an_operation_appears_and_esc_cancels_it() {
    let (_tmp, mut s) = op_fixture();
    let started = Arc::new(AtomicBool::new(false));
    start_blocking_delete(&mut s, &started, blocking_runner(1, 2, started.clone()));
    assert!(s.app().is_busy());
    wait_for(&mut s, |s| {
        s.app().busy_status().unwrap_or("").contains("1/2")
    });
    assert!(
        s.app().busy_status().unwrap().contains("Esc"),
        "{:?}",
        s.app().busy_status()
    );
    // Esc aborts the operation, even in a file window (it does not close
    // the window while the App is busy).
    assert_eq!(s.handle_key(Key::plain(KeyCode::Esc)), vec![Effect::Redraw]);
    wait_idle(&mut s);
    assert!(matches!(s.app().window(), Window::File(_)));
    assert!(
        message(&s).starts_with("Aborted: 1 deleted, 1 not done"),
        "{}",
        message(&s)
    );
    // The fake runner changed nothing: the tree is the one from before.
    assert_eq!(root_names(&s), vec!["a.txt", "b.txt"]);
}

#[test]
fn a_move_shows_when_it_writes_to_the_disk() {
    let (_tmp, mut s) = op_fixture();
    let started = Arc::new(AtomicBool::new(false));
    let flag = started.clone();
    let runner: OpRunner = Box::new(move |_tree, _req, cancel, progress| {
        progress(OpProgress {
            done: 2,
            total: 2,
            path: "/media/stick/dst".into(),
            phase: Phase::Flushing,
        });
        flag.store(true, Ordering::SeqCst);
        while !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        OpReport::default()
    });
    start_blocking_delete(&mut s, &started, runner);
    wait_for(&mut s, |s| {
        s.app()
            .busy_status()
            .unwrap_or("")
            .contains("Writing to disk: /media/stick/dst")
    });
    s.handle_key(Key::plain(KeyCode::Esc));
    wait_idle(&mut s);
}

/// Reports both files of the fixture as done without touching them.
fn reporting_runner(started: Arc<AtomicBool>, then_panic: bool) -> OpRunner {
    Box::new(move |tree, _req, cancel, progress| {
        let root = tree.path(tree.root());
        for (i, n) in ["b.txt", "a.txt"].into_iter().enumerate() {
            for (done, phase) in [(i, Phase::Start), (i + 1, Phase::End { untag: true })] {
                progress(OpProgress {
                    done,
                    total: 2,
                    path: root.join(n),
                    phase,
                });
            }
        }
        started.store(true, Ordering::SeqCst);
        if then_panic {
            panic!("runner failure (expected by the test)");
        }
        while !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        OpReport::default()
    })
}

fn tagged_on_screen(s: &Session) -> usize {
    s.app().stats().tagged
}

#[test]
fn every_file_event_reaches_the_list_and_abort_leaves_the_real_tree() {
    let (_tmp, mut s) = op_fixture();
    s.handle_key(Key::ctrl(KeyCode::Char('t')));
    s.handle_key(Key::plain(KeyCode::Down));
    let started = Arc::new(AtomicBool::new(false));
    start_blocking_delete(&mut s, &started, reporting_runner(started.clone(), false));
    // All four events, however quickly they came, and the last status.
    wait_for(&mut s, |s| {
        tagged_on_screen(s) == 0 && s.app().busy_status().unwrap_or("").contains("2/2")
    });
    assert!(s.app().job_shows_files());
    assert_eq!(s.app().pane().file_row, 0, "a.txt came last");
    s.handle_key(Key::plain(KeyCode::Esc));
    wait_idle(&mut s);
    assert_eq!(tagged_names(&s), vec!["a.txt", "b.txt"]);
    assert_eq!(tagged_on_screen(&s), 2);
    assert_eq!(s.app().pane().file_row, 1, "back on b.txt");
}

#[test]
fn a_poll_takes_a_bounded_number_of_events() {
    const EVENTS: usize = 120_000;
    let (_tmp, mut s) = op_fixture();
    let sent = Arc::new(AtomicBool::new(false));
    let flag = sent.clone();
    let runner: OpRunner = Box::new(move |_tree, _req, _cancel, progress| {
        for done in 1..=EVENTS {
            progress(OpProgress {
                done,
                total: EVENTS,
                path: "/x/current.txt".into(),
                phase: Phase::End { untag: false },
            });
        }
        flag.store(true, Ordering::SeqCst);
        OpReport {
            done: EVENTS,
            ..OpReport::default()
        }
    });
    let req = OpRequest::Files(tzw_core::ops::OpPlan {
        kind: tzw_core::ops::OpKind::Delete,
        items: s.app().visible_files().to_vec(),
        dest: Default::default(),
        layout: tzw_core::ops::DestLayout::Flat,
        conflict: tzw_core::ops::Conflict::Ask,
        target_names: Vec::new(),
    });
    assert!(s.start_op_with(req, runner));
    // No poll until every event is queued.
    let start = Instant::now();
    while !sent.load(Ordering::SeqCst) {
        assert!(start.elapsed() < Duration::from_secs(10), "nothing sent");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(s.poll());
    assert!(s.busy(), "one poll drained the whole queue");
    let status = s.app().busy_status().unwrap().to_string();
    assert!(status.contains(&format!("/{EVENTS}: ")), "{status}");
    wait_idle(&mut s);
    assert_eq!(message(&s), format!("{EVENTS} deleted"));
}

#[test]
fn a_panicking_runner_drops_the_copy() {
    let (_tmp, mut s) = op_fixture();
    s.handle_key(Key::ctrl(KeyCode::Char('t')));
    let started = Arc::new(AtomicBool::new(false));
    start_blocking_delete(&mut s, &started, reporting_runner(started.clone(), true));
    wait_for(&mut s, |s| !s.app().is_busy());
    assert!(!s.app().job_shows_files());
    // The worker's tree, not the copy without tags, was taken back.
    assert_eq!(tagged_names(&s), vec!["a.txt", "b.txt"]);
    wait_idle(&mut s);
    assert_eq!(root_names(&s), vec!["a.txt", "b.txt"]);
}

#[test]
fn keys_while_an_operation_runs() {
    let (_tmp, mut s) = op_fixture();
    let started = Arc::new(AtomicBool::new(false));
    start_blocking_delete(&mut s, &started, blocking_runner(0, 2, started.clone()));
    for k in [
        Key::plain(KeyCode::Down),
        Key::char('t'),
        Key::char('*'),
        Key::char('c'),
    ] {
        assert_eq!(s.handle_key(k), vec![Effect::Beep], "{k:?}");
        assert!(message(&s).contains("in progress"), "{}", message(&s));
        assert!(s.app().prompt().is_none());
    }
    // A log request cannot start while the tree is out.
    let root = s.app().tree().root();
    assert!(!s.start_log(root));
    // Quit: confirmed, it aborts and quits once the worker is back.
    s.handle_key(Key::char('q'));
    assert!(s.app().prompt().is_some());
    let fx = s.handle_key(Key::char('y'));
    assert!(!fx.contains(&Effect::Quit), "{fx:?}");
    assert!(!s.quit_requested());
    wait_idle(&mut s);
    assert!(s.quit_requested());
    assert!(!s.app().is_busy());
}

#[test]
fn start_op_while_logging_is_refused() {
    let (tmp, mut s) = op_fixture();
    let root = s.app().tree().root();
    s.start_job_with(root, false, blocking_logger(1, Arc::default()));
    s.handle_key(Key::char('c'));
    s.handle_key(Key::plain(KeyCode::Enter));
    set_line(&mut s, &tmp.path().join("dst").display().to_string());
    s.handle_key(Key::plain(KeyCode::Enter));
    assert!(!s.app().is_busy());
    assert!(message(&s).contains("in progress"), "{}", message(&s));
    assert!(!tmp.path().join("dst/a.txt").exists());
    s.handle_key(Key::plain(KeyCode::Esc)); // closes the file window
    s.handle_key(Key::plain(KeyCode::Esc)); // aborts the log
    wait_idle(&mut s);
}

#[test]
fn a_runner_panicking_midway_leaves_a_consistent_app_and_relogs() {
    let (tmp, mut s) = op_fixture();
    let started = Arc::new(AtomicBool::new(false));
    let flag = started.clone();
    let runner: OpRunner = Box::new(move |tree, _req, _cancel, _progress| {
        flag.store(true, Ordering::SeqCst);
        // Half an update: one entry gone from the tree (not from disk).
        let root = tree.root();
        tree.files_mut(root).remove(0);
        panic!("runner failure (expected by the test)");
    });
    start_blocking_delete(&mut s, &started, runner);
    wait_for(&mut s, |s| !s.app().is_busy());
    assert!(message(&s).contains("relog"), "{}", message(&s));
    assert!(message(&s).contains("tags cleared"), "{}", message(&s));
    for (c, r) in [(100, 30), (80, 24), (40, 10)] {
        let _ = tzw_ui::render::render(s.app(), c, r);
    }
    wait_idle(&mut s);
    // The relog put the tree back in step with the disk.
    assert!(tmp.path().join("a.txt").exists());
    assert_eq!(root_names(&s), vec!["a.txt", "b.txt"]);
    assert_eq!(s.app().visible_files().len(), 2);
    for (c, r) in [(100, 30), (80, 24), (40, 10)] {
        let _ = tzw_ui::render::render(s.app(), c, r);
    }
    assert!(
        message(&s).contains("failed"),
        "the failure stays visible after the relog: {}",
        message(&s)
    );
}

#[test]
fn relog_finishing_during_an_op_prompt_cancels_it_with_a_visible_message() {
    let (tmp, mut s) = op_fixture();
    let root = s.app().tree().root();
    let started = Arc::new(AtomicBool::new(false));
    // An initial-style log (a cancelled one is still installed).
    s.start_job_with(root, true, blocking_logger(1, started.clone()));
    wait_for(&mut s, |_| started.load(Ordering::SeqCst));
    s.handle_key(Key::char('d'));
    assert!(s.app().prompt().is_some());
    // Let the log finish (cancel it; the partial tree is installed).
    s.request_close();
    wait_idle(&mut s);
    assert!(s.app().prompt().is_none());
    assert!(
        message(&s).contains("operation cancelled"),
        "{}",
        message(&s)
    );
    s.handle_key(Key::char('y'));
    assert!(!s.busy());
    assert!(tmp.path().join("a.txt").exists());
}

#[test]
fn closing_the_window_during_an_operation_waits_for_it() {
    let (_tmp, mut s) = op_fixture();
    assert!(s.request_close(), "idle: may close at once");
    let started = Arc::new(AtomicBool::new(false));
    start_blocking_delete(&mut s, &started, blocking_runner(0, 2, started.clone()));
    assert!(!s.request_close());
    assert!(!s.quit_requested());
    wait_idle(&mut s);
    assert!(s.quit_requested());
}

// ---------------------------------------------------------------------------
// Archive jobs (Task 14)
// ---------------------------------------------------------------------------

#[test]
fn archive_and_extract_run_through_the_session() {
    let (tmp, mut s) = op_fixture();
    // Ctrl-T, Ctrl-F5: both files into ab.zip.
    s.handle_key(Key::ctrl(KeyCode::Char('t')));
    s.handle_key(Key::ctrl(KeyCode::F(5)));
    set_line(&mut s, &tmp.path().join("ab.zip").display().to_string());
    s.handle_key(Key::plain(KeyCode::Enter));
    wait_idle(&mut s);
    assert_eq!(message(&s), "2 archived");
    assert!(root_names(&s).contains(&"ab.zip".to_string()));
    assert!(tagged_names(&s).is_empty());

    // Highlight ab.zip (a.txt, ab.zip, b.txt), open it (Shift-F5) and
    // extract all of it into dst (C at its top, Relative with Alt-C).
    s.handle_key(Key::plain(KeyCode::Down));
    s.handle_key(Key::new(
        KeyCode::F(5),
        Mods {
            shift: true,
            ..Mods::default()
        },
    ));
    assert!(s.app().in_archive());
    s.handle_key(Key::alt(KeyCode::Char('c')));
    set_line(&mut s, &tmp.path().join("dst").display().to_string());
    s.handle_key(Key::plain(KeyCode::Enter));
    s.handle_key(Key::char('r'));
    s.handle_key(Key::plain(KeyCode::Enter));
    wait_idle(&mut s);
    assert_eq!(message(&s), "2 extracted");
    assert!(s.app().in_archive());
    assert_eq!(
        fs::read_to_string(tmp.path().join("dst/b.txt")).unwrap(),
        "b"
    );
    let real = s.app().real_tree();
    let dst = real.find_dir(&tmp.path().join("dst")).unwrap();
    assert_eq!(real.files(dst).len(), 2);
}

#[test]
fn extraction_progress_shows_the_member_count_and_esc_cancels() {
    let (_tmp, mut s) = op_fixture();
    let started = Arc::new(AtomicBool::new(false));
    let req = OpRequest::Extract(tzw_core::app::ExtractPlan {
        archive: "/x/a.zip".into(),
        picks: Vec::new(),
        dest: "/x/dst".into(),
        conflict: tzw_core::ops::Conflict::Ask,
        files: None,
        purpose: tzw_core::app::ExtractPurpose::Copy,
        max_bytes: None,
        same_name: Vec::new(),
    });
    // A branch reports `total: 0` (members are not known in advance).
    assert!(s.start_op_with(req, blocking_runner(7, 0, started.clone())));
    wait_for(&mut s, |_| started.load(Ordering::SeqCst));
    wait_for(&mut s, |s| {
        s.app()
            .busy_status()
            .unwrap_or("")
            .contains("Extracting 7:")
    });
    assert!(!s.app().busy_status().unwrap().contains("7/0"));
    s.handle_key(Key::plain(KeyCode::Esc));
    wait_idle(&mut s);
    assert!(
        message(&s).starts_with("Aborted: 7 extracted"),
        "{}",
        message(&s)
    );
}

#[test]
fn initial_log_reads_one_level_only() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("sub/deeper")).unwrap();
    fs::write(tmp.path().join("a.txt"), "x").unwrap();
    fs::write(tmp.path().join("sub/b.txt"), "x").unwrap();
    let mut s = Session::new(App::new(Tree::new(tmp.path().to_path_buf())));
    s.start_initial_log();
    wait_idle(&mut s);
    let tree = s.app().tree();
    assert_eq!(s.app().dir_rows().len(), 2);
    let sub = tree.find_dir(&tmp.path().join("sub")).unwrap();
    assert!(!tree.is_logged(sub));
    assert!(tree.files(sub).is_empty());
}

#[test]
fn prune_runs_as_a_job_with_its_own_status() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("d/sub")).unwrap();
    fs::write(tmp.path().join("d/sub/a"), "a").unwrap();
    let mut s = Session::new(App::new(logged(tmp.path())));
    s.handle_key(Key::plain(KeyCode::Down));
    s.handle_key(Key::alt(KeyCode::Char('p')));
    for c in "prune".chars() {
        s.handle_key(Key::char(c));
    }
    s.handle_key(Key::plain(KeyCode::Enter));
    assert!(s.app().is_busy());
    let status = s.app().busy_status().unwrap_or("").to_string();
    assert!(status.starts_with("Pruning d ..."), "{status}");
    assert!(!status.contains("files"), "{status}");
    wait_idle(&mut s);
    assert!(!tmp.path().join("d").exists());
    assert_eq!(message(&s), "3 deleted");
}

#[test]
fn esc_aborts_a_directory_operation() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("d")).unwrap();
    let mut s = Session::new(App::new(logged(tmp.path())));
    s.handle_key(Key::plain(KeyCode::Down));
    s.handle_key(Key::alt(KeyCode::Char('g')));
    // The runner only waits for the abort.
    let tree = s.app().tree();
    let dir = tree.children(tree.root())[0];
    let req = OpRequest::Dir(tzw_core::dirops::DirOp {
        dir,
        name: "d".into(),
        ident: tzw_core::dirops::ident_at(&tmp.path().join("d")).unwrap(),
        action: tzw_core::dirops::DirAction::Delete,
    });
    s.handle_key(Key::plain(KeyCode::Esc));
    assert!(s.start_op_with(
        req,
        Box::new(|_, _, cancel, _| {
            while !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(1));
            }
            Default::default()
        }),
    ));
    s.handle_key(Key::plain(KeyCode::Esc));
    wait_idle(&mut s);
    // No "not done" count: nothing is counted in advance.
    assert_eq!(message(&s), "Aborted: 0 deleted");
}

#[test]
fn the_hidden_files_setting_survives_a_restart() {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let root = t.path().join("root");
    fs::create_dir_all(root.join(".conf")).unwrap();
    let file = t.path().join("cfg/settings");

    let mut s = Session::new(App::new(logged(&root)));
    s.use_settings_file(file.clone());
    assert!(s.app().tree().show_hidden());
    s.handle_key(Key::ctrl(KeyCode::Char('h')));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "show_hidden = false\nfilter_case = false\next_width = 6\n"
    );

    let mut s = Session::new(App::new(logged(&root)));
    s.use_settings_file(file.clone());
    assert!(!s.app().tree().show_hidden());

    // Starting on a hidden directory shows them, says so and keeps the
    // stored setting.
    let mut s = Session::new(App::new(Tree::new(root.join(".conf"))));
    s.use_settings_file(file.clone());
    assert!(s.app().tree().show_hidden());
    s.start_initial_log();
    wait_idle(&mut s);
    assert!(message(&s).contains("Hidden files"), "{}", message(&s));
    s.handle_key(Key::plain(KeyCode::Down));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "show_hidden = false\nfilter_case = false\next_width = 6\n"
    );
}

#[test]
fn the_case_setting_of_the_filter_survives_a_restart() {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let root = t.path().join("root");
    fs::create_dir_all(&root).unwrap();
    let file = t.path().join("cfg/settings");
    let mut s = Session::new(App::new(logged(&root)));
    s.use_settings_file(file.clone());
    s.handle_key(Key::char('f'));
    s.handle_key(Key::plain(KeyCode::F(2)));
    s.handle_key(Key::plain(KeyCode::Enter));

    let mut s = Session::new(App::new(logged(&root)));
    s.use_settings_file(file);
    assert!(s.app().filter_case());
}

#[test]
fn l_logs_a_new_drive_in_the_background_one_level_deep() {
    use tzw_core::mounts::Mounts;
    let t = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    for p in ["a/x", "b/y/z", "b/m/in"] {
        fs::create_dir_all(base.join(p)).unwrap();
    }
    fs::write(base.join("b/one"), b"1").unwrap();
    fs::write(base.join("b/m/in/two"), b"2").unwrap();
    let mut tree = Tree::with_mounts(base.join("a"), Mounts::fixed(vec![base.join("b/m")]));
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
    let mut s = Session::new(App::new(tree));
    s.handle_key(Key::char('l'));
    for c in base.join("b").to_str().unwrap().chars() {
        s.handle_key(Key::char(c));
    }
    s.handle_key(Key::plain(KeyCode::Enter));
    assert!(s.busy(), "logged in the background");
    wait_idle(&mut s);
    let app = s.app();
    let tree = app.tree();
    assert_eq!(tree.drives().len(), 2);
    let top = tree.root();
    assert_eq!(tree.path(top), base.join("b"));
    assert_eq!(tree.files(top).len(), 1);
    let y = tree.find_dir(&base.join("b/y")).unwrap();
    assert!(!tree.is_logged(y), "one level only");
    // `*` on the drive does not enter the mount point.
    s.handle_key(Key::char('*'));
    wait_idle(&mut s);
    let tree = s.app().tree();
    let m = tree.find_dir(&base.join("b/m")).unwrap();
    assert!(tree.is_door(m) && !tree.is_logged(m) && tree.children(m).is_empty());
    assert!(tree.is_logged(tree.find_dir(&base.join("b/y/z")).unwrap()));
    assert!(matches!(s.app().window(), Window::Dir));
    let _ = Effect::Redraw;
}

#[test]
fn a_drive_logged_while_another_log_runs_is_logged_afterwards() {
    use tzw_core::mounts::Mounts;
    let t = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    for p in ["a/x", "b/y"] {
        fs::create_dir_all(base.join(p)).unwrap();
    }
    fs::write(base.join("b/one"), b"1").unwrap();
    let tree = Tree::with_mounts(base.join("a"), Mounts::fixed(Vec::new()));
    let mut s = Session::new(App::new(tree));
    let root = s.app().tree().root();
    let started = Arc::new(AtomicBool::new(false));
    s.start_job_with(root, true, blocking_logger(1, started.clone()));
    wait_for(&mut s, |_| started.load(Ordering::SeqCst));
    s.handle_key(Key::char('l'));
    for c in base.join("b").to_str().unwrap().chars() {
        s.handle_key(Key::char(c));
    }
    s.handle_key(Key::plain(KeyCode::Enter));
    assert_eq!(s.app().tree().drives().len(), 2);
    // The first log ends; the new drive is logged after it.
    s.handle_key(Key::plain(KeyCode::Esc));
    wait_idle(&mut s);
    let tree = s.app().tree();
    let b = tree
        .drives()
        .iter()
        .copied()
        .find(|&d| tree.path(d) == base.join("b"))
        .expect("the drive stays");
    assert!(tree.is_logged(b), "logged after the other log");
    assert_eq!(tree.files(b).len(), 1);
}

#[test]
fn a_drive_log_waiting_behind_a_log_whose_worker_died_still_starts() {
    use tzw_core::mounts::Mounts;
    let t = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    for p in ["a/x", "b/y"] {
        fs::create_dir_all(base.join(p)).unwrap();
    }
    fs::write(base.join("b/one"), b"1").unwrap();
    let tree = Tree::with_mounts(base.join("a"), Mounts::fixed(Vec::new()));
    let mut s = Session::new(App::new(tree));
    let root = s.app().tree().root();
    let go = Arc::new(AtomicBool::new(false));
    let g2 = go.clone();
    let dying: Logger = Box::new(move |_, _, _| {
        while !g2.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("worker dies (test)");
    });
    s.start_job_with(root, true, dying);
    s.handle_key(Key::char('l'));
    for c in base.join("b").to_str().unwrap().chars() {
        s.handle_key(Key::char(c));
    }
    s.handle_key(Key::plain(KeyCode::Enter));
    go.store(true, Ordering::SeqCst);
    wait_idle(&mut s);
    let tree = s.app().tree();
    let b = *tree.drives().last().unwrap();
    assert_eq!(tree.path(b), base.join("b"));
    assert!(tree.is_logged(b), "logged after the lost log");
}

#[test]
fn the_extension_column_survives_a_restart() {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let root = t.path().join("root");
    fs::create_dir_all(&root).unwrap();
    let file = t.path().join("cfg/settings");
    let mut s = Session::new(App::new(logged(&root)));
    s.use_settings_file(file.clone());
    s.handle_key(Key::shift(KeyCode::Left));
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.lines().any(|l| l == "ext_width = 7"), "{text}");

    let mut s = Session::new(App::new(logged(&root)));
    s.use_settings_file(file.clone());
    assert_eq!(s.app().ext_width(), 7);

    // An unreadable value means the default.
    fs::write(&file, "ext_width = wide\n").unwrap();
    let mut s = Session::new(App::new(logged(&root)));
    s.use_settings_file(file);
    assert_eq!(s.app().ext_width(), 6);
}

/// Compares `a` (with `x` an hour older) with `b` by name and date in a
/// session with `config`: is `a/x` tagged?
fn compared_within_an_hour(config: &str) -> bool {
    let t = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("a")).unwrap();
    for (p, secs) in [
        (t.path().join("a/x"), 10_000),
        (other.path().join("x"), 13_600),
    ] {
        fs::write(&p, "x").unwrap();
        let f = fs::OpenOptions::new().write(true).open(&p).unwrap();
        f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }
    let mut s = Session::new(App::new(logged(t.path())));
    s.set_config(tzw_ui::launch::Config::parse(config));
    s.handle_key(Key::plain(KeyCode::Down));
    s.handle_key(Key::char('c'));
    for c in other.path().display().to_string().chars() {
        s.handle_key(Key::char(c));
    }
    s.handle_key(Key::plain(KeyCode::Enter));
    for c in "iii".chars() {
        s.handle_key(Key::char(c));
    }
    s.handle_key(Key::plain(KeyCode::Enter));
    wait_idle(&mut s);
    let tree = s.app().tree();
    let a = tree.children(tree.root())[0];
    tree.is_tagged(&tree.files(a)[0])
}

#[test]
fn the_ui_passes_the_tolerance_from_the_config() {
    let config = tzw_ui::launch::Config::parse("compare_ignore_2s = yes\ncompare_ignore_1h = on");
    assert!(config.compare_ignore_2s && config.compare_ignore_1h);
    assert_eq!(
        tzw_ui::launch::Config::parse("compare_ignore_2s = no"),
        tzw_ui::launch::Config::default()
    );
    assert!(!compared_within_an_hour(""));
    assert!(compared_within_an_hour("compare_ignore_1h = yes"));
}

#[test]
fn the_start_shows_where_the_help_is() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a"), "x").unwrap();
    let s = Session::new(App::new(logged(t.path())));
    assert_eq!(
        s.app().message(),
        Some("F1 opens the help, inside a command the matching section")
    );
}

#[test]
fn copy_with_a_new_name_through_the_as_and_to_prompts() {
    let (tmp, mut s) = op_fixture();
    s.handle_key(Key::char('c'));
    assert_eq!(
        s.app().input().map(|(l, _)| l),
        Some("Copy a.txt as:".into())
    );
    set_line(&mut s, "n.txt");
    s.handle_key(Key::plain(KeyCode::Enter));
    set_line(&mut s, &tmp.path().join("dst").display().to_string());
    s.handle_key(Key::plain(KeyCode::Enter));
    wait_idle(&mut s);
    assert_eq!(
        fs::read_to_string(tmp.path().join("dst/n.txt")).unwrap(),
        "a"
    );
    assert!(!tmp.path().join("dst/a.txt").exists());
    assert!(
        tmp.path().join("a.txt").exists(),
        "a copy leaves the source"
    );
}

#[test]
fn ctrl_copy_with_a_mask_names_every_tagged_file() {
    let (tmp, mut s) = op_fixture();
    s.handle_key(Key::ctrl(KeyCode::Char('t')));
    s.handle_key(Key::ctrl(KeyCode::Char('c')));

    set_line(&mut s, "*.bak");

    s.handle_key(Key::plain(KeyCode::Enter));

    set_line(&mut s, &tmp.path().join("dst").display().to_string());
    s.handle_key(Key::plain(KeyCode::Enter));
    // The replace menu follows for tagged files: Y replaces (nothing exists).
    s.handle_key(Key::char('y'));
    wait_idle(&mut s);
    assert_eq!(
        fs::read_to_string(tmp.path().join("dst/a.bak")).unwrap(),
        "a"
    );
    assert_eq!(
        fs::read_to_string(tmp.path().join("dst/b.bak")).unwrap(),
        "b"
    );
    assert!(tmp.path().join("a.txt").exists() && tmp.path().join("b.txt").exists());
}

#[test]
fn move_with_a_new_name_removes_the_source() {
    let (tmp, mut s) = op_fixture();
    s.handle_key(Key::char('m'));
    set_line(&mut s, "moved.txt");
    s.handle_key(Key::plain(KeyCode::Enter));
    set_line(&mut s, &tmp.path().join("dst").display().to_string());
    s.handle_key(Key::plain(KeyCode::Enter));
    wait_idle(&mut s);
    assert_eq!(
        fs::read_to_string(tmp.path().join("dst/moved.txt")).unwrap(),
        "a"
    );
    assert!(!tmp.path().join("a.txt").exists());
    assert!(tmp.path().join("b.txt").exists());
}

#[test]
fn the_as_prompt_accepts_typed_text_and_enter_alone_keeps_the_name() {
    let (tmp, mut s) = op_fixture();
    s.handle_key(Key::char('c'));
    s.handle_key(Key::plain(KeyCode::Enter)); // name unchanged
    set_line(&mut s, &tmp.path().join("dst").display().to_string());
    s.handle_key(Key::plain(KeyCode::Enter));
    wait_idle(&mut s);
    assert!(tmp.path().join("dst/a.txt").exists());
}
