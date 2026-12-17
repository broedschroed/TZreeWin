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
fn a_program_runs_only_after_y() {
    let (t, mut app) = sample();
    let file = t.path().join("f1.txt");
    for answer in [KeyCode::Char('n'), KeyCode::Char('N'), KeyCode::Esc] {
        app.ask_run(vec![file.clone()], Vec::new());
        assert_eq!(prompt(&app), Some(PromptKind::RunConfirm));
        assert_eq!(app.prompt().unwrap().label(), "Run f1.txt?  Yes  No");
        assert_eq!(launch(&key(&mut app, answer)), None, "{answer:?}");
        assert_eq!(prompt(&app), None);
    }
    app.ask_run(vec![file.clone()], Vec::new());
    // Any other key leaves the question open.
    for other in [KeyCode::Char('x'), KeyCode::Enter, KeyCode::Char(' ')] {
        assert_eq!(key(&mut app, other), [Effect::Beep]);
        assert_eq!(prompt(&app), Some(PromptKind::RunConfirm));
    }
    assert_eq!(app.help_topic(), tzw_core::app::HelpTopic::Open);
    let r = launch(&ch(&mut app, 'Y')).unwrap();
    assert_eq!(r.kind, LaunchKind::RunPrograms);
    assert_eq!(r.files, [file]);
    assert_eq!(prompt(&app), None);
}

#[test]
fn several_programs_are_one_question_with_their_count() {
    let (t, mut app) = sample();
    let files: Vec<PathBuf> = ["f1.txt", "f2.txt"].map(|n| t.path().join(n)).to_vec();
    app.ask_run(files.clone(), Vec::new());
    assert_eq!(app.prompt().unwrap().label(), "Run 2 programs?  Yes  No");
    let r = launch(&ch(&mut app, 'y')).unwrap();
    assert_eq!(
        r,
        req(LaunchKind::RunPrograms, t.path(), &["f1.txt", "f2.txt"])
    );
}

#[test]
fn files_without_an_application_are_asked_for_after_the_run_question() {
    let (t, mut app) = sample();
    let program = t.path().join("f1.txt");
    let unknown = t.path().join("f2.txt");
    for answer in ['n', 'y'] {
        app.ask_run(vec![program.clone()], vec![unknown.clone()]);
        ch(&mut app, answer);
        assert_eq!(prompt(&app), Some(PromptKind::OpenWith), "{answer}");
        assert!(app.prompt().unwrap().label().contains("f2.txt"));
        key(&mut app, KeyCode::Esc);
    }
}

