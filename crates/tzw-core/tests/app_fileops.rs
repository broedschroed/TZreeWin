// SPDX-License-Identifier: GPL-3.0-or-later

//! Copy, Move, Delete and Rename driven through the App's keys (manual 2.5,
//! 2.6, 2.7, 3.1.1 to 3.1.3, 3.3): prompts, the resulting
//! `Effect::StartOp` requests, and `App::finish_job`.

use std::fs;
use std::path::{Path, PathBuf};

use tzw_core::app::{run_request, App, Effect, OpRequest, PromptKind, RenameSpec};
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::ops::{Conflict, DestLayout, OpKind, OpPlan};
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};
use tzw_core::view::FileRef;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// `C-x` Ctrl, `A-x` Alt, `S-x` Shift, named keys or a single character.
fn key(tok: &str) -> Key {
    let mut mods = Mods::default();
    let mut rest = tok;
    loop {
        if rest.len() > 2 && rest.starts_with("C-") {
            mods.ctrl = true;
        } else if rest.len() > 2 && rest.starts_with("A-") {
            mods.alt = true;
        } else if rest.len() > 2 && rest.starts_with("S-") {
            mods.shift = true;
        } else {
            break;
        }
        rest = &rest[2..];
    }
    let code = match rest {
        "Up" => KeyCode::Up,
        "Down" => KeyCode::Down,
        "Left" => KeyCode::Left,
        "Right" => KeyCode::Right,
        "End" => KeyCode::End,
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Tab" => KeyCode::Tab,
        "Home" => KeyCode::Home,
        "Backspace" => KeyCode::Backspace,
        "Delete" => KeyCode::Delete,
        "F2" => KeyCode::F(2),
        "F3" => KeyCode::F(3),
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

/// Replaces the open input line with `text` (Ctrl-Backspace, then types).
fn set_line(app: &mut App, text: &str) -> Vec<Effect> {
    let mut fx = app.handle_key(key("C-Backspace"));
    for c in text.chars() {
        fx.extend(app.handle_key(Key::char(c)));
    }
    fx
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

/// root: a.txt b.txt c.bin, root/x: d.txt, root/dst: (empty)
/// Directory rows: root, dst, x. The App starts in the Normal File Window
/// of the root with `a.txt` highlighted.
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir_all(p.join("x")).unwrap();
    fs::create_dir_all(p.join("dst")).unwrap();
    for n in ["a.txt", "b.txt", "c.bin", "x/d.txt"] {
        fs::write(p.join(n), n).unwrap();
    }
    let mut app = App::new(logged(p));
    press(&mut app, "Enter");
    (t, app)
}

fn root_path(app: &App) -> PathBuf {
    app.tree().path(app.tree().root())
}

/// File reference of `name` in the root directory.
fn fref(app: &App, name: &str) -> FileRef {
    let root = app.tree().root();
    let idx = app
        .tree()
        .files(root)
        .iter()
        .position(|f| f.name == name)
        .unwrap_or_else(|| panic!("{name} not in the root"));
    FileRef { dir: root, idx }
}

fn dir_id(app: &App, name: &str) -> DirId {
    let root = app.tree().root();
    *app.tree()
        .children(root)
        .iter()
        .find(|d| app.tree().dir_name(**d) == name)
        .unwrap()
}

fn start_op(fx: &[Effect]) -> Option<&OpRequest> {
    fx.iter().find_map(|e| match e {
        Effect::StartOp(r) => Some(r),
        _ => None,
    })
}

fn no_start_op(fx: &[Effect]) {
    assert!(start_op(fx).is_none(), "unexpected StartOp in {fx:?}");
}

fn prompt_kind(app: &App) -> Option<PromptKind> {
    app.prompt().map(|p| p.kind)
}

fn line(app: &App) -> String {
    app.input().expect("text prompt open").1.text.clone()
}

fn label(app: &App) -> String {
    app.prompt().expect("prompt open").label()
}

fn tagged(app: &App) -> Vec<String> {
    let root = app.tree().root();
    app.tree()
        .files(root)
        .iter()
        .filter(|f| f.tagged_on(0))
        .map(|f| f.name.to_string_lossy().into_owned())
        .collect()
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn plan(
    kind: OpKind,
    items: Vec<FileRef>,
    dest: PathBuf,
    layout: DestLayout,
    c: Conflict,
) -> OpRequest {
    OpRequest::Files(OpPlan {
        kind,
        items,
        dest,
        layout,
        conflict: c,
        target_names: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// Copy / Move, single file (3.1.1)
// ---------------------------------------------------------------------------

#[test]
fn copy_opens_the_destination_prompt_with_the_current_directory() {
    let (_t, mut app) = sample();
    let fx = press(&mut app, "c Enter");
    no_start_op(&fx);
    assert_eq!(prompt_kind(&app), Some(PromptKind::OpDest));
    assert_eq!(line(&app), root_path(&app).display().to_string());
    assert!(label(&app).contains("a.txt"), "{}", label(&app));
    assert!(label(&app).starts_with("Copy"), "{}", label(&app));
}

#[test]
fn esc_at_the_destination_prompt_cancels_without_effect() {
    let (t, mut app) = sample();
    press(&mut app, "t Up");
    let fx = press(&mut app, "c Enter");
    no_start_op(&fx);
    let fx = press(&mut app, "Esc");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
    assert_eq!(tagged(&app), vec!["a.txt"]);
    assert_eq!(names_in(&t.path().join("dst")), Vec::<String>::new());
    // The next key works normally again (Esc closed only the prompt).
    assert!(matches!(app.window(), tzw_core::keys::Window::File(_)));
}

#[test]
fn copy_to_an_existing_directory_starts_the_operation() {
    let (t, mut app) = sample();
    let dst = t.path().join("dst");
    press(&mut app, "c Enter");
    set_line(&mut app, &dst.display().to_string());
    let fx = press(&mut app, "Enter");
    let a = fref(&app, "a.txt");
    assert_eq!(
        start_op(&fx),
        Some(&plan(
            OpKind::Copy,
            vec![a],
            dst.clone(),
            DestLayout::Flat,
            Conflict::Ask
        ))
    );
    assert!(app.prompt().is_none());
    // Nothing happened on disk: the session runs the request.
    assert_eq!(names_in(&dst), Vec::<String>::new());
}

#[test]
fn relative_destination_is_resolved_against_the_current_directory() {
    let (t, mut app) = sample();
    press(&mut app, "Down m Enter");
    assert!(label(&app).starts_with("Move"), "{}", label(&app));
    set_line(&mut app, "dst");
    let fx = press(&mut app, "Enter");
    let b = fref(&app, "b.txt");
    assert_eq!(
        start_op(&fx),
        Some(&plan(
            OpKind::Move,
            vec![b],
            t.path().join("dst"),
            DestLayout::Flat,
            Conflict::Ask
        ))
    );
}

#[test]
fn missing_destination_asks_to_make_the_new_path() {
    let (t, mut app) = sample();
    let new = t.path().join("new/deep");
    press(&mut app, "c Enter");
    set_line(&mut app, &new.display().to_string());
    let fx = press(&mut app, "Enter");
    no_start_op(&fx);
    assert_eq!(prompt_kind(&app), Some(PromptKind::MakePath));
    // N cancels the whole command.
    let fx = press(&mut app, "n");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
    // Y goes on.
    press(&mut app, "c Enter");
    set_line(&mut app, &new.display().to_string());
    press(&mut app, "Enter");
    let fx = press(&mut app, "y");
    let a = fref(&app, "a.txt");
    assert_eq!(
        start_op(&fx),
        Some(&plan(
            OpKind::Copy,
            vec![a],
            new.clone(),
            DestLayout::Flat,
            Conflict::Ask
        ))
    );
    assert!(
        !new.exists(),
        "the path is created by the operation, not the prompt"
    );
}

#[test]
fn existing_target_file_asks_to_replace() {
    let (t, mut app) = sample();
    let dst = t.path().join("dst");
    fs::write(dst.join("a.txt"), "old").unwrap();
    press(&mut app, "c Enter");
    set_line(&mut app, &dst.display().to_string());
    let fx = press(&mut app, "Enter");
    no_start_op(&fx);
    assert_eq!(prompt_kind(&app), Some(PromptKind::FileExists));
    let fx = press(&mut app, "n");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
    press(&mut app, "c Enter");
    set_line(&mut app, &dst.display().to_string());
    press(&mut app, "Enter");
    let fx = press(&mut app, "y");
    let a = fref(&app, "a.txt");
    assert_eq!(
        start_op(&fx),
        Some(&plan(
            OpKind::Copy,
            vec![a],
            dst,
            DestLayout::Flat,
            Conflict::Overwrite
        ))
    );
}

#[test]
fn copy_into_itself_offers_rename_seq_and_move_refuses() {
    let (t, mut app) = sample();
    let root = t.path().to_path_buf();
    press(&mut app, "c Enter");
    let fx = press(&mut app, "Enter"); // default: the current directory
    no_start_op(&fx);
    assert_eq!(prompt_kind(&app), Some(PromptKind::IntoItself));
    let fx = press(&mut app, "r");
    let a = fref(&app, "a.txt");
    assert_eq!(
        start_op(&fx),
        Some(&plan(
            OpKind::Copy,
            vec![a],
            root.clone(),
            DestLayout::Flat,
            Conflict::Rename
        ))
    );

    press(&mut app, "m Enter");
    let fx = press(&mut app, "Enter");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
    assert!(
        app.message().unwrap_or("").contains("into itself"),
        "{:?}",
        app.message()
    );
}

#[test]
fn destination_history_and_previous_destination_default() {
    let (t, mut app) = sample();
    let dst = t.path().join("dst");
    press(&mut app, "c Enter");
    set_line(&mut app, &dst.display().to_string());
    press(&mut app, "Enter");
    // The next Copy defaults to the previous destination (2.1.2).
    press(&mut app, "c Enter");
    assert_eq!(line(&app), dst.display().to_string());
    // Tab: the current directory.
    press(&mut app, "Tab");
    assert_eq!(line(&app), root_path(&app).display().to_string());
    // F3: the most recent history entry.
    press(&mut app, "F3");
    assert_eq!(line(&app), dst.display().to_string());
    press(&mut app, "Esc");
}

// ---------------------------------------------------------------------------
// Ctrl-Copy/Move (3.1.2)
// ---------------------------------------------------------------------------

#[test]
fn ctrl_copy_takes_all_tagged_files_matching_the_filter() {
    let (t, mut app) = sample();
    let dst = t.path().join("dst");
    // Tag everything, then narrow the filter: c.bin stays tagged but does
    // not match.
    press(&mut app, "C-t f");
    for c in "*.txt".chars() {
        app.handle_key(Key::char(c));
    }
    press(&mut app, "Enter");
    let fx = press(&mut app, "C-c Enter");
    no_start_op(&fx);
    assert_eq!(prompt_kind(&app), Some(PromptKind::OpDest));
    set_line(&mut app, &dst.display().to_string());
    let fx = press(&mut app, "Enter");
    no_start_op(&fx);
    assert_eq!(prompt_kind(&app), Some(PromptKind::ReplaceMenu));
    let fx = press(&mut app, "v");
    let items = vec![fref(&app, "a.txt"), fref(&app, "b.txt")];
    assert_eq!(
        start_op(&fx),
        Some(&plan(
            OpKind::Copy,
            items,
            dst,
            DestLayout::Flat,
            Conflict::Skip
        ))
    );
}

#[test]
fn replace_menu_choices() {
    let cases = [
        ("Enter", Conflict::Ask),
        ("n", Conflict::Ask),
        ("y", Conflict::Overwrite),
        ("d", Conflict::Diff),
        ("o", Conflict::Newer),
        ("v", Conflict::Skip),
        ("r", Conflict::Rename),
    ];
    for (k, want) in cases {
        let (t, mut app) = sample();
        let dst = t.path().join("dst");
        press(&mut app, "t");
        press(&mut app, "C-m Enter");
        set_line(&mut app, &dst.display().to_string());
        press(&mut app, "Enter");
        let fx = press(&mut app, k);
        let a = fref(&app, "a.txt");
        assert_eq!(
            start_op(&fx),
            Some(&plan(OpKind::Move, vec![a], dst, DestLayout::Flat, want)),
            "key {k}"
        );
    }
    // Esc cancels the whole command; other keys beep.
    let (t, mut app) = sample();
    press(&mut app, "t C-c Enter");
    set_line(&mut app, &t.path().join("dst").display().to_string());
    press(&mut app, "Enter");
    assert_eq!(press(&mut app, "z"), vec![Effect::Beep]);
    let fx = press(&mut app, "Esc");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
    assert_eq!(tagged(&app), vec!["a.txt"]);
}

#[test]
fn ctrl_commands_without_tagged_files_beep() {
    let (_t, mut app) = sample();
    for k in ["C-c", "C-m", "A-c", "A-m", "C-d", "C-Delete", "C-r"] {
        let fx = press(&mut app, k);
        assert_eq!(fx, vec![Effect::Beep], "{k}");
        assert!(app.prompt().is_none(), "{k}");
        assert!(
            app.message().unwrap_or("").contains("No tagged files"),
            "{k}"
        );
    }
}

#[test]
fn file_commands_are_not_bound_in_the_directory_window() {
    let (_t, mut app) = sample();
    press(&mut app, "Esc");
    // M, D, Del and R are the directory commands there (tests/app_dirops.rs);
    // on the root they have nothing to do with the files either.
    for k in ["d", "r", "C-c", "C-d", "C-r", "Delete"] {
        let fx = press(&mut app, k);
        no_start_op(&fx);
        assert!(app.prompt().is_none(), "{k}");
    }
    // C is Compare there (tests/app_compare.rs), not Copy.
    let fx = press(&mut app, "c Enter");
    no_start_op(&fx);
    assert_eq!(app.prompt().map(|p| p.kind), Some(PromptKind::CompareDest));
    press(&mut app, "Esc");
    press(&mut app, "m Enter");
    assert_eq!(app.prompt().map(|p| p.kind), Some(PromptKind::MakeDir));
}

// ---------------------------------------------------------------------------
// Alt-Copy/Move (3.1.3)
// ---------------------------------------------------------------------------

#[test]
fn alt_copy_asks_for_the_source_path_mode() {
    type Layout = fn(DirId) -> DestLayout;
    let cases: [(&str, Layout); 5] = [
        ("Enter", |_| DestLayout::KeepFull),
        ("f", |_| DestLayout::KeepFull),
        ("c", DestLayout::KeepCurrent),
        ("r", DestLayout::KeepRelative),
        ("p Enter", DestLayout::KeepCurrent),
    ];
    for (keys, want) in cases {
        let (_t, mut app) = sample();
        let out = tempfile::tempdir().unwrap();
        press(&mut app, "t");
        press(&mut app, "A-c Enter");
        set_line(&mut app, &out.path().display().to_string());
        let fx = press(&mut app, "Enter");
        no_start_op(&fx);
        assert_eq!(
            prompt_kind(&app).map(|k| matches!(k, PromptKind::SourcePaths { .. })),
            Some(true)
        );
        press(&mut app, keys);
        assert_eq!(prompt_kind(&app), Some(PromptKind::ReplaceMenu), "{keys}");
        let fx = press(&mut app, "Enter");
        let root = app.tree().root();
        let a = fref(&app, "a.txt");
        assert_eq!(
            start_op(&fx),
            Some(&plan(
                OpKind::Copy,
                vec![a],
                out.path().to_path_buf(),
                want(root),
                Conflict::Ask
            )),
            "{keys}"
        );
    }
}

#[test]
fn source_path_choice_p_cycles_full_current_relative() {
    let (_t, mut app) = sample();
    let out = tempfile::tempdir().unwrap();
    press(&mut app, "t A-m Enter");
    set_line(&mut app, &out.path().display().to_string());
    press(&mut app, "Enter");
    assert!(label(&app).contains("FULL"), "{}", label(&app));
    press(&mut app, "p");
    assert!(label(&app).contains("CURRENT"), "{}", label(&app));
    press(&mut app, "p");
    assert!(label(&app).contains("RELATIVE"), "{}", label(&app));
    press(&mut app, "p");
    assert!(label(&app).contains("FULL"), "{}", label(&app));
    press(&mut app, "Esc");
    assert!(app.prompt().is_none());
}

#[test]
fn alt_copy_from_showall_always_keeps_full_paths() {
    let (_t, mut app) = sample();
    let out = tempfile::tempdir().unwrap();
    press(&mut app, "Esc s");
    // Showall lists a.txt b.txt c.bin d.txt (sorted by name); tag d.txt.
    press(&mut app, "End t");
    press(&mut app, "A-c Enter");
    set_line(&mut app, &out.path().display().to_string());
    press(&mut app, "Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::ReplaceMenu));
    let fx = press(&mut app, "Enter");
    let x = dir_id(&app, "x");
    assert_eq!(
        start_op(&fx),
        Some(&plan(
            OpKind::Copy,
            vec![FileRef { dir: x, idx: 0 }],
            out.path().to_path_buf(),
            DestLayout::KeepFull,
            Conflict::Ask
        ))
    );
}

// ---------------------------------------------------------------------------
// Validation errors
// ---------------------------------------------------------------------------

#[test]
fn destination_that_is_a_file_gives_a_message_and_keeps_the_tags() {
    let (t, mut app) = sample();
    press(&mut app, "t C-c Enter");
    set_line(&mut app, &t.path().join("b.txt").display().to_string());
    let fx = press(&mut app, "Enter");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
    assert!(
        app.message().unwrap_or("").contains("not a directory"),
        "{:?}",
        app.message()
    );
    assert_eq!(tagged(&app), vec!["a.txt"]);
}

#[test]
fn structure_copy_into_the_source_branch_gives_a_message() {
    let (t, mut app) = sample();
    press(&mut app, "t A-c Enter");
    set_line(&mut app, &t.path().join("dst").display().to_string());
    press(&mut app, "Enter");
    // Checked right after the path mode, before the replace menu.
    let fx = press(&mut app, "r");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
    assert!(
        app.message().unwrap_or("").contains("inside the source"),
        "{:?}",
        app.message()
    );
    assert_eq!(tagged(&app), vec!["a.txt"]);
}

// ---------------------------------------------------------------------------
// Delete
// ---------------------------------------------------------------------------

#[test]
fn delete_needs_a_confirmation() {
    let (t, mut app) = sample();
    for k in ["d", "Delete"] {
        let fx = press(&mut app, k);
        no_start_op(&fx);
        assert_eq!(prompt_kind(&app), Some(PromptKind::DeleteConfirm), "{k}");
        assert!(label(&app).contains("a.txt"), "{}", label(&app));
        let fx = press(&mut app, "n");
        no_start_op(&fx);
        assert!(app.prompt().is_none());
        press(&mut app, k);
        let fx = press(&mut app, "Esc");
        no_start_op(&fx);
        assert!(app.prompt().is_none());
    }
    assert!(t.path().join("a.txt").exists());
    press(&mut app, "d");
    let fx = press(&mut app, "y");
    let a = fref(&app, "a.txt");
    assert_eq!(
        start_op(&fx),
        Some(&plan(
            OpKind::Delete,
            vec![a],
            PathBuf::new(),
            DestLayout::Flat,
            Conflict::Ask
        ))
    );
    assert!(
        t.path().join("a.txt").exists(),
        "deleted only by the session"
    );
}

#[test]
fn ctrl_delete_confirms_the_number_of_tagged_files() {
    let (_t, mut app) = sample();
    press(&mut app, "t t");
    for k in ["C-d", "C-Delete"] {
        press(&mut app, k);
        assert_eq!(prompt_kind(&app), Some(PromptKind::DeleteConfirm));
        assert!(label(&app).contains('2'), "{}", label(&app));
        // Other keys beep and keep the confirmation open.
        assert_eq!(press(&mut app, "x"), vec![Effect::Beep]);
        assert_eq!(prompt_kind(&app), Some(PromptKind::DeleteConfirm));
        // The questions have their own tests.
        if label(&app).contains("ask each: on") {
            press(&mut app, "F4");
        }
        let fx = press(&mut app, "y");
        let items = vec![fref(&app, "a.txt"), fref(&app, "b.txt")];
        assert_eq!(
            start_op(&fx),
            Some(&plan(
                OpKind::Delete,
                items,
                PathBuf::new(),
                DestLayout::Flat,
                Conflict::Ask
            ))
        );
    }
}

// ---------------------------------------------------------------------------
// Rename (3.3)
// ---------------------------------------------------------------------------

#[test]
fn rename_prompt_is_prefilled_and_produces_a_mask_request() {
    let (_t, mut app) = sample();
    press(&mut app, "r");
    assert_eq!(prompt_kind(&app), Some(PromptKind::Rename));
    assert_eq!(line(&app), "a.txt");
    set_line(&mut app, "z.txt");
    let fx = press(&mut app, "Enter");
    let a = fref(&app, "a.txt");
    assert_eq!(
        start_op(&fx),
        Some(&OpRequest::Rename {
            items: vec![a],
            spec: RenameSpec::Mask("z.txt".into())
        })
    );
}

#[test]
fn rename_with_unchanged_name_does_nothing() {
    let (_t, mut app) = sample();
    press(&mut app, "r");
    let fx = press(&mut app, "Enter");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
}

#[test]
fn ctrl_rename_find_and_replace() {
    let (_t, mut app) = sample();
    press(&mut app, "t t C-r");
    assert_eq!(prompt_kind(&app), Some(PromptKind::Rename));
    assert_eq!(line(&app), "");
    set_line(&mut app, "\"txt\"md\"EU");
    let fx = press(&mut app, "Enter");
    let items = vec![fref(&app, "a.txt"), fref(&app, "b.txt")];
    assert_eq!(
        start_op(&fx),
        Some(&OpRequest::Rename {
            items,
            spec: RenameSpec::FindReplace {
                find: "txt".into(),
                replace: "md".into(),
                ops: "EU".into()
            }
        })
    );
}

#[test]
fn invalid_rename_input_keeps_the_prompt_open() {
    let (_t, mut app) = sample();
    press(&mut app, "t C-r");
    for bad in ["**.txt", "\"a\"b", "a:1", ""] {
        set_line(&mut app, bad);
        let fx = press(&mut app, "Enter");
        no_start_op(&fx);
        assert!(fx.contains(&Effect::Beep), "{bad}: {fx:?}");
        assert_eq!(prompt_kind(&app), Some(PromptKind::Rename), "{bad}");
    }
    press(&mut app, "Esc");
    assert!(app.prompt().is_none());
}

#[test]
fn rename_spec_parsing_and_applying() {
    use std::ffi::OsStr;
    assert_eq!(
        RenameSpec::parse("*.bak"),
        Ok(RenameSpec::Mask("*.bak".into()))
    );
    assert_eq!(
        RenameSpec::parse("\"a\"\""),
        Ok(RenameSpec::FindReplace {
            find: "a".into(),
            replace: String::new(),
            ops: String::new()
        })
    );
    assert!(RenameSpec::parse("\"a\"b\"c\"").is_err());
    assert!(RenameSpec::parse("*1*.*").is_err());
    assert!(
        RenameSpec::parse("\"a\"b\"Q").is_err(),
        "unknown operation code"
    );
    let m = RenameSpec::Mask("*.bak".into());
    assert_eq!(m.apply(OsStr::new("x.txt")), "x.bak");
    let fr = RenameSpec::parse("\"\"\"U").unwrap();
    assert_eq!(fr.apply(OsStr::new("abc.txt")), "ABC.txt");
}

// ---------------------------------------------------------------------------
// Running a request and finishing the job
// ---------------------------------------------------------------------------

/// Runs what the key sequence produced like the session does.
fn run_job(app: &mut App, req: &OpRequest) {
    let mut tree = app.take_tree_for_job(req);
    assert!(app.is_busy());
    let report = run_request(&mut tree, req, &CancelToken::default(), &mut |_| {});
    app.finish_job(tree, &report, false);
    assert!(!app.is_busy());
}

#[test]
fn finish_job_keeps_conflicts_tagged_and_reports() {
    let (t, mut app) = sample();
    let dst = t.path().join("dst");
    fs::write(dst.join("a.txt"), "old").unwrap();
    press(&mut app, "t t C-c Enter");
    set_line(&mut app, &dst.display().to_string());
    press(&mut app, "Enter");
    let fx = press(&mut app, "n");
    let req = start_op(&fx).unwrap().clone();
    run_job(&mut app, &req);
    assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "old");
    assert_eq!(fs::read_to_string(dst.join("b.txt")).unwrap(), "b.txt");
    assert_eq!(tagged(&app), vec!["a.txt"], "the conflict stays tagged");
    let msg = app.message().unwrap_or("").to_string();
    assert!(msg.starts_with("1 copied, 1 conflict"), "{msg}");
}

#[test]
fn finish_job_after_move_refreshes_the_list_and_keeps_a_sensible_highlight() {
    let (t, mut app) = sample();
    let dst = t.path().join("dst");
    // Highlight b.txt and move it.
    press(&mut app, "Down m Enter");
    set_line(&mut app, &dst.display().to_string());
    let fx = press(&mut app, "Enter");
    let req = start_op(&fx).unwrap().clone();
    run_job(&mut app, &req);
    assert!(dst.join("b.txt").exists());
    let names: Vec<String> = app
        .visible_files()
        .iter()
        .map(|r| {
            app.tree().files(r.dir)[r.idx]
                .name
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names, vec!["a.txt", "c.bin"]);
    // The highlight moves to the file after the moved one.
    let cur = app.cursor().file.unwrap();
    assert_eq!(app.tree().files(cur.dir)[cur.idx].name, "c.bin");
    assert_eq!(app.message(), Some("1 moved"));
}

#[test]
fn finish_job_after_delete_and_failure_message() {
    let (t, mut app) = sample();
    press(&mut app, "t t C-d F4");
    let fx = press(&mut app, "y");
    let req = start_op(&fx).unwrap().clone();
    // b.txt vanishes behind the App's back: that file fails.
    fs::remove_file(t.path().join("b.txt")).unwrap();
    run_job(&mut app, &req);
    assert!(!t.path().join("a.txt").exists());
    assert_eq!(tagged(&app), vec!["b.txt"], "the failed file stays tagged");
    let msg = app.message().unwrap_or("").to_string();
    assert!(msg.starts_with("1 deleted, 1 failed"), "{msg}");
    assert!(msg.contains("b.txt"), "{msg}");
}

#[test]
fn finish_job_after_rename_highlights_the_renamed_file() {
    let (t, mut app) = sample();
    press(&mut app, "r");
    set_line(&mut app, "zz.txt");
    let fx = press(&mut app, "Enter");
    let req = start_op(&fx).unwrap().clone();
    run_job(&mut app, &req);
    assert!(t.path().join("zz.txt").exists());
    let cur = app.cursor().file.unwrap();
    assert_eq!(app.tree().files(cur.dir)[cur.idx].name, "zz.txt");
    assert_eq!(app.message(), Some("1 renamed"));
}

#[test]
fn cancelled_job_message_and_tags() {
    let (_t, mut app) = sample();
    press(&mut app, "t t C-d F4");
    let fx = press(&mut app, "y");
    let req = start_op(&fx).unwrap().clone();
    let mut tree = app.take_tree_for_job(&req);
    let cancel = CancelToken::default();
    cancel.cancel();
    let report = run_request(&mut tree, &req, &cancel, &mut |_| {});
    app.finish_job(tree, &report, true);
    assert_eq!(tagged(&app), vec!["a.txt", "b.txt"]);
    let msg = app.message().unwrap_or("").to_string();
    assert!(msg.starts_with("Aborted: 0 deleted, 2 not done"), "{msg}");
}

#[test]
fn busy_app_only_accepts_quit() {
    let (_t, mut app) = sample();
    press(&mut app, "d");
    let fx = press(&mut app, "y");
    let req = start_op(&fx).unwrap().clone();
    let tree = app.take_tree_for_job(&req);
    // The placeholder must be safe for every getter the renderer uses.
    let _ = app.stats();
    let _ = app.scope_stats();
    app.set_page_rows(10);
    for k in ["Down", "t", "c", "Enter", "Esc", "f"] {
        assert_eq!(press(&mut app, k), vec![Effect::Beep], "{k}");
        assert!(app.prompt().is_none(), "{k}");
        assert!(app.message().unwrap_or("").contains("in progress"), "{k}");
    }
    press(&mut app, "q");
    assert_eq!(prompt_kind(&app), Some(PromptKind::QuitConfirm));
    assert_eq!(press(&mut app, "n"), vec![Effect::Redraw]);
    assert!(app.is_busy());
    let report = tzw_core::ops::OpReport::default();
    app.finish_job(tree, &report, false);
    assert_eq!(app.visible_files().len(), 3);
}

// ---------------------------------------------------------------------------
// Fix round 1: stale drafts after a relog, raw destination paths, details
// ---------------------------------------------------------------------------

/// A separately logged tree of the root after `extra` was created on disk:
/// `a0.txt` sorts before `b.txt`, so b.txt's old index now names another
/// file.
fn relogged_root(t: &tempfile::TempDir, extra: &str) -> Tree {
    fs::write(t.path().join(extra), "new").unwrap();
    logged(t.path())
}

/// Graft behind the App's back (no install_log, so its draft cancelling
/// does not apply): exercises the checks in the draft itself.
fn graft_behind(app: &mut App, sub: Tree) {
    let root = app.tree().root();
    app.tree_mut().graft(root, sub);
}

fn disk_snapshot(t: &tempfile::TempDir) -> Vec<String> {
    let mut v = names_in(t.path());
    v.extend(
        names_in(&t.path().join("dst"))
            .into_iter()
            .map(|n| format!("dst/{n}")),
    );
    v
}

#[test]
fn relog_during_delete_confirmation_cancels_via_install_log() {
    let (t, mut app) = sample();
    press(&mut app, "Down d"); // b.txt
    assert_eq!(prompt_kind(&app), Some(PromptKind::DeleteConfirm));
    let sub = relogged_root(&t, "a0.txt");
    let root = app.tree().root();
    app.install_log(root, sub);
    assert!(app.prompt().is_none(), "install_log closes the op prompt");
    assert!(
        app.message().unwrap_or("").contains("operation cancelled"),
        "{:?}",
        app.message()
    );
    let before = disk_snapshot(&t);
    let fx = press(&mut app, "y");
    no_start_op(&fx);
    assert_eq!(disk_snapshot(&t), before);
}

#[test]
fn stale_draft_is_refused_at_every_consuming_step() {
    // (keys, keys after the graft, expected prompt before the graft)
    let cases: [(&str, &str); 8] = [
        ("Down d", "y"),
        ("Down C-d F4", "y"),
        ("Down r", "Enter"),
        ("Down C-r", "Enter"),
        ("Down C-m", "Enter"),       // as: -> To:
        ("Down c", "Enter"),         // as: -> To:
        ("Down C-m Enter", "Enter"), // To: (dst) -> replace menu needs check
        ("Down c Enter", "Enter"),   // To: -> single target check
    ];
    for (keys, confirm) in cases {
        let (t, mut app) = sample();
        if keys.contains("C-") {
            press(&mut app, "Down t Up"); // tag b.txt only
        }
        press(&mut app, keys);
        assert!(app.prompt().is_some(), "{keys}");
        if keys.ends_with('r') {
            set_line(&mut app, "zz.txt");
        } else if keys.ends_with("m Enter") || keys.ends_with("c Enter") {
            set_line(&mut app, &t.path().join("dst").display().to_string());
        }
        let sub = relogged_root(&t, "a0.txt");
        graft_behind(&mut app, sub);
        let before = disk_snapshot(&t);
        let fx = press(&mut app, confirm);
        no_start_op(&fx);
        assert!(app.prompt().is_none(), "{keys}");
        assert!(
            app.message().unwrap_or("").contains("operation cancelled"),
            "{keys}: {:?}",
            app.message()
        );
        assert_eq!(disk_snapshot(&t), before, "{keys}");
    }
}

#[test]
fn tag_flip_during_a_prompt_does_not_cancel() {
    let (_t, mut app) = sample();
    press(&mut app, "Down d");
    let root = app.tree().root();
    app.tree_mut().set_tag(root, 0, true);
    let fx = press(&mut app, "y");
    let b = fref(&app, "b.txt");
    assert_eq!(
        start_op(&fx),
        Some(&plan(
            OpKind::Delete,
            vec![b],
            PathBuf::new(),
            DestLayout::Flat,
            Conflict::Ask
        ))
    );
}

/// root/<0xff>: f.txt; the File Window of that directory is open.
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn non_utf8_sample() -> (tempfile::TempDir, App, PathBuf) {
    use std::os::unix::ffi::OsStrExt;
    let t = tempfile::tempdir().unwrap();
    let odd = t.path().join(std::ffi::OsStr::from_bytes(b"\xff"));
    fs::create_dir(&odd).unwrap();
    fs::create_dir(t.path().join("dst")).unwrap();
    fs::write(odd.join("f.txt"), "f").unwrap();
    fs::write(t.path().join("a.txt"), "a").unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "End Enter"); // rows: root, dst, <0xff>
    (t, app, odd)
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn unchanged_default_in_a_non_utf8_directory_targets_the_real_directory() {
    let (_t, mut app, odd) = non_utf8_sample();
    press(&mut app, "c Enter");
    let fx = press(&mut app, "Enter");
    no_start_op(&fx);
    // Copy onto itself, not "Make new path?" for a U+FFFD look-alike.
    assert_eq!(prompt_kind(&app), Some(PromptKind::IntoItself));
    let fx = press(&mut app, "r");
    match start_op(&fx) {
        Some(OpRequest::Files(p)) => assert_eq!(p.dest, odd),
        other => panic!("{other:?}"),
    }
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn edited_destination_uses_the_typed_text_and_tab_keeps_raw_paths() {
    let (t, mut app, odd) = non_utf8_sample();
    press(&mut app, "c Enter");
    // Edit away and back: the text equals the default again -> raw path.
    press(&mut app, "Right x Backspace Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::IntoItself));
    press(&mut app, "Esc");
    // A typed path is parsed.
    press(&mut app, "c Enter");
    set_line(&mut app, &t.path().join("dst").display().to_string());
    let fx = press(&mut app, "Enter");
    match start_op(&fx) {
        Some(OpRequest::Files(p)) => assert_eq!(p.dest, t.path().join("dst")),
        other => panic!("{other:?}"),
    }
    // Tab: the current directory, raw.
    press(&mut app, "c Enter Tab Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::IntoItself));
    let fx = press(&mut app, "r");
    match start_op(&fx) {
        Some(OpRequest::Files(p)) => assert_eq!(p.dest, odd),
        other => panic!("{other:?}"),
    }
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn history_keeps_the_raw_destination_in_memory() {
    let (_t, mut app, odd) = non_utf8_sample();
    press(&mut app, "c Enter Enter Esc"); // accepts the <0xff> dir as destination
                                          // Back to the root's File Window: the default is the previous
                                          // destination, which must still be the raw path.
    press(&mut app, "Esc Home Enter c Enter");
    let fx = press(&mut app, "Enter");
    match start_op(&fx) {
        Some(OpRequest::Files(p)) => assert_eq!(p.dest, odd),
        other => panic!("{other:?} / {:?}", app.prompt()),
    }
    // Same through F3 after typing something else.
    press(&mut app, "c Enter");
    set_line(&mut app, "zzz");
    press(&mut app, "F3");
    let fx = press(&mut app, "Enter");
    match start_op(&fx) {
        Some(OpRequest::Files(p)) => assert_eq!(p.dest, odd),
        other => panic!("{other:?} / {:?}", app.prompt()),
    }
}

#[test]
fn destination_text_is_not_trimmed_and_tilde_is_home() {
    let (t, mut app) = sample();
    press(&mut app, "c Enter");
    set_line(&mut app, " dst");
    press(&mut app, "Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::MakePath));
    assert!(label(&app).contains(&t.path().join(" dst").display().to_string()));
    press(&mut app, "n");
    press(&mut app, "c Enter");
    set_line(&mut app, "   ");
    assert_eq!(press(&mut app, "Enter"), vec![Effect::Beep]);
    press(&mut app, "Esc");
    if let Some(home) = std::env::var_os("HOME") {
        press(&mut app, "c Enter");
        set_line(&mut app, "~/tzw-test-surely-missing-dir");
        press(&mut app, "Enter");
        assert_eq!(prompt_kind(&app), Some(PromptKind::MakePath));
        let want = PathBuf::from(home).join("tzw-test-surely-missing-dir");
        assert!(
            label(&app).contains(&want.display().to_string()),
            "{}",
            label(&app)
        );
        press(&mut app, "n");
    }
}

#[test]
fn esc_at_make_path_and_file_exists_changes_nothing() {
    let (t, mut app) = sample();
    let dst = t.path().join("dst");
    fs::write(dst.join("a.txt"), "old").unwrap();
    let before = disk_snapshot(&t);
    press(&mut app, "c Enter");
    set_line(&mut app, &t.path().join("new").display().to_string());
    press(&mut app, "Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::MakePath));
    no_start_op(&press(&mut app, "Esc"));
    assert!(app.prompt().is_none());
    // The draft is gone: a later y is not a confirmation.
    no_start_op(&press(&mut app, "y"));
    press(&mut app, "c Enter");
    set_line(&mut app, &dst.display().to_string());
    press(&mut app, "Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::FileExists));
    no_start_op(&press(&mut app, "Esc"));
    assert!(app.prompt().is_none());
    no_start_op(&press(&mut app, "y"));
    assert_eq!(disk_snapshot(&t), before);
    assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "old");
}

#[test]
fn ctrl_delete_never_includes_filter_hidden_tagged_files() {
    // Showall: tag everything, filter *.txt -> c.bin is tagged but hidden.
    let (_t, mut app) = sample();
    press(&mut app, "Esc s C-t f");
    for c in "*.txt".chars() {
        app.handle_key(Key::char(c));
    }
    press(&mut app, "Enter C-d F4");
    let fx = press(&mut app, "y");
    match start_op(&fx) {
        Some(OpRequest::Files(p)) => {
            let names: Vec<String> = p
                .items
                .iter()
                .map(|r| {
                    app.tree().files(r.dir)[r.idx]
                        .name
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            assert_eq!(names, vec!["a.txt", "b.txt", "d.txt"]);
        }
        other => panic!("{other:?}"),
    }
    // Tags-Only mode with the same filter.
    let (_t, mut app) = sample();
    press(&mut app, "C-t f");
    for c in "*.txt".chars() {
        app.handle_key(Key::char(c));
    }
    press(&mut app, "Enter C-Enter C-d F4");
    let fx = press(&mut app, "y");
    match start_op(&fx) {
        Some(OpRequest::Files(p)) => {
            assert_eq!(p.items, vec![fref(&app, "a.txt"), fref(&app, "b.txt")]);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn rename_collision_is_reported_and_keeps_tags() {
    let (t, mut app) = sample();
    press(&mut app, "t Up C-r");
    set_line(&mut app, "b.txt");
    let fx = press(&mut app, "Enter");
    let req = start_op(&fx).unwrap().clone();
    run_job(&mut app, &req);
    assert_eq!(fs::read_to_string(t.path().join("b.txt")).unwrap(), "b.txt");
    assert!(t.path().join("a.txt").exists());
    assert_eq!(tagged(&app), vec!["a.txt"]);
    let msg = app.message().unwrap_or("").to_string();
    assert!(msg.starts_with("0 renamed, 1 conflict - exists: "), "{msg}");
}

#[test]
fn finish_job_with_a_fresh_tree_resets_a_vanished_directory() {
    let (t, mut app) = sample();
    press(&mut app, "Esc End Enter"); // File Window of x (last dir row)
    let x = dir_id(&app, "x");
    assert_eq!(app.cursor().dir, x);
    press(&mut app, "d");
    let fx = press(&mut app, "y");
    let req = start_op(&fx).unwrap().clone();
    let _old = app.take_tree_for_job(&req);
    // The tree came back as a fresh single-root tree (worker lost).
    app.finish_job(Tree::new(t.path().to_path_buf()), &Default::default(), true);
    assert_eq!(app.cursor().dir, app.tree().root());
    assert!(app.visible_files().is_empty());
    let _ = app.stats();
    let _ = app.scope_stats();
}

// ---------------------------------------------------------------------------
// Fix round 2: relative destinations resolve against the current directory
// ---------------------------------------------------------------------------

/// Opens the File Window of `x` (Directory rows: root, dst, x).
fn into_x(app: &mut App) {
    press(app, "Esc End Enter");
    assert_eq!(app.tree().dir_name(app.cursor().dir), "x");
}

/// Presses Enter on the open `To:` line and returns the MakePath label.
fn make_path_label(app: &mut App) -> String {
    press(app, "Enter");
    assert_eq!(prompt_kind(app), Some(PromptKind::MakePath));
    let l = label(app);
    press(app, "n");
    l
}

#[test]
fn same_relative_text_in_two_directories_resolves_differently() {
    let (t, mut app) = sample();
    let in_root = t.path().join("backup").display().to_string();
    let in_x = t.path().join("x/backup").display().to_string();
    // C: typed in the root, then typed again in x.
    press(&mut app, "c Enter");
    set_line(&mut app, "backup");
    assert!(make_path_label(&mut app).contains(&in_root));
    into_x(&mut app);
    press(&mut app, "c Enter");
    set_line(&mut app, "backup");
    let l = make_path_label(&mut app);
    assert!(l.contains(&in_x), "{l}");
    // The default (previous destination text) in x also means x/backup.
    press(&mut app, "c Enter");
    assert_eq!(line(&app), "backup");
    let l = make_path_label(&mut app);
    assert!(l.contains(&in_x), "{l}");
    // Tab cycle: current dir, then the previous destination.
    press(&mut app, "c Enter Tab Tab");
    assert_eq!(line(&app), "backup");
    let l = make_path_label(&mut app);
    assert!(l.contains(&in_x), "{l}");
}

#[test]
fn ctrl_move_relative_text_follows_the_current_directory() {
    let (t, mut app) = sample();
    press(&mut app, "t C-m Enter");
    set_line(&mut app, "../dst2");
    let l = make_path_label(&mut app);
    assert!(
        l.contains(&t.path().join("../dst2").display().to_string()),
        "{l}"
    );
    into_x(&mut app);
    press(&mut app, "t C-m Enter");
    set_line(&mut app, "../dst2");
    let l = make_path_label(&mut app);
    assert!(
        l.contains(&t.path().join("x/../dst2").display().to_string()),
        "{l}"
    );
}

// ---- Final review I2: non-UTF-8 names and the lossy prefill ---------------

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn rename_enter_on_an_unchanged_non_utf8_name_starts_nothing() {
    use std::os::unix::ffi::OsStrExt;
    let t = tempfile::tempdir().unwrap();
    let raw = std::ffi::OsStr::from_bytes(b"Gr\xfc\xdfe.txt");
    fs::write(t.path().join(raw), "x").unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter r");
    assert_eq!(prompt_kind(&app), Some(PromptKind::Rename));
    let fx = press(&mut app, "Enter");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
    assert_eq!(app.message(), Some("Name unchanged"));
    assert!(t.path().join(raw).exists());
}

#[test]
fn rename_enter_on_a_name_with_mask_characters_starts_nothing() {
    // The prefill of a name containing `*` or `?` would be read as a mask.
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a?b.txt"), "x").unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter r");
    let fx = press(&mut app, "Enter");
    no_start_op(&fx);
    assert_eq!(app.message(), Some("Name unchanged"));
}

#[test]
fn rename_mask_keeps_the_raw_bytes_of_a_non_utf8_name() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let name = OsStr::from_bytes(b"Gr\xfc\xdfe.dat");
    let m = RenameSpec::Mask("*.txt".into());
    assert_eq!(m.apply(name).as_bytes(), b"Gr\xfc\xdfe.txt");
    let fr = RenameSpec::parse("\"dat\"txt\"E").unwrap();
    assert_eq!(fr.apply(name).as_bytes(), b"Gr\xfc\xdfe.txt");
    let up = RenameSpec::parse("\"\"\"U").unwrap();
    assert_eq!(up.apply(name).as_bytes(), b"GR\xfc\xdfE.dat");
}

// ---------------------------------------------------------------------------
// Copy / Move ask "as:" first (optional new name or mask)
// ---------------------------------------------------------------------------

fn files_plan(fx: &[Effect]) -> &OpPlan {
    match start_op(fx).expect("a StartOp request") {
        OpRequest::Files(p) => p,
        other => panic!("{other:?}"),
    }
}

fn dst(t: &tempfile::TempDir) -> String {
    t.path().join("dst").display().to_string()
}

#[test]
fn every_copy_and_move_key_asks_as_before_to() {
    for (keys, label_start, text) in [
        ("c", "Copy a.txt as:", "a.txt"),
        ("m", "Move a.txt as:", "a.txt"),
        ("t C-c", "Copy 1 tagged file as:", "*.*"),
        ("t C-m", "Move 1 tagged file as:", "*.*"),
        ("t A-c", "Copy 1 tagged file with paths as:", "*.*"),
        ("t A-m", "Move 1 tagged file with paths as:", "*.*"),
    ] {
        let (_t, mut app) = sample();
        let fx = press(&mut app, keys);
        no_start_op(&fx);
        assert_eq!(prompt_kind(&app), Some(PromptKind::OpAs), "{keys}");
        assert_eq!(label(&app), label_start, "{keys}");
        assert_eq!(line(&app), text, "{keys}");
        // Enter goes on to the unchanged To: prompt.
        press(&mut app, "Enter");
        assert_eq!(prompt_kind(&app), Some(PromptKind::OpDest), "{keys}");
        assert!(label(&app).ends_with(" to:"), "{keys}: {}", label(&app));
    }
}

#[test]
fn copy_asks_as_before_to() {
    let (_t, mut app) = sample();
    press(&mut app, "c");
    assert_eq!(prompt_kind(&app), Some(PromptKind::OpAs));
    assert_eq!(label(&app), "Copy a.txt as:");
    assert_eq!(line(&app), "a.txt");
    press(&mut app, "Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::OpDest));
    assert_eq!(label(&app), "Copy a.txt to:");
    assert_eq!(line(&app), root_path(&app).display().to_string());
}

#[test]
fn copy_single_with_new_name_creates_it() {
    let (t, mut app) = sample();
    press(&mut app, "c");
    set_line(&mut app, "b2.txt");
    press(&mut app, "Enter");
    set_line(&mut app, &dst(&t));
    let fx = press(&mut app, "Enter");
    let p = files_plan(&fx);
    assert_eq!(p.target_names, vec![std::ffi::OsString::from("b2.txt")]);
    assert_eq!(p.kind, OpKind::Copy);
    run_job(&mut app, start_op(&fx).unwrap());
    assert_eq!(fs::read(t.path().join("dst/b2.txt")).unwrap(), b"a.txt");
    assert!(t.path().join("a.txt").exists());
}

#[test]
fn enter_with_unchanged_name_leaves_target_names_empty() {
    for (keys, then) in [("c", ""), ("t C-c", "Enter")] {
        let (t, mut app) = sample();
        press(&mut app, keys);
        press(&mut app, "Enter");
        set_line(&mut app, &dst(&t));
        let mut fx = press(&mut app, "Enter");
        fx.extend(press(&mut app, then)); // the replace menu of tagged files
        assert!(files_plan(&fx).target_names.is_empty(), "{keys}");
    }
    // An empty line is "unchanged" as well.
    let (t, mut app) = sample();
    press(&mut app, "t C-c");
    set_line(&mut app, "");
    press(&mut app, "Enter");
    set_line(&mut app, &dst(&t));
    press(&mut app, "Enter");
    let fx = press(&mut app, "Enter");
    assert!(files_plan(&fx).target_names.is_empty());
}

#[test]
fn tagged_copy_prefilled_star_dot_star() {
    let (_t, mut app) = sample();
    press(&mut app, "t t C-c");
    assert_eq!(prompt_kind(&app), Some(PromptKind::OpAs));
    assert_eq!(line(&app), "*.*");
    assert_eq!(label(&app), "Copy 2 tagged files as:");
    assert!(!app.case_edit_active());
}

#[test]
fn tagged_mask_star_dot_bak_renames_all() {
    let (t, mut app) = sample();
    press(&mut app, "t t C-c");
    set_line(&mut app, "*.bak");
    press(&mut app, "Enter");
    set_line(&mut app, &dst(&t));
    let fx = press(&mut app, "Enter");
    // The replace menu follows for tagged files.
    assert_eq!(prompt_kind(&app), Some(PromptKind::ReplaceMenu));
    no_start_op(&fx);
    let fx = press(&mut app, "Enter");
    let p = files_plan(&fx);
    assert_eq!(
        p.target_names,
        vec![
            std::ffi::OsString::from("a.bak"),
            std::ffi::OsString::from("b.bak")
        ]
    );
    run_job(&mut app, start_op(&fx).unwrap());
    assert_eq!(names_in(&t.path().join("dst")), vec!["a.bak", "b.bak"]);
}

#[test]
fn invalid_mask_beeps_and_shows_error() {
    let (_t, mut app) = sample();
    press(&mut app, "t t C-c");
    set_line(&mut app, "*x*"); // two asterisks in one section
    let fx = press(&mut app, "Enter");
    assert!(fx.contains(&Effect::Beep), "{fx:?}");
    assert_eq!(prompt_kind(&app), Some(PromptKind::OpAs));
    assert_eq!(label(&app), "Error: Invalid mask.  Copy 2 tagged files as:");
    // The command is still open and the line is kept.
    assert_eq!(line(&app), "*x*");
    set_line(&mut app, "*.*");
    press(&mut app, "Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::OpDest));
}

#[test]
fn esc_at_as_prompt_cancels_everything() {
    let (t, mut app) = sample();
    press(&mut app, "t Up");
    press(&mut app, "c");
    set_line(&mut app, "zzz");
    let fx = press(&mut app, "Esc");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
    assert_eq!(tagged(&app), vec!["a.txt"]);
    assert_eq!(names_in(&t.path().join("dst")), Vec::<String>::new());
    // No draft is left: Esc did not start the To: prompt and a new command
    // begins with the prefill again.
    press(&mut app, "c");
    assert_eq!(line(&app), "a.txt");
}

#[test]
fn f3_recalls_last_as_entry() {
    let (_t, mut app) = sample();
    press(&mut app, "c");
    set_line(&mut app, "keep.me");
    press(&mut app, "Enter Esc");
    press(&mut app, "c F3");
    assert_eq!(line(&app), "keep.me");
    // The Rename history is separate.
    press(&mut app, "Esc r F3");
    assert_ne!(line(&app), "keep.me");
}

#[test]
fn tab_changes_case_for_single_file_only() {
    let (_t, mut app) = sample();
    press(&mut app, "c");
    assert!(app.case_edit_active());
    press(&mut app, "Tab");
    assert_ne!(line(&app), "a.txt", "Tab changed the case");
    press(&mut app, "Esc");
    assert!(!app.case_edit_active());
    press(&mut app, "t t C-c Tab");
    assert_eq!(line(&app), "*.*");
    assert_eq!(prompt_kind(&app), Some(PromptKind::OpAs));
}

#[test]
fn the_to_prompt_does_not_keep_the_case_state_of_a_single_file() {
    let (_t, mut app) = sample();
    press(&mut app, "c");
    assert!(app.case_edit_active());
    press(&mut app, "Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::OpDest));
    assert!(!app.case_edit_active());
}

#[test]
fn alt_copy_mask_applies_to_file_names_only() {
    let (_t, mut app) = sample();
    let out = tempfile::tempdir().unwrap();
    press(&mut app, "Esc s");
    // Showall: a.txt b.txt c.bin d.txt (d.txt lives in x/); tag a and d.
    press(&mut app, "t End t");
    press(&mut app, "A-c");
    set_line(&mut app, "*.bak");
    press(&mut app, "Enter");
    set_line(&mut app, &out.path().display().to_string());
    press(&mut app, "Enter");
    let fx = press(&mut app, "Enter");
    let p = files_plan(&fx);
    assert_eq!(p.layout, DestLayout::KeepFull);
    assert_eq!(
        p.target_names,
        vec![
            std::ffi::OsString::from("a.bak"),
            std::ffi::OsString::from("d.bak")
        ]
    );
    // The layout still decides the directory: nothing but file names.
    assert!(p
        .target_names
        .iter()
        .all(|n| !n.to_string_lossy().contains('/')));
}

#[test]
fn duplicate_names_refused_with_message() {
    let (t, mut app) = sample();
    press(&mut app, "t t C-c");
    set_line(&mut app, "x.txt");
    press(&mut app, "Enter");
    set_line(&mut app, &dst(&t));
    let fx = press(&mut app, "Enter");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
    let msg = app.message().unwrap_or_default().to_owned();
    assert!(
        msg.starts_with("Cannot copy: two files would get the same name"),
        "{msg}"
    );
    assert_eq!(names_in(&t.path().join("dst")), Vec::<String>::new());
    assert_eq!(tagged(&app), vec!["a.txt", "b.txt"]);
}

#[test]
fn bad_target_names_are_refused_before_the_job() {
    // `.` gives an empty name, `<../>*` gives `..`: both fail the plan check.
    for mask in [".", "<../>*"] {
        let (t, mut app) = sample();
        press(&mut app, "c");
        set_line(&mut app, mask);
        press(&mut app, "Enter");
        set_line(&mut app, &dst(&t));
        let fx = press(&mut app, "Enter");
        no_start_op(&fx);
        assert!(app.prompt().is_none(), "{mask}");
        let msg = app.message().unwrap_or_default().to_owned();
        assert!(
            msg.starts_with("Cannot copy: bad target name"),
            "{mask}: {msg}"
        );
        assert_eq!(names_in(&t.path().join("dst")), Vec::<String>::new());
        assert!(t.path().join("a.txt").exists());
    }
}

#[test]
fn single_file_exists_prompt_names_new_target() {
    let (t, mut app) = sample();
    fs::write(t.path().join("dst/n.txt"), "old").unwrap();
    press(&mut app, "c");
    set_line(&mut app, "n.txt");
    press(&mut app, "Enter");
    set_line(&mut app, &dst(&t));
    press(&mut app, "Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::FileExists));
    assert!(label(&app).contains("dst/n.txt"), "{}", label(&app));
    let fx = press(&mut app, "y");
    let p = files_plan(&fx);
    assert_eq!(p.conflict, Conflict::Overwrite);
    assert_eq!(p.target_names, vec![std::ffi::OsString::from("n.txt")]);
    // Without a replace the old file under the new name stays untouched.
    let (t, mut app) = sample();
    fs::write(t.path().join("dst/a.txt"), "old").unwrap();
    press(&mut app, "c");
    set_line(&mut app, "n.txt");
    press(&mut app, "Enter");
    set_line(&mut app, &dst(&t));
    let fx = press(&mut app, "Enter");
    assert!(
        files_plan(&fx).target_names.len() == 1,
        "the old name is free"
    );
}

#[test]
fn copy_into_own_directory_under_a_new_name_goes_straight_through() {
    let (t, mut app) = sample();
    press(&mut app, "c");
    set_line(&mut app, "copy.txt");
    press(&mut app, "Enter");
    let fx = press(&mut app, "Enter"); // To: is the current directory
    let p = files_plan(&fx);
    assert_eq!(p.target_names, vec![std::ffi::OsString::from("copy.txt")]);
    run_job(&mut app, start_op(&fx).unwrap());
    assert_eq!(fs::read(t.path().join("copy.txt")).unwrap(), b"a.txt");
}

#[test]
fn move_as_new_name_same_directory_works() {
    let (t, mut app) = sample();
    press(&mut app, "m");
    set_line(&mut app, "moved.txt");
    press(&mut app, "Enter");
    let fx = press(&mut app, "Enter"); // default: the current directory
    let p = files_plan(&fx);
    assert_eq!(p.kind, OpKind::Move);
    assert_eq!(p.target_names, vec![std::ffi::OsString::from("moved.txt")]);
    run_job(&mut app, start_op(&fx).unwrap());
    assert!(!t.path().join("a.txt").exists());
    assert_eq!(fs::read(t.path().join("moved.txt")).unwrap(), b"a.txt");
}

#[test]
fn same_name_in_own_directory_still_asks_rename_seq() {
    let (_t, mut app) = sample();
    press(&mut app, "c Enter Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::IntoItself));
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn non_utf8_name_confirmed_unchanged_keeps_its_raw_name() {
    use std::os::unix::ffi::OsStrExt;
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("dst")).unwrap();
    let raw = std::ffi::OsStr::from_bytes(b"Gr\xfc\xdfe.dat");
    fs::write(t.path().join(raw), "x").unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter");
    // Rows: dst is a directory, the file is the only entry of the list.
    press(&mut app, "c");
    assert!(line(&app).contains('\u{fffd}'));
    press(&mut app, "Enter");
    set_line(&mut app, &dst_of(t.path()));
    let fx = press(&mut app, "Enter");
    assert!(files_plan(&fx).target_names.is_empty());
}

fn dst_of(root: &Path) -> String {
    root.join("dst").display().to_string()
}

#[test]
fn colon_in_a_single_name_is_typed_as_it_is() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("dst")).unwrap();
    fs::write(t.path().join("a 12:30.jpg"), "x").unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter c");
    set_line(&mut app, "a 12:31.jpg");
    press(&mut app, "Enter");
    assert_eq!(
        prompt_kind(&app),
        Some(PromptKind::OpDest),
        "{}",
        label(&app)
    );
    set_line(&mut app, &dst(&t));
    let fx = press(&mut app, "Enter");
    assert_eq!(
        files_plan(&fx).target_names,
        vec![std::ffi::OsString::from("a 12:31.jpg")]
    );
    // Tab changes the case; that text is taken as it is as well.
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter c Tab");
    let cased = line(&app);
    assert_ne!(cased, "a 12:30.jpg");
    press(&mut app, "Enter");
    assert_eq!(
        prompt_kind(&app),
        Some(PromptKind::OpDest),
        "{}",
        label(&app)
    );
    set_line(&mut app, &dst(&t));
    let fx = press(&mut app, "Enter");
    assert_eq!(
        files_plan(&fx).target_names,
        vec![std::ffi::OsString::from(cased)]
    );
}

/// root/: x/readme.txt x/d.txt x/sub/e.txt y/readme.txt; out/ (empty, beside
/// root).
/// A Branch window of the root with everything tagged; returns the app.
fn branch_fixture() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("root");
    fs::create_dir(t.path().join("out")).unwrap();
    for d in ["x/sub", "y"] {
        fs::create_dir_all(p.join(d)).unwrap();
    }
    for n in ["x/readme.txt", "x/d.txt", "x/sub/e.txt", "y/readme.txt"] {
        fs::write(p.join(n), n).unwrap();
    }
    let mut app = App::new(logged(&p));
    press(&mut app, "b C-t");
    assert_eq!(tagged_all(&app), 4);
    (t, app)
}

fn tagged_all(app: &App) -> usize {
    let t = app.tree();
    let mut stack = vec![t.root()];
    let mut n = 0;
    while let Some(d) = stack.pop() {
        n += t.files(d).iter().filter(|f| f.tagged_on(0)).count();
        stack.extend(t.children(d).iter().copied());
    }
    n
}

fn alt_copy_to_source_paths(app: &mut App, t: &tempfile::TempDir, mask: &str) {
    press(app, "A-c");
    set_line(app, mask);
    press(app, "Enter");
    set_line(app, &t.path().join("out").display().to_string());
    press(app, "Enter");
}

#[test]
fn alt_copy_mask_with_equal_names_in_two_directories_is_fine_for_full_paths() {
    let mask = "*.bak";
    {
        let (t, mut app) = branch_fixture();
        alt_copy_to_source_paths(&mut app, &t, mask);
        assert!(
            matches!(prompt_kind(&app), Some(PromptKind::SourcePaths { .. })),
            "{mask}: {:?} {:?}",
            prompt_kind(&app),
            app.message()
        );
        press(&mut app, "f");
        assert_eq!(prompt_kind(&app), Some(PromptKind::ReplaceMenu), "{mask}");
        let fx = press(&mut app, "Enter");
        let p = files_plan(&fx);
        assert_eq!(p.layout, DestLayout::KeepFull);
        assert_eq!(p.target_names.len(), 4);
    }
}

#[test]
fn alt_copy_relative_mask_keeps_the_directories_and_changes_the_names() {
    let (t, mut app) = branch_fixture();
    alt_copy_to_source_paths(&mut app, &t, "*.bak");
    press(&mut app, "r");
    let fx = press(&mut app, "Enter");
    let p = files_plan(&fx);
    assert!(matches!(p.layout, DestLayout::KeepRelative(_)));
    run_job(&mut app, start_op(&fx).unwrap());
    let out = t.path().join("out");
    assert_eq!(names_in(&out), vec!["x", "y"]);
    assert_eq!(names_in(&out.join("x")), vec!["d.bak", "readme.bak", "sub"]);
    assert_eq!(names_in(&out.join("x/sub")), vec!["e.bak"]);
    assert_eq!(names_in(&out.join("y")), vec!["readme.bak"]);
}

#[test]
fn alt_copy_current_mask_keeps_the_current_directory_and_changes_the_names() {
    let (t, mut app) = branch_fixture();
    alt_copy_to_source_paths(&mut app, &t, "*.bak");
    press(&mut app, "c");
    let fx = press(&mut app, "Enter");
    let p = files_plan(&fx);
    assert!(matches!(p.layout, DestLayout::KeepCurrent(_)));
    run_job(&mut app, start_op(&fx).unwrap());
    let out = t.path().join("out/root");
    assert_eq!(names_in(&out.join("x")), vec!["d.bak", "readme.bak", "sub"]);
    assert_eq!(names_in(&out.join("x/sub")), vec!["e.bak"]);
    assert_eq!(names_in(&out.join("y")), vec!["readme.bak"]);
}

#[test]
fn alt_copy_fixed_name_is_refused_when_two_files_of_one_directory_clash() {
    // x/ holds three tagged files: a fixed name clashes under every layout.
    let (t, mut app) = branch_fixture();
    alt_copy_to_source_paths(&mut app, &t, "same.txt");
    let fx = press(&mut app, "f");
    no_start_op(&fx);
    assert!(app.prompt().is_none(), "{:?}", prompt_kind(&app));
    let msg = app.message().unwrap_or_default().to_owned();
    assert!(
        msg.starts_with("Cannot copy: two files would get the same name"),
        "{msg}"
    );
    assert_eq!(names_in(&t.path().join("out")), Vec::<String>::new());
}

#[test]
fn star_dot_star_keeps_a_name_that_ends_with_a_dot() {
    // The mask `*.*` would turn `a.` into `a`: it means "unchanged".
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("dst")).unwrap();
    fs::write(t.path().join("a."), "x").unwrap();
    fs::write(t.path().join("b.txt"), "x").unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter t t C-c Enter");
    set_line(&mut app, &dst(&t));
    press(&mut app, "Enter");
    let fx = press(&mut app, "Enter");
    assert!(files_plan(&fx).target_names.is_empty());
}

#[test]
fn names_are_kept_complete_when_only_some_change() {
    let (t, mut app) = sample();
    // a.txt keeps its name under `*.txt`, c.bin becomes c.txt.
    press(&mut app, "t Down Down t C-c");
    set_line(&mut app, "*.txt");
    press(&mut app, "Enter");
    set_line(&mut app, &dst(&t));
    press(&mut app, "Enter");
    let fx = press(&mut app, "Enter");
    assert_eq!(
        files_plan(&fx).target_names,
        vec![
            std::ffi::OsString::from("a.txt"),
            std::ffi::OsString::from("c.txt")
        ]
    );
}

#[test]
fn rename_seq_of_the_replace_menu_keeps_the_target_names() {
    let (t, mut app) = sample();
    press(&mut app, "t t C-c");
    set_line(&mut app, "*.bak");
    press(&mut app, "Enter");
    set_line(&mut app, &dst(&t));
    press(&mut app, "Enter");
    let fx = press(&mut app, "r");
    let p = files_plan(&fx);
    assert_eq!(p.conflict, Conflict::Rename);
    assert_eq!(p.target_names.len(), 2);
}

#[test]
fn esc_at_as_leaves_no_draft_behind() {
    let (t, mut app) = sample();
    press(&mut app, "c Esc");
    // A draft that survived would be cancelled by a relog.
    let sub = relogged_root(&t, "a0.txt");
    let root = app.tree().root();
    app.install_log(root, sub);
    assert!(app.take_notice().is_none());
    assert!(app.prompt().is_none());
    assert!(
        !app.message().unwrap_or("").contains("operation cancelled"),
        "{:?}",
        app.message()
    );
    // And a new command starts clean.
    press(&mut app, "c");
    assert_eq!(prompt_kind(&app), Some(PromptKind::OpAs));
}

#[test]
fn a_hard_link_under_the_new_name_names_the_target() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.txt"), "x").unwrap();
    fs::hard_link(t.path().join("a.txt"), t.path().join("link.txt")).unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter c");
    set_line(&mut app, "link.txt");
    press(&mut app, "Enter Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::IntoItself));
    assert!(label(&app).contains("link.txt"), "{}", label(&app));
    assert!(!label(&app).contains("a.txt"), "{}", label(&app));
    press(&mut app, "Esc m");
    set_line(&mut app, "link.txt");
    press(&mut app, "Enter Enter");
    let msg = app.message().unwrap_or_default().to_owned();
    assert!(msg.contains("link.txt") && !msg.contains("a.txt"), "{msg}");
}

// ---------------------------------------------------------------------------
// The prefill of "as:" is selected: typing replaces it
// ---------------------------------------------------------------------------

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        app.handle_key(Key::char(c));
    }
}

#[test]
fn every_copy_and_move_key_opens_as_with_the_text_selected() {
    for keys in ["c", "m", "t C-c", "t C-m", "t A-c", "t A-m"] {
        let (_t, mut app) = sample();
        press(&mut app, keys);
        assert_eq!(prompt_kind(&app), Some(PromptKind::OpAs), "{keys}");
        assert!(app.prompt_selected(), "{keys}");
        // The To: prompt is selected as well.
        press(&mut app, "Enter");
        assert!(app.prompt_selected(), "{keys}");
    }
}

#[test]
fn typing_replaces_the_selected_name_of_a_single_file() {
    let (t, mut app) = sample();
    press(&mut app, "c");
    type_text(&mut app, "new.txt");
    assert_eq!(line(&app), "new.txt");
    assert!(!app.prompt_selected());
    press(&mut app, "Enter");
    set_line(&mut app, &dst(&t));
    let fx = press(&mut app, "Enter");
    assert_eq!(
        files_plan(&fx).target_names,
        vec![std::ffi::OsString::from("new.txt")]
    );
}

#[test]
fn typing_replaces_the_selected_mask_of_tagged_files() {
    let (_t, mut app) = sample();
    press(&mut app, "t t C-c");
    type_text(&mut app, "*.bak");
    assert_eq!(line(&app), "*.bak");
    press(&mut app, "Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::OpDest));
}

#[test]
fn backspace_and_delete_clear_the_selected_text() {
    for k in ["Backspace", "Delete"] {
        let (_t, mut app) = sample();
        press(&mut app, "c");
        press(&mut app, k);
        assert_eq!(line(&app), "", "{k}");
        assert!(!app.prompt_selected(), "{k}");
        type_text(&mut app, "q");
        assert_eq!(line(&app), "q", "{k}");
    }
    let (_t, mut app) = sample();
    press(&mut app, "c C-Backspace");
    assert_eq!(line(&app), "");
    assert!(!app.prompt_selected());
}

#[test]
fn moving_the_cursor_ends_the_selection_and_keeps_the_text() {
    for (k, typed, want) in [
        ("Left", "X", "a.txXt"),
        ("Home", "X", "Xa.txt"),
        ("End", "X", "a.txtX"),
        ("Right", "X", "a.txtX"),
    ] {
        let (_t, mut app) = sample();
        press(&mut app, "c");
        press(&mut app, k);
        assert!(!app.prompt_selected(), "{k}");
        assert_eq!(line(&app), "a.txt", "{k}");
        type_text(&mut app, typed);
        assert_eq!(line(&app), want, "{k}");
    }
}

#[test]
fn enter_with_the_selection_untouched_keeps_the_name() {
    let (t, mut app) = sample();
    press(&mut app, "c Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::OpDest));
    set_line(&mut app, &dst(&t));
    let fx = press(&mut app, "Enter");
    assert!(files_plan(&fx).target_names.is_empty());
}

#[test]
fn tab_keeps_the_text_selected_and_typing_still_replaces_it() {
    let (_t, mut app) = sample();
    press(&mut app, "c Tab");
    assert_ne!(line(&app), "a.txt");
    assert!(app.prompt_selected());
    type_text(&mut app, "z");
    assert_eq!(line(&app), "z");
}

#[test]
fn f3_recall_selects_the_recalled_text() {
    let (_t, mut app) = sample();
    press(&mut app, "c");
    type_text(&mut app, "last.txt");
    press(&mut app, "Enter Esc c");
    type_text(&mut app, "tmp");
    assert!(!app.prompt_selected());
    press(&mut app, "F3");
    assert_eq!(line(&app), "last.txt");
    assert!(app.prompt_selected());
    type_text(&mut app, "n");
    assert_eq!(line(&app), "n");
}

#[test]
fn taking_an_entry_of_the_history_window_selects_it() {
    let (_t, mut app) = sample();
    press(&mut app, "c");
    type_text(&mut app, "last.txt");
    press(&mut app, "Enter Esc c Up Enter");
    assert_eq!(line(&app), "last.txt");
    assert!(app.prompt_selected());
}

#[test]
fn a_rejected_mask_keeps_the_selection_state_as_it_was() {
    let (_t, mut app) = sample();
    press(&mut app, "t t C-c");
    type_text(&mut app, "*x*");
    press(&mut app, "Enter");
    assert!(label(&app).starts_with("Error"), "{}", label(&app));
    assert!(!app.prompt_selected());
    assert_eq!(line(&app), "*x*");
    // Selected and untouched stays selected; Esc ends everything.
    press(&mut app, "Esc");
    assert!(app.prompt().is_none());
}

#[test]
fn plus_in_the_history_window_ends_the_selection_of_as() {
    let (_t, mut app) = sample();
    press(&mut app, "c");
    type_text(&mut app, "*.bak");
    press(&mut app, "Enter Esc c Up +");
    assert_eq!(line(&app), "a.txt*.bak");
    press(&mut app, "Esc");
    assert!(!app.prompt_selected());
    type_text(&mut app, "z");
    assert_eq!(line(&app), "a.txt*.bakz");
}

#[test]
fn taking_a_history_entry_does_not_select_other_prompts() {
    // The filter line (and the others) keep appending.
    let (_t, mut app) = sample();
    press(&mut app, "f");
    set_line(&mut app, "*.txt");
    press(&mut app, "Enter f Up Enter");
    assert_eq!(line(&app), "*.txt");
    assert!(!app.prompt_selected());
    type_text(&mut app, "Q");
    assert_eq!(line(&app), "*.txtQ");
}

// Alt copy/move into the source branch with new names

fn alt_to(app: &mut App, mask: &str, dest: &Path) {
    press(app, "A-c");
    set_line(app, mask);
    press(app, "Enter");
    set_line(app, &dest.display().to_string());
    press(app, "Enter");
}

#[test]
fn alt_copy_with_a_mask_into_a_subdirectory_of_the_branch_is_allowed() {
    let (t, mut app) = branch_fixture();
    let dest = t.path().join("root/y");
    alt_to(&mut app, "*.bak", &dest);
    press(&mut app, "r");
    assert!(app.message().is_none(), "{:?}", app.message());
    assert_eq!(prompt_kind(&app), Some(PromptKind::ReplaceMenu));
    let fx = press(&mut app, "Enter");
    assert_eq!(files_plan(&fx).target_names.len(), 4);
    run_job(&mut app, start_op(&fx).unwrap());
    assert_eq!(
        fs::read(dest.join("x/readme.bak")).unwrap(),
        b"x/readme.txt"
    );
    assert_eq!(fs::read(dest.join("x/sub/e.bak")).unwrap(), b"x/sub/e.txt");
    assert_eq!(
        fs::read(dest.join("y/readme.bak")).unwrap(),
        b"y/readme.txt"
    );
    assert!(t.path().join("root/x/readme.txt").exists());
}

#[test]
fn alt_copy_with_a_mask_into_the_same_directory_is_allowed() {
    let (t, mut app) = branch_fixture();
    let root = t.path().join("root");
    alt_to(&mut app, "*.bak", &root);
    press(&mut app, "r");
    assert!(app.message().is_none(), "{:?}", app.message());
    let fx = press(&mut app, "Enter");
    run_job(&mut app, start_op(&fx).unwrap());
    assert_eq!(
        fs::read(root.join("x/readme.bak")).unwrap(),
        b"x/readme.txt"
    );
    assert_eq!(
        fs::read(root.join("y/readme.bak")).unwrap(),
        b"y/readme.txt"
    );
    assert!(root.join("x/readme.txt").exists());
}

#[test]
fn alt_copy_into_the_source_without_new_names_is_still_refused() {
    let (t, mut app) = branch_fixture();
    alt_to(&mut app, "*.*", &t.path().join("root/y"));
    let fx = press(&mut app, "r");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
    assert_eq!(
        app.message(),
        Some("Cannot copy: destination is inside the source")
    );
}

#[test]
fn alt_copy_whose_target_is_its_own_source_says_so() {
    let (t, mut app) = branch_fixture();
    // x/q.bak keeps its name under `*.bak` and lands on itself.
    fs::write(t.path().join("root/x/q.bak"), "q").unwrap();
    let mut app2 = App::new(logged(&t.path().join("root")));
    std::mem::swap(&mut app, &mut app2);
    press(&mut app, "b C-t");
    alt_to(&mut app, "*.bak", &t.path().join("root"));
    let fx = press(&mut app, "r");
    no_start_op(&fx);
    assert!(app.prompt().is_none());
    let msg = app.message().unwrap_or_default().to_owned();
    assert!(
        msg.starts_with("Cannot copy: ") && msg.ends_with("x/q.bak is its own target"),
        "{msg}"
    );
    assert!(!t.path().join("root/x/readme.bak").exists());
}

#[test]
fn alt_move_with_a_mask_into_a_subdirectory_of_the_branch_works() {
    let (t, mut app) = branch_fixture();
    let dest = t.path().join("root/y");
    press(&mut app, "A-m");
    set_line(&mut app, "*.bak");
    press(&mut app, "Enter");
    set_line(&mut app, &dest.display().to_string());
    press(&mut app, "Enter");
    press(&mut app, "r");
    let fx = press(&mut app, "Enter");
    run_job(&mut app, start_op(&fx).unwrap());
    assert!(!t.path().join("root/x/readme.txt").exists());
    assert_eq!(
        fs::read(dest.join("x/readme.bak")).unwrap(),
        b"x/readme.txt"
    );
    assert_eq!(
        fs::read(dest.join("y/readme.bak")).unwrap(),
        b"y/readme.txt"
    );
}

// ---------------------------------------------------------------------------
// R, Ctrl-R and To: select their prefill as well
// ---------------------------------------------------------------------------

#[test]
fn typing_replaces_the_selected_name_in_the_rename_prompt() {
    let (_t, mut app) = sample();
    press(&mut app, "r");
    assert_eq!(prompt_kind(&app), Some(PromptKind::Rename));
    assert!(app.prompt_selected());
    type_text(&mut app, "neu.txt");
    assert_eq!(line(&app), "neu.txt");
    assert!(!app.prompt_selected());
}

#[test]
fn rename_selection_keys_work_like_in_as() {
    let (_t, mut app) = sample();
    press(&mut app, "r Backspace");
    assert_eq!((line(&app).as_str(), app.prompt_selected()), ("", false));
    let (_t, mut app) = sample();
    press(&mut app, "r Left");
    assert!(!app.prompt_selected());
    type_text(&mut app, "X");
    assert_eq!(line(&app), "a.txXt");
    // Tab (case) and F4 (preview) keep the selection.
    let (_t, mut app) = sample();
    press(&mut app, "r Tab");
    assert!(app.prompt_selected());
    press(&mut app, "F4");
    assert!(app.prompt_selected());
    type_text(&mut app, "z");
    assert_eq!(line(&app), "z");
}

#[test]
fn rename_with_the_selection_untouched_is_unchanged() {
    let (_t, mut app) = sample();
    let fx = press(&mut app, "r Enter");
    no_start_op(&fx);
    assert_eq!(app.message(), Some("Name unchanged"));
}

#[test]
fn recalling_a_rename_entry_selects_it_and_a_tagged_prefill_is_empty() {
    let (_t, mut app) = sample();
    press(&mut app, "r");
    type_text(&mut app, "q.txt");
    press(&mut app, "Enter");
    // Ctrl-R: nothing to select in the empty line; F3 recalls and selects.
    press(&mut app, "t t C-r");
    assert!(!app.prompt_selected());
    assert_eq!(line(&app), "");
    press(&mut app, "F3");
    assert_eq!(line(&app), "q.txt");
    assert!(app.prompt_selected());
    type_text(&mut app, "*.bak");
    assert_eq!(line(&app), "*.bak");
}

#[test]
fn typing_replaces_the_selected_directory_at_to() {
    for keys in [
        "c Enter",
        "m Enter",
        "t C-c Enter",
        "t A-c Enter",
        "t A-m Enter",
    ] {
        let (t, mut app) = sample();
        press(&mut app, keys);
        assert_eq!(prompt_kind(&app), Some(PromptKind::OpDest), "{keys}");
        assert!(app.prompt_selected(), "{keys}");
        type_text(&mut app, "dst");
        assert_eq!(line(&app), "dst", "{keys}");
        assert!(!app.prompt_selected(), "{keys}");
        let _ = &t;
    }
    let (t, mut app) = sample();
    press(&mut app, "c Enter");
    type_text(&mut app, "dst");
    let fx = press(&mut app, "Enter");
    assert_eq!(files_plan(&fx).dest, t.path().join("dst"));
}

#[test]
fn to_keeps_the_default_when_enter_comes_first_and_clears_on_backspace() {
    let (t, mut app) = sample();
    press(&mut app, "c Enter");
    let fx = press(&mut app, "Enter");
    assert_eq!(prompt_kind(&app), Some(PromptKind::IntoItself), "{fx:?}");
    let (_t, mut app) = sample();
    press(&mut app, "c Enter Backspace");
    assert_eq!((line(&app).as_str(), app.prompt_selected()), ("", false));
    let (t2, mut app) = sample();
    press(&mut app, "c Enter Left");
    assert!(!app.prompt_selected());
    type_text(&mut app, "X");
    let want = {
        let s = t2.path().display().to_string();
        format!("{}X{}", &s[..s.len() - 1], &s[s.len() - 1..])
    };
    assert_eq!(line(&app), want);
    let _ = t;
}

#[test]
fn tab_at_to_replaces_the_line_and_keeps_it_selected() {
    let (_t, mut app) = sample();
    press(&mut app, "c Enter Tab");
    assert!(app.prompt_selected());
    type_text(&mut app, "dst");
    assert_eq!(line(&app), "dst");
    // After typing, Tab replaces the line again and selects the new text.
    press(&mut app, "Esc c Enter");
    type_text(&mut app, "zz");
    assert!(!app.prompt_selected());
    press(&mut app, "Tab");
    assert!(app.prompt_selected());
    assert_ne!(line(&app), "zz");
}

#[test]
fn f3_and_the_history_window_at_to_select_the_recalled_directory() {
    let (t, mut app) = sample();
    press(&mut app, "c Enter");
    set_line(&mut app, &dst(&t));
    press(&mut app, "Enter");
    for keys in ["c Enter F3", "c Enter Up Enter"] {
        press(&mut app, keys);
        assert_eq!(line(&app), dst(&t), "{keys}");
        assert!(app.prompt_selected(), "{keys}");
        type_text(&mut app, "x");
        assert_eq!(line(&app), "x", "{keys}");
        // Typed over, a recall replaces the line and selects it again.
        press(&mut app, "F3");
        assert_eq!(line(&app), dst(&t), "{keys}");
        assert!(app.prompt_selected(), "{keys}");
        press(&mut app, "Esc");
    }
}

#[test]
fn a_directory_picked_in_the_browse_window_is_selected_at_to() {
    let (_t, mut app) = sample();
    press(&mut app, "c Enter Backspace F2 Enter");
    assert!(app.browse().is_none());
    assert!(app.prompt_selected());
    type_text(&mut app, "y");
    assert_eq!(line(&app), "y");
}

#[test]
fn other_text_prompts_are_not_selected() {
    let (_t, mut app) = sample();
    for keys in ["f", "Esc C-s"] {
        press(&mut app, keys);
        assert!(!app.prompt_selected(), "{keys}");
    }
}

#[test]
fn the_directory_rename_line_is_selected_too() {
    let (_t, mut app) = sample();
    press(&mut app, "Esc Down r"); // the directory window, row dst
    assert_eq!(prompt_kind(&app), Some(PromptKind::DirRename));
    assert_eq!(line(&app), "dst");
    assert!(app.prompt_selected());
    type_text(&mut app, "neu");
    assert_eq!(line(&app), "neu");
    assert!(!app.prompt_selected());
    press(&mut app, "Esc r Left");
    assert!(!app.prompt_selected());
    type_text(&mut app, "Z");
    assert_eq!(line(&app), "dsZt");
    // Backspace clears; Tab (case) and a recalled entry keep/select.
    press(&mut app, "Esc r Backspace");
    assert_eq!((line(&app).as_str(), app.prompt_selected()), ("", false));
    press(&mut app, "Esc r Tab");
    assert!(app.prompt_selected());
    press(&mut app, "Esc r");
    type_text(&mut app, "keep");
    press(&mut app, "Enter");
    press(&mut app, "r");
    type_text(&mut app, "qq");
    press(&mut app, "F3");
    assert_eq!(line(&app), "keep");
    assert!(app.prompt_selected());
}

#[test]
fn other_directory_lines_stay_unselected() {
    let (_t, mut app) = sample();
    press(&mut app, "Esc Down m"); // Make directory
    assert_eq!(prompt_kind(&app), Some(PromptKind::MakeDir));
    assert!(!app.prompt_selected());
}

#[test]
fn control_and_alt_keys_end_the_selection_without_replacing_the_text() {
    for (k, want) in [
        ("C-x", "a.txt"),
        ("A-x", "a.txt"),
        ("C-Delete", "a.txt"),   // kills to the end: the cursor is there
        ("A-Backspace", "a.tx"), // the line editor takes it as Backspace
    ] {
        let (_t, mut app) = sample();
        press(&mut app, "c");
        press(&mut app, k);
        assert!(!app.prompt_selected(), "{k}");
        assert_eq!(line(&app), want, "{k}");
    }
}

#[test]
fn the_history_window_selects_the_taken_entry_at_as_and_to() {
    let (t, mut app) = sample();
    press(&mut app, "c");
    type_text(&mut app, "h.txt");
    press(&mut app, "Enter");
    set_line(&mut app, &dst(&t));
    press(&mut app, "Enter"); // StartOp; both histories have an entry now
    press(&mut app, "c Left Up Enter");
    assert_eq!(line(&app), "h.txt");
    assert!(app.prompt_selected());
    press(&mut app, "Enter Left Up Enter");
    assert_eq!(line(&app), dst(&t));
    assert!(app.prompt_selected());
}

#[test]
fn graft_mirror_and_compare_lines_are_not_selected() {
    let (t, mut app) = sample();
    // A Copy fills the shared destination history (Graft, Mirror, Compare).
    press(&mut app, "c Enter");
    set_line(&mut app, &dst(&t));
    press(&mut app, "Enter");
    press(&mut app, "Esc Down"); // the directory window, row dst
    for (keys, kind) in [
        ("A-g", "graft"),
        ("A-m", "mirror"),
        ("c", "compare"),
        ("A-c", "compare tagged"),
    ] {
        press(&mut app, keys);
        assert!(app.input().is_some(), "{kind}: no text prompt");
        assert!(!app.prompt_selected(), "{kind}");
        // Typing appends to whatever the line holds.
        press(&mut app, "End");
        let before = line(&app);
        type_text(&mut app, "Z");
        assert_eq!(line(&app), format!("{before}Z"), "{kind}");
        // A directory taken from the Browse Window is not selected either.
        press(&mut app, "F2 Enter");
        assert!(app.browse().is_none(), "{kind}");
        assert!(app.input().is_some(), "{kind}");
        assert!(!app.prompt_selected(), "{kind}: after the Browse Window");
        press(&mut app, "Esc");
    }
}

#[test]
fn plus_in_the_history_window_ends_the_selection_at_rename_dir_rename_and_to() {
    let (t, mut app) = sample();
    // Fill the histories: rename (shared by R and directory R) and To:.
    press(&mut app, "r");
    type_text(&mut app, "q.txt");
    press(&mut app, "Enter c Enter");
    set_line(&mut app, &dst(&t));
    press(&mut app, "Enter");
    for (keys, kind) in [
        ("r Up", "rename"),
        ("c Enter Up", "to"),
        ("Esc Down r Up", "dir rename"),
    ] {
        press(&mut app, keys);
        assert!(app.history_window().is_some(), "{kind}");
        let before = line(&app);
        press(&mut app, "+");
        assert_ne!(line(&app), before, "{kind}: the entry was appended");
        press(&mut app, "Esc");
        assert!(!app.prompt_selected(), "{kind}");
        let joined = line(&app);
        type_text(&mut app, "Z");
        assert_eq!(line(&app), format!("{joined}Z"), "{kind}");
        press(&mut app, "Esc");
    }
}
