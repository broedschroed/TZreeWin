// SPDX-License-Identifier: GPL-3.0-or-later

//! Open and Edit (manual 2.2, 2.5, 2.6, 2.7): the keys ask the front end to
//! launch a program.

use std::fs;
use std::path::{Path, PathBuf};

use tzw_core::app::{App, Effect, LaunchKind, LaunchRequest, PromptKind};
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};

/// root: f1..f7.txt and the directory d.
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    for i in 1..=7 {
        fs::write(t.path().join(format!("f{i}.txt")), "x").unwrap();
    }
    fs::create_dir(t.path().join("d")).unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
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
    (t, App::new(tree))
}

fn key(app: &mut App, code: KeyCode) -> Vec<Effect> {
    app.handle_key(Key::plain(code))
}

fn ch(app: &mut App, c: char) -> Vec<Effect> {
    app.handle_key(Key::char(c))
}

fn with(app: &mut App, c: char, ctrl: bool, alt: bool) -> Vec<Effect> {
    let mods = Mods {
        ctrl,
        alt,
        shift: false,
    };
    app.handle_key(Key::new(KeyCode::Char(c), mods))
}

fn launch(fx: &[Effect]) -> Option<LaunchRequest> {
    fx.iter().find_map(|e| match e {
        Effect::Launch(r) => Some(r.clone()),
        _ => None,
    })
}

fn req(kind: LaunchKind, root: &Path, names: &[&str]) -> LaunchRequest {
    LaunchRequest {
        kind,
        files: names.iter().map(|n| root.join(n)).collect(),
    }
}

fn prompt(app: &App) -> Option<PromptKind> {
    app.prompt().map(|p| p.kind)
}

#[test]
fn o_and_e_act_on_the_highlighted_file() {
    let (t, mut app) = sample();
    key(&mut app, KeyCode::Enter);
    let p = t.path();
    let open = launch(&ch(&mut app, 'o')).unwrap();
    assert_eq!(open, req(LaunchKind::Open, p, &["f1.txt"]));
    let alt_open = launch(&with(&mut app, 'o', false, true)).unwrap();
    assert_eq!(alt_open, open);
    let edit = launch(&ch(&mut app, 'e')).unwrap();
    assert_eq!(edit, req(LaunchKind::Edit, p, &["f1.txt"]));
    let alt_edit = launch(&with(&mut app, 'e', false, true)).unwrap();
    assert_eq!(alt_edit, req(LaunchKind::AltEdit, p, &["f1.txt"]));
}

#[test]
fn ctrl_takes_the_tagged_files_and_asks_above_five() {
    let (t, mut app) = sample();
    key(&mut app, KeyCode::Enter);
    assert_eq!(with(&mut app, 'o', true, false), [Effect::Beep]);
    ch(&mut app, 't');
    ch(&mut app, 't');
    let two = launch(&with(&mut app, 'e', true, false)).unwrap();
    assert_eq!(two, req(LaunchKind::Edit, t.path(), &["f1.txt", "f2.txt"]));
    for _ in 0..4 {
        ch(&mut app, 't');
    }
    assert_eq!(launch(&with(&mut app, 'o', true, false)), None);
    assert!(app.prompt().unwrap().label().contains("6 tagged files"));
    assert_eq!(launch(&ch(&mut app, 'n')), None);
    assert_eq!(prompt(&app), None);
    with(&mut app, 'o', true, false);
    let six = launch(&ch(&mut app, 'y')).unwrap();
    assert_eq!(six.kind, LaunchKind::Open);
    assert_eq!(six.files.len(), 6);
}

#[test]
fn e_in_the_directory_window_asks_for_a_name() {
    let (t, mut app) = sample();
    assert_eq!(launch(&ch(&mut app, 'e')), None);
    assert_eq!(prompt(&app), Some(PromptKind::EditName { alt: false }));
    for c in "new.txt".chars() {
        ch(&mut app, c);
    }
    let r = launch(&key(&mut app, KeyCode::Enter)).unwrap();
    assert_eq!(r, req(LaunchKind::Edit, t.path(), &["new.txt"]));

    with(&mut app, 'e', false, true);
    ch(&mut app, 'd'); // a directory cannot be edited
    assert_eq!(launch(&key(&mut app, KeyCode::Enter)), None);
    key(&mut app, KeyCode::Esc);
    assert_eq!(prompt(&app), None);
}

#[test]
fn open_with_takes_a_command_and_remembers_it() {
    let (t, mut app) = sample();
    let file = t.path().join("f1.txt");
    app.ask_open_with(vec![file.clone()]);
    assert_eq!(prompt(&app), Some(PromptKind::OpenWith));
    assert!(app.prompt().unwrap().label().contains("f1.txt"));
    for c in "less".chars() {
        ch(&mut app, c);
    }
    let r = launch(&key(&mut app, KeyCode::Enter)).unwrap();
    assert_eq!(r.kind, LaunchKind::With("less".into()));
    assert_eq!(r.files, [file]);
    assert_eq!(app.histories().open_with.entries(), ["less"]);
}

#[test]
fn launched_files_are_reread_keeping_their_tags() {
    let (t, mut app) = sample();
    key(&mut app, KeyCode::Enter);
    ch(&mut app, 't');
    fs::write(t.path().join("f1.txt"), "longer").unwrap();
    fs::write(t.path().join("new.txt"), "n").unwrap();
    fs::remove_file(t.path().join("f2.txt")).unwrap();
    let paths: Vec<PathBuf> = ["f1.txt", "f2.txt", "new.txt"]
        .iter()
        .map(|n| t.path().join(n))
        .collect();
    assert!(app.refresh_paths(&paths));
    let root = app.tree().root();
    let files = app.tree().files(root);
    let names: Vec<_> = files.iter().map(|f| f.name.to_str().unwrap()).collect();
    assert_eq!(files[0].size, 6);
    assert!(app.tree().is_tagged(&files[0]));
    assert!(names.contains(&"new.txt") && !names.contains(&"f2.txt"));
    assert_eq!(app.visible_files().len(), 7);
    assert!(
        !app.refresh_paths(&paths),
        "nothing changed the second time"
    );
}

#[test]
fn o_in_the_directory_window_opens_the_directory_in_the_file_manager() {
    let (t, mut app) = sample();
    let want = launch(&ch(&mut app, 'o')).unwrap();
    assert_eq!(want.kind, LaunchKind::Open);
    assert_eq!(want.files, vec![t.path().to_path_buf()]);
    assert_eq!(launch(&with(&mut app, 'o', false, true)), Some(want));
}
