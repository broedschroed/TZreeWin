// SPDX-License-Identifier: GPL-3.0-or-later

//! The per-file questions of Ctrl-D (`Delete <path>?  Yes  No  All  Esc`).

use std::fs;
use std::path::{Path, PathBuf};

use tzw_core::app::{App, Effect, OpRequest, PromptKind, STALE_MSG};
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::ops::OpKind;
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_core::view::FileRef;

fn key(tok: &str) -> Key {
    let (mods, rest) = match tok.strip_prefix("C-") {
        Some(r) => (
            Mods {
                ctrl: true,
                ..Mods::default()
            },
            r,
        ),
        None => (Mods::default(), tok),
    };
    let code = match rest {
        "Esc" => KeyCode::Esc,
        "Enter" => KeyCode::Enter,
        "Down" => KeyCode::Down,
        "F4" => KeyCode::F(4),
        c if c.chars().count() == 1 => KeyCode::Char(c.chars().next().unwrap()),
        other => panic!("unknown key token {other:?}"),
    };
    Key { code, mods }
}

fn press(app: &mut App, seq: &str) -> Vec<Effect> {
    seq.split_whitespace()
        .flat_map(|t| app.handle_key(key(t)))
        .collect()
}

fn logged(root: &Path) -> Tree {
    let mut tree = Tree::new(root.to_path_buf());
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
}

/// root: a.txt b.txt c.bin, all three tagged (cursor on a.txt).
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    for n in ["a.txt", "b.txt", "c.bin"] {
        fs::write(t.path().join(n), n).unwrap();
    }
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter t t t");
    (t, app)
}

fn fref(app: &App, name: &str) -> FileRef {
    let root = app.tree().root();
    let idx = (app.tree().files(root).iter())
        .position(|f| f.name == name)
        .unwrap();
    FileRef { dir: root, idx }
}

fn kind(app: &App) -> Option<PromptKind> {
    app.prompt().map(|p| p.kind)
}

fn label(app: &App) -> String {
    app.prompt().expect("prompt open").label()
}

fn deleted(fx: &[Effect]) -> Option<Vec<FileRef>> {
    fx.iter().find_map(|e| match e {
        Effect::StartOp(OpRequest::Files(p)) if p.kind == OpKind::Delete => Some(p.items.clone()),
        _ => None,
    })
}

fn no_job(fx: &[Effect]) {
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::StartOp(_))),
        "{fx:?}"
    );
}

fn path_of(t: &tempfile::TempDir, n: &str) -> PathBuf {
    t.path().join(n)
}

#[test]
fn ctrl_d_asks_for_each_file_by_default() {
    let (t, mut app) = sample();
    press(&mut app, "C-d");
    assert_eq!(kind(&app), Some(PromptKind::DeleteConfirm));
    assert!(label(&app).contains("F4 ask each: on"), "{}", label(&app));
    let fx = press(&mut app, "y");
    no_job(&fx);
    assert_eq!(kind(&app), Some(PromptKind::AskEach));
    assert_eq!(
        label(&app),
        format!(
            "Delete {}?  Yes  No  All  Esc",
            path_of(&t, "a.txt").display()
        )
    );
    // Other keys beep and keep the question.
    assert_eq!(press(&mut app, "x"), vec![Effect::Beep]);
    assert_eq!(kind(&app), Some(PromptKind::AskEach));
}

#[test]
fn yes_no_all_decide_which_files_are_deleted() {
    let (_t, mut app) = sample();
    press(&mut app, "C-d y");
    no_job(&press(&mut app, "y"));
    assert!(label(&app).contains("b.txt"), "{}", label(&app));
    no_job(&press(&mut app, "n"));
    assert!(label(&app).contains("c.bin"), "{}", label(&app));
    let fx = press(&mut app, "a");
    assert_eq!(
        deleted(&fx),
        Some(vec![fref(&app, "a.txt"), fref(&app, "c.bin")])
    );
    assert!(app.prompt().is_none());
}

#[test]
fn all_approves_every_remaining_file() {
    let (_t, mut app) = sample();
    press(&mut app, "C-d y n");
    let fx = press(&mut app, "a");
    assert_eq!(
        deleted(&fx),
        Some(vec![fref(&app, "b.txt"), fref(&app, "c.bin")])
    );
    let (_t, mut app) = sample();
    press(&mut app, "C-d y");
    let fx = press(&mut app, "a");
    assert_eq!(deleted(&fx).map(|v| v.len()), Some(3));
}