#[test]
fn more_files_without_an_application_join_the_open_with_question() {
    let (t, mut app) = sample();
    let [a, b] = ["f1.txt", "f2.txt"].map(|n| t.path().join(n));
    app.ask_open_with(vec![a.clone()]);
    ch(&mut app, 'l');
    app.ask_open_with(vec![b.clone(), a.clone()]);
    let p = app.prompt().unwrap();
    assert_eq!(p.label(), "Open 2 files with:");
    assert_eq!(p.line.text, "l");
    let r = launch(&key(&mut app, KeyCode::Enter)).unwrap();
    assert_eq!(r.files, [a, b]);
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

// -- J, Ctrl-J, Alt-J: compare two files ---------------------------------------------

/// root: a.txt, a.txt.bak, c.txt and sub/ with a.txt, b.txt.
fn compare_sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    for n in ["a.txt", "a.txt.bak", "c.txt"] {
        fs::write(t.path().join(n), n).unwrap();
    }
    fs::create_dir(t.path().join("sub")).unwrap();
    for n in ["a.txt", "b.txt"] {
        fs::write(t.path().join("sub").join(n), n).unwrap();
    }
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

/// Split Screen: the other side lists sub with b.txt highlighted, this side
/// the root with a.txt highlighted.
fn split_on_sub(app: &mut App) {
    key(app, KeyCode::F(8));
    key(app, KeyCode::Tab);
    key(app, KeyCode::Down);
    key(app, KeyCode::Enter);
    key(app, KeyCode::Down);
    key(app, KeyCode::Tab);
    key(app, KeyCode::Enter);
    assert!(app.is_split());
}

fn line(app: &App) -> String {
    app.prompt().unwrap().line.text.clone()
}

fn shift_tab(app: &mut App) -> Vec<Effect> {
    let mods = Mods {
        shift: true,
        ..Mods::default()
    };
    app.handle_key(Key::new(KeyCode::Tab, mods))
}

fn type_text(app: &mut App, text: &str) {
    let mods = Mods {
        ctrl: true,
        ..Mods::default()
    };
    app.handle_key(Key::new(KeyCode::Backspace, mods));
    for c in text.chars() {
        ch(app, c);
    }
}

fn compare(alt: bool, files: Vec<PathBuf>) -> LaunchRequest {
    LaunchRequest {
        kind: LaunchKind::Compare { alt },
        files,
    }
}

#[test]
fn j_asks_with_the_default_from_the_other_side() {
    let (t, mut app) = compare_sample();
    let p = t.path();
    split_on_sub(&mut app);
    assert_eq!(launch(&ch(&mut app, 'j')), None);
    assert_eq!(prompt(&app), Some(PromptKind::CompareFiles { alt: false }));
    assert_eq!(app.prompt().unwrap().label(), "Compare with:");
    let other = p.join("sub/a.txt");
    assert_eq!(line(&app), other.to_str().unwrap());
    let r = launch(&key(&mut app, KeyCode::Enter)).unwrap();
    assert_eq!(r, compare(false, vec![p.join("a.txt"), other.clone()]));
    assert_eq!(
        app.histories().compare_files.entries(),
        [other.to_str().unwrap()]
    );

    // Without Split Screen: <Name>.bak; a relative name means the current
    // directory.
    let (t, mut app) = compare_sample();
    let p = t.path();
    key(&mut app, KeyCode::Enter);
    ch(&mut app, 'j');
    assert_eq!(line(&app), "a.txt.bak");
    type_text(&mut app, "c.txt");
    let r = launch(&key(&mut app, KeyCode::Enter)).unwrap();
    assert_eq!(r, compare(false, vec![p.join("a.txt"), p.join("c.txt")]));
    // No .bak: an empty line.
    key(&mut app, KeyCode::Down);
    ch(&mut app, 'j');
    assert_eq!(line(&app), "");
    key(&mut app, KeyCode::Esc);
    assert_eq!(prompt(&app), None);
}

#[test]
fn tab_cycles_the_candidates_and_shift_tab_reverses() {
    let (t, mut app) = compare_sample();
    let p = t.path();
    split_on_sub(&mut app);
    // Tag c.txt (the third file), back to a.txt.
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    ch(&mut app, 't');
    key(&mut app, KeyCode::Home);
    ch(&mut app, 'j');
    let path = |n: &str| p.join(n).to_str().unwrap().to_string();
    let default = path("sub/a.txt");
    assert_eq!(line(&app), default);
    // The other side's highlighted file, <Name>.bak, (the same name in the
    // other side's directory is the default), the one tagged file.
    let ring = [
        path("sub/b.txt"),
        "a.txt.bak".into(),
        "c.txt".into(),
        default,
    ];
    for want in &ring {
        key(&mut app, KeyCode::Tab);
        assert_eq!(&line(&app), want);
    }
    shift_tab(&mut app);
    assert_eq!(line(&app), "c.txt");
    shift_tab(&mut app);
    shift_tab(&mut app);
    shift_tab(&mut app);
    assert_eq!(line(&app), path("sub/a.txt"));
    // A typed line: Tab starts from the default again.
    type_text(&mut app, "x");
    key(&mut app, KeyCode::Tab);
    assert_eq!(line(&app), path("sub/b.txt"));
}

#[test]
fn candidates_that_do_not_exist_are_skipped() {
    let (t, mut app) = compare_sample();
    let p = t.path();
    fs::remove_file(p.join("a.txt.bak")).unwrap();
    fs::remove_file(p.join("sub/a.txt")).unwrap();
    split_on_sub(&mut app);
    ch(&mut app, 'j');
    // Neither the same name on the other side nor a .bak: empty.
    assert_eq!(line(&app), "");
    key(&mut app, KeyCode::Tab);
    assert_eq!(line(&app), p.join("sub/b.txt").to_str().unwrap());
    key(&mut app, KeyCode::Tab);
    assert_eq!(line(&app), "");

    // Nothing to offer at all: Tab beeps.
    let (_t, mut app) = compare_sample();
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    ch(&mut app, 'j');
    assert_eq!(key(&mut app, KeyCode::Tab), [Effect::Beep]);
    assert_eq!(line(&app), "");
}

#[test]
fn ctrl_j_takes_two_tagged_files_or_one_tagged_plus_the_highlighted() {
    let (t, mut app) = compare_sample();
    let p = t.path();
    key(&mut app, KeyCode::Enter);
    ch(&mut app, 't'); // a.txt, the highlight moves on to a.txt.bak
    let r = launch(&with(&mut app, 'j', true, false)).unwrap();
    assert_eq!(
        r,
        compare(false, vec![p.join("a.txt.bak"), p.join("a.txt")])
    );
    ch(&mut app, 't'); // a.txt.bak
    let r = launch(&with(&mut app, 'j', true, false)).unwrap();
    assert_eq!(
        r,
        compare(false, vec![p.join("a.txt"), p.join("a.txt.bak")])
    );
    assert_eq!(prompt(&app), None);
}

#[test]
fn ctrl_j_with_no_second_file_beeps() {
    let (_t, mut app) = compare_sample();
    key(&mut app, KeyCode::Enter);
    assert_eq!(with(&mut app, 'j', true, false), [Effect::Beep]);
    assert!(app.message().is_some());
    // The one tagged file is the highlighted one.
    ch(&mut app, 't');
    key(&mut app, KeyCode::Up);
    assert_eq!(with(&mut app, 'j', true, false), [Effect::Beep]);
    // Three tagged files.
    ch(&mut app, 't');
    ch(&mut app, 't');
    ch(&mut app, 't');
    assert_eq!(with(&mut app, 'j', true, false), [Effect::Beep]);
}

#[test]
fn the_same_file_twice_is_refused() {
    let (t, mut app) = compare_sample();
    let p = t.path();
    // A second name of a.txt.
    fs::hard_link(p.join("a.txt"), p.join("link.txt")).unwrap();
    key(&mut app, KeyCode::Enter);
    for name in ["a.txt", "./a.txt", "link.txt"] {
        ch(&mut app, 'j');
        type_text(&mut app, name);
        assert_eq!(key(&mut app, KeyCode::Enter), [Effect::Beep], "{name}");
        assert_eq!(app.message(), Some("Same file"));
        assert_eq!(prompt(&app), Some(PromptKind::CompareFiles { alt: false }));
        key(&mut app, KeyCode::Esc);
    }
}

#[test]
fn a_directory_is_refused() {
    let (_t, mut app) = compare_sample();
    key(&mut app, KeyCode::Enter);
    ch(&mut app, 'j');
    type_text(&mut app, "sub");
    assert_eq!(key(&mut app, KeyCode::Enter), [Effect::Beep]);
    assert!(app.message().unwrap().contains("directory"));
    // A name that is not there.
    type_text(&mut app, "missing.txt");
    assert_eq!(key(&mut app, KeyCode::Enter), [Effect::Beep]);
    assert!(app.message().unwrap().contains("missing.txt"));
    // Nor is the empty line taken.
    type_text(&mut app, "");
    assert_eq!(key(&mut app, KeyCode::Enter), [Effect::Beep]);
    assert!(app.histories().compare_files.entries().is_empty());
}

#[test]
fn alt_j_uses_the_alt_request() {
    let (t, mut app) = compare_sample();
    let p = t.path();
    key(&mut app, KeyCode::Enter);
    with(&mut app, 'j', false, true);
    assert_eq!(prompt(&app), Some(PromptKind::CompareFiles { alt: true }));
    assert!(app.prompt().unwrap().label().starts_with("Compare with"));
    let r = launch(&key(&mut app, KeyCode::Enter)).unwrap();
    assert_eq!(r, compare(true, vec![p.join("a.txt"), p.join("a.txt.bak")]));
}

#[test]
fn a_missing_local_name_shows_the_error() {
    let (_t, mut app) = compare_sample();
    key(&mut app, KeyCode::Enter);
    ch(&mut app, 'j');
    type_text(&mut app, "missing.txt");
    assert_eq!(key(&mut app, KeyCode::Enter), [Effect::Beep]);
    let msg = app.message().unwrap().to_string();
    assert!(msg.starts_with("Cannot read "), "{msg}");
    assert!(msg.contains("missing.txt"), "{msg}");
    assert!(msg.contains("No such file"), "{msg}");
    // An address of another computer.
    type_text(&mut app, "smb://server/share/a.txt");
    assert_eq!(key(&mut app, KeyCode::Enter), [Effect::Beep]);
    let msg = app.message().unwrap().to_string();
    assert!(msg.starts_with("Not a file on this computer: "), "{msg}");
}
