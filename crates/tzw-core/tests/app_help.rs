// SPDX-License-Identifier: GPL-3.0-or-later

//! F1 asks for the manual at the place that fits what is open, Shift-F1
//! says what program this is.

mod common;

use std::collections::HashSet;

use common::*;
use tzw_core::app::{App, Effect, HelpTopic, PromptKind};

fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt", "b.txt", "x/d.txt", "dst/"]);
    let app = app_on(t.path());
    (t, app)
}

fn f1(app: &mut App) -> Vec<Effect> {
    press(app, "F1")
}

fn manual(topic: HelpTopic) -> Vec<Effect> {
    vec![Effect::OpenManual(topic)]
}

#[test]
fn f1_asks_for_the_manual_and_keeps_what_was_open() {
    let (_t, mut app) = sample();
    assert_eq!(f1(&mut app), manual(HelpTopic::Dir));
    press(&mut app, "Enter f");
    set_line(&mut app, "*.x");
    assert_eq!(f1(&mut app), manual(HelpTopic::Filter));
    assert_eq!(app.input().unwrap().1.text, "*.x");
}

#[test]
fn f1_leaves_the_prompt_open() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter c");
    let before = app.prompt().cloned();
    assert!(before.is_some());
    assert_eq!(f1(&mut app), manual(HelpTopic::Copy));
    assert_eq!(app.prompt().cloned(), before);
    assert_eq!(app.help_topic(), HelpTopic::Copy);
}

#[test]
fn shift_f1_names_program_version_and_licence() {
    let (_t, mut app) = sample();
    press(&mut app, "S-F1");
    let message = app.message().unwrap();
    for wanted in ["TZreeWin", env!("CARGO_PKG_VERSION"), "GPL-3.0-or-later"] {
        assert!(message.contains(wanted), "{message}");
    }
}

#[test]
fn dir_window_is_dir() {
    let (_t, mut app) = sample();
    assert_eq!(f1(&mut app), manual(HelpTopic::Dir));
}

#[test]
fn file_window_is_file() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter");
    assert_eq!(f1(&mut app), manual(HelpTopic::File));
}

#[test]
fn branch_showall_global() {
    for (k, topic) in [
        ("b", HelpTopic::Branch),
        ("s", HelpTopic::Showall),
        ("g", HelpTopic::Global),
    ] {
        let (_t, mut app) = sample();
        press(&mut app, k);
        assert_eq!(f1(&mut app), manual(topic), "{k}");
    }
}

#[test]
fn split_screen_is_split() {
    let (_t, mut app) = sample();
    press(&mut app, "F8");
    assert_eq!(f1(&mut app), manual(HelpTopic::Split));
}

#[test]
fn copy_and_move_prompts_differ() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter c");
    assert_eq!(f1(&mut app), manual(HelpTopic::Copy));
    press(&mut app, "Esc m");
    assert_eq!(f1(&mut app), manual(HelpTopic::Move));
}

#[test]
fn make_path_of_a_copy_is_copy() {
    let (t, mut app) = sample();
    press(&mut app, "Enter c Enter");
    set_line(&mut app, &t.path().join("new").display().to_string());
    press(&mut app, "Enter");
    assert_eq!(app.prompt().map(|p| p.kind), Some(PromptKind::MakePath));
    assert_eq!(f1(&mut app), manual(HelpTopic::Copy));
}

#[test]
fn file_exists_is_file_exists() {
    let (t, mut app) = sample();
    std::fs::write(t.path().join("dst/a.txt"), "old").unwrap();
    press(&mut app, "Enter c Enter");
    set_line(&mut app, &t.path().join("dst").display().to_string());
    press(&mut app, "Enter");
    assert_eq!(app.prompt().map(|p| p.kind), Some(PromptKind::FileExists));
    assert_eq!(f1(&mut app), manual(HelpTopic::FileExists));
}

#[test]
fn delete_confirm_is_delete() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter d");
    assert_eq!(f1(&mut app), manual(HelpTopic::Delete));
}

#[test]
fn ask_each_of_a_delete_is_delete() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter t t C-d y");
    assert_eq!(app.prompt().map(|p| p.kind), Some(PromptKind::AskEach));
    assert_eq!(f1(&mut app), manual(HelpTopic::Delete));
}

#[test]
fn directory_commands() {
    for (k, topic) in [
        ("m", HelpTopic::MakeDir),
        ("r", HelpTopic::DirRename),
        ("A-g", HelpTopic::Graft),
        ("A-m", HelpTopic::Mirror),
        ("c", HelpTopic::CompareDirs),
        ("l", HelpTopic::Log),
    ] {
        let (_t, mut app) = sample();
        press(&mut app, "Down");
        press(&mut app, k);
        assert!(app.prompt().is_some(), "{k}");
        assert_eq!(f1(&mut app), manual(topic), "{k}");
    }
}

#[test]
fn quit_is_quit() {
    let (_t, mut app) = sample();
    press(&mut app, "q");
    assert_eq!(f1(&mut app), manual(HelpTopic::Quit));
}

#[test]
fn history_list_wins_over_prompt() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter");
    for f in ["*.c", "*.h"] {
        press(&mut app, "f");
        set_line(&mut app, f);
        press(&mut app, "Enter");
    }
    press(&mut app, "f Up");
    assert!(app.history_window().is_some());
    assert_eq!(f1(&mut app), manual(HelpTopic::History));
    assert!(app.history_window().is_some());
}