#[test]
fn esc_in_a_question_deletes_nothing() {
    let (t, mut app) = sample();
    press(&mut app, "C-d y y");
    let fx = press(&mut app, "Esc");
    no_job(&fx);
    assert!(app.prompt().is_none());
    assert!(path_of(&t, "a.txt").exists());
    // Nothing is left of the questions: Y does not start anything.
    no_job(&press(&mut app, "y"));
}

#[test]
fn no_to_every_file_starts_no_job() {
    let (_t, mut app) = sample();
    press(&mut app, "C-d y");
    let fx = press(&mut app, "n n n");
    no_job(&fx);
    assert!(app.prompt().is_none());
    assert_eq!(app.message(), Some("Nothing deleted"));
}

#[test]
fn f4_turns_the_questions_off_for_the_session() {
    let (_t, mut app) = sample();
    press(&mut app, "C-d F4");
    assert!(label(&app).contains("F4 ask each: off"), "{}", label(&app));
    let fx = press(&mut app, "y");
    assert_eq!(deleted(&fx).map(|v| v.len()), Some(3));
    // Kept for the session.
    press(&mut app, "C-d");
    assert!(label(&app).contains("F4 ask each: off"), "{}", label(&app));
    press(&mut app, "F4");
    assert!(label(&app).contains("F4 ask each: on"), "{}", label(&app));
    assert_eq!(kind(&app), Some(PromptKind::DeleteConfirm));
}

#[test]
fn a_relog_during_the_questions_cancels() {
    let (t, mut app) = sample();
    press(&mut app, "C-d y y");
    fs::write(t.path().join("a0.txt"), "new").unwrap();
    let sub = logged(t.path());
    let root = app.tree().root();
    app.install_log(root, sub);
    assert!(app.prompt().is_none());
    no_job(&press(&mut app, "a"));
    assert!(path_of(&t, "b.txt").exists());
}

#[test]
fn a_graft_that_moves_an_approved_file_cancels_everything() {
    let (t, mut app) = sample();
    press(&mut app, "C-d y y n");
    fs::write(t.path().join("a0.txt"), "new").unwrap();
    let sub = logged(t.path());
    let root = app.tree().root();
    app.tree_mut().graft(root, sub);
    let fx = press(&mut app, "y");
    no_job(&fx);
    assert!(app.prompt().is_none());
    assert_eq!(app.message(), Some(STALE_MSG));
    assert!(path_of(&t, "a.txt").exists());
}

#[test]
fn all_on_tens_of_thousands_of_files_is_fast() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..20_000 {
        fs::write(t.path().join(format!("f{i:05}")), "").unwrap();
    }
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter C-t");
    let start = std::time::Instant::now();
    press(&mut app, "C-d y");
    let fx = press(&mut app, "a");
    assert_eq!(deleted(&fx).map(|v| v.len()), Some(20_000));
    assert!(start.elapsed().as_secs_f64() < 2.0, "{:?}", start.elapsed());
}

#[test]
fn d_on_one_file_still_asks_once() {
    let (_t, mut app) = sample();
    // Tagging moved the cursor to the last file.
    press(&mut app, "d");
    assert_eq!(kind(&app), Some(PromptKind::DeleteConfirm));
    assert!(!label(&app).contains("F4"), "{}", label(&app));
    let fx = press(&mut app, "y");
    assert_eq!(deleted(&fx), Some(vec![fref(&app, "c.bin")]));
}

#[test]
fn the_highlight_follows_the_questions_and_goes_back() {
    let (_t, mut app) = sample();
    let before = app.cursor().file;
    press(&mut app, "C-d");
    // F4 would turn the questions off: leave them on.
    assert_eq!(
        app.prompt().map(|p| p.kind),
        Some(PromptKind::DeleteConfirm)
    );
    press(&mut app, "y");
    assert_eq!(app.prompt().map(|p| p.kind), Some(PromptKind::AskEach));
    assert_eq!(app.cursor().file, Some(fref(&app, "a.txt")));
    press(&mut app, "n");
    assert_eq!(app.cursor().file, Some(fref(&app, "b.txt")));
    press(&mut app, "n");
    assert_eq!(app.cursor().file, Some(fref(&app, "c.bin")));
    // Every answer "No": nothing is deleted and the highlight is back.
    press(&mut app, "n");
    assert_eq!(app.cursor().file, before);

    press(&mut app, "C-d y n");
    assert_eq!(app.cursor().file, Some(fref(&app, "b.txt")));
    press(&mut app, "Esc");
    assert_eq!(app.cursor().file, before);
}
