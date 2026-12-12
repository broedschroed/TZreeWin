// SPDX-License-Identifier: GPL-3.0-or-later

//! `Session`: the App plus background log jobs (no display needed).

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tzw_core::app::{App, Effect};
use tzw_core::keys::{Key, KeyCode, Window};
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
            tagged: false,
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
    assert!(message(&s).contains("2 files logged"), "{}", message(&s));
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
    assert!(s.app().tree().files(root)[0].tagged);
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
fn viewer_is_not_available_yet() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "x").unwrap();
    let mut s = Session::new(App::new(logged(tmp.path())));
    s.handle_key(Key::plain(KeyCode::Enter));
    assert_eq!(s.handle_key(Key::char('v')), vec![Effect::Redraw]);
    assert!(message(&s).contains("not available yet"), "{}", message(&s));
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