#[test]
fn browse_wins_over_its_prompt() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter c Enter F2");
    assert!(app.browse().is_some());
    assert_eq!(f1(&mut app), manual(HelpTopic::Browse));
}

#[test]
fn statistics_is_statistics() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter /");
    assert!(app.statistics().is_some());
    assert_eq!(f1(&mut app), manual(HelpTopic::Statistics));
}

#[test]
fn viewer_is_viewer() {
    let (t, mut app) = sample();
    app.open_viewer(&t.path().join("a.txt"));
    assert_eq!(f1(&mut app), manual(HelpTopic::Viewer));
}

#[test]
fn running_job_is_job() {
    let (_t, mut app) = sample();
    let fx = press(&mut app, "Enter d y");
    let req = fx
        .iter()
        .find_map(|e| match e {
            Effect::StartOp(r) => Some(r.clone()),
            _ => None,
        })
        .unwrap();
    let _tree = app.take_tree_for_job(&req);
    assert!(app.is_busy());
    assert_eq!(f1(&mut app), manual(HelpTopic::Job));
}

#[test]
fn anchors_are_unique_and_prefixed() {
    let mut seen = HashSet::new();
    for t in HelpTopic::ALL {
        let a = t.anchor();
        assert!(a.starts_with("ctx-"), "{a}");
        assert!(seen.insert(a), "{a} twice");
    }
    assert_eq!(seen.len(), 44);
}

#[test]
fn selected_log_list_is_loglist() {
    let (_t, mut app) = sample();
    press(&mut app, "l");
    assert_eq!(f1(&mut app), manual(HelpTopic::Log));
    press(&mut app, "Up");
    assert!(app.log_list().is_some_and(|l| l.selected.is_some()));
    assert_eq!(f1(&mut app), manual(HelpTopic::LogList));
}

fn kind(app: &App) -> Option<PromptKind> {
    app.prompt().map(|p| p.kind)
}

fn is_source_paths(app: &App) -> bool {
    matches!(kind(app), Some(PromptKind::SourcePaths { .. }))
}

#[test]
fn graft_make_path_is_graft() {
    let (t, mut app) = sample();
    press(&mut app, "Down A-g");
    set_line(&mut app, &t.path().join("new/er").display().to_string());
    press(&mut app, "Enter");
    assert_eq!(kind(&app), Some(PromptKind::MakePath));
    assert_eq!(f1(&mut app), manual(HelpTopic::Graft));
}

#[test]
fn mirror_make_path_and_source_paths_are_mirror() {
    let (t, mut app) = sample();
    press(&mut app, "Down A-m");
    set_line(&mut app, &t.path().join("new").display().to_string());
    press(&mut app, "Enter");
    assert_eq!(kind(&app), Some(PromptKind::MakePath));
    assert_eq!(f1(&mut app), manual(HelpTopic::Mirror));
    press(&mut app, "y");
    assert!(is_source_paths(&app), "{:?}", kind(&app));
    assert_eq!(f1(&mut app), manual(HelpTopic::Mirror));
}

#[test]
fn inside_an_archive_f1_is_extract() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a.txt", "b.txt", "dst/"]);
    tzw_archive::create(
        tzw_archive::Format::Zip,
        &t.path().join("pack.zip"),
        &[(t.path().join("a.txt"), "a.txt".into())],
        &tzw_archive::NoCancel,
    )
    .unwrap();
    let mut app = app_on(t.path());
    press(&mut app, "Enter Down Down S-F5"); // a.txt b.txt pack.zip
    assert!(app.in_archive());
    assert_eq!(f1(&mut app), manual(HelpTopic::Extract));
    press(&mut app, "Enter");
    assert_eq!(f1(&mut app), manual(HelpTopic::Extract));
    // A prompt keeps its own topic.
    press(&mut app, "f");
    assert_eq!(f1(&mut app), manual(HelpTopic::Filter));
}

#[test]
fn ask_each_of_a_rename_preview_is_rename() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter C-t C-r");
    set_line(&mut app, "*.dat");
    press(&mut app, "F4 Enter");
    assert_eq!(kind(&app), Some(PromptKind::AskEach));
    assert_eq!(f1(&mut app), manual(HelpTopic::Rename));
}

#[test]
fn source_paths_and_replace_menu_of_copy_and_move() {
    for (k, topic) in [("A-c", HelpTopic::Copy), ("A-m", HelpTopic::Move)] {
        let (_t, mut app) = sample();
        let out = tempfile::tempdir().unwrap();
        press(&mut app, "Enter t");
        press(&mut app, &format!("{k} Enter"));
        set_line(&mut app, &out.path().display().to_string());
        press(&mut app, "Enter");
        assert!(is_source_paths(&app), "{k}: {:?}", kind(&app));
        assert_eq!(f1(&mut app), manual(topic), "{k}");
        press(&mut app, "Enter");
        assert_eq!(kind(&app), Some(PromptKind::ReplaceMenu), "{k}");
        assert_eq!(f1(&mut app), manual(topic), "{k}");
    }
}

#[test]
fn into_itself_of_copy_is_copy() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter c Enter Enter");
    assert_eq!(kind(&app), Some(PromptKind::IntoItself));
    assert_eq!(f1(&mut app), manual(HelpTopic::Copy));
}
