// SPDX-License-Identifier: GPL-3.0-or-later

//! Split Screen (manual 1.8) driven through the App's keys: F8 splits and
//! unsplits, Tab switches sides, each side keeps its own window state and
//! tags, Copy/Move propose the opposite side's directory (1.8, 2.1.2), and
//! relogs or finished jobs leave both sides valid.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use tzw_core::app::{run_request, App, Effect, OpRequest, PromptKind, Side};
use tzw_core::keys::{Key, KeyCode, Mods, Window};
use tzw_core::ops::{OpKind, OpReport};
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};
use tzw_core::view::{FileRef, SortKey, WindowKind};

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
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Tab" => KeyCode::Tab,
        "Backspace" => KeyCode::Backspace,
        "F8" => KeyCode::F(8),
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

fn set_line(app: &mut App, text: &str) {
    app.handle_key(key("C-Backspace"));
    for c in text.chars() {
        app.handle_key(Key::char(c));
    }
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
/// Directory rows: root, dst, x. The App starts in the Directory Window.
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir_all(p.join("x")).unwrap();
    fs::create_dir_all(p.join("dst")).unwrap();
    for n in ["a.txt", "b.txt", "c.bin", "x/d.txt"] {
        fs::write(p.join(n), n).unwrap();
    }
    let app = App::new(logged(p));
    (t, app)
}

fn dir_id(app: &App, name: &str) -> DirId {
    let root = app.tree().root();
    *app.tree()
        .children(root)
        .iter()
        .find(|d| app.tree().dir_name(**d) == name)
        .unwrap()
}

fn fref(app: &App, dir: DirId, name: &str) -> FileRef {
    let idx = app
        .tree()
        .files(dir)
        .iter()
        .position(|f| f.name == name)
        .unwrap();
    FileRef { dir, idx }
}

fn is_tagged(app: &App, r: FileRef) -> bool {
    app.tree().is_tagged(&app.tree().files(r.dir)[r.idx])
}

fn current_name(app: &App) -> String {
    let r = app.cursor().file.expect("a highlighted file");
    app.tree().files(r.dir)[r.idx]
        .name
        .to_string_lossy()
        .into_owned()
}

fn line(app: &App) -> String {
    app.input().expect("text prompt open").1.text.clone()
}

fn start_op(fx: &[Effect]) -> Option<&OpRequest> {
    fx.iter().find_map(|e| match e {
        Effect::StartOp(r) => Some(r),
        _ => None,
    })
}

fn run_job(app: &mut App, req: &OpRequest) {
    let mut tree = app.take_tree_for_job(req);
    let report = run_request(&mut tree, req, &CancelToken::default(), &mut |_| {});
    app.finish_job(tree, &report, false);
}

/// Every reference of both panes is in range and both directories are
/// attached.
fn assert_valid(app: &App) {
    let tree = app.tree();
    let mut panes = vec![app.pane()];
    panes.extend(app.inactive_pane());
    for p in panes {
        assert!((p.dir.0 as usize) < tree.dir_count());
        assert!(tree.is_attached(p.dir), "pane dir detached");
        for r in &p.files {
            assert!(r.idx < tree.files(r.dir).len(), "stale file reference");
        }
        assert!(p.files.is_empty() || p.file_row < p.files.len());
    }
}

// ---------------------------------------------------------------------------
// F8, Tab, Ctrl-Tab
// ---------------------------------------------------------------------------

#[test]
fn f8_splits_and_the_right_side_starts_as_a_copy() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter Down");
    assert!(!app.is_split());
    assert!(app.inactive_pane().is_none());
    let fx = press(&mut app, "F8");
    assert_eq!(fx, vec![Effect::Redraw]);
    assert!(app.is_split());
    // The highlight stays on the left (original) side.
    assert_eq!(app.active_side(), Side::Left);
    let other = app.inactive_pane().unwrap();
    assert_eq!(other.window, Window::File(WindowKind::Normal));
    assert_eq!(other.dir, app.pane().dir);
    assert_eq!(other.file_row, 1);
    assert_eq!(other.files, app.pane().files);
}

#[test]
fn tab_switches_sides_and_each_side_keeps_its_own_state() {
    let (_t, mut app) = sample();
    press(&mut app, "F8");
    // Left: Directory Window on dst. Right: Normal File Window of root.
    press(&mut app, "Down");
    let dst = dir_id(&app, "dst");
    assert_eq!(app.pane().dir, dst);
    press(&mut app, "Tab");
    assert_eq!(app.active_side(), Side::Right);
    assert_eq!(app.pane().dir, app.tree().root());
    assert_eq!(*app.window(), Window::Dir);
    press(&mut app, "Enter Down");
    press(&mut app, "f");
    set_line(&mut app, "*.txt");
    press(&mut app, "Enter");
    assert_eq!(app.visible_files().len(), 2);
    // Back to the left: its directory, window and filter are unchanged.
    press(&mut app, "Tab");
    assert_eq!(app.active_side(), Side::Left);
    assert_eq!(app.pane().dir, dst);
    assert_eq!(*app.window(), Window::Dir);
    assert!(app.filter().is_default());
    let other = app.inactive_pane().unwrap();
    assert_eq!(other.window, Window::File(WindowKind::Normal));
    assert_eq!(other.filter_text, "*.txt");
    assert_eq!(other.file_row, 1);
    // And again to the right: the file window with its highlight.
    press(&mut app, "Tab");
    assert_eq!(*app.window(), Window::File(WindowKind::Normal));
    assert_eq!(current_name(&app), "b.txt");
}

#[test]
fn tab_outside_split_mode_keeps_its_directory_meaning() {
    let (_t, mut app) = sample();
    press(&mut app, "Down");
    let dst = dir_id(&app, "dst");
    let x = dir_id(&app, "x");
    assert_eq!(app.pane().dir, dst);
    press(&mut app, "Tab");
    assert_eq!(app.pane().dir, x);
    // In a file window Tab does nothing when the screen is not split.
    press(&mut app, "Enter");
    let fx = press(&mut app, "Tab");
    assert!(fx.is_empty());
    assert_eq!(app.pane().dir, x);
}

#[test]
fn ctrl_tab_and_shift_tab_move_at_the_same_level_in_split_mode() {
    let (_t, mut app) = sample();
    press(&mut app, "F8 Down");
    let dst = dir_id(&app, "dst");
    let x = dir_id(&app, "x");
    press(&mut app, "C-Tab");
    assert_eq!(app.pane().dir, x);
    assert_eq!(app.active_side(), Side::Left);
    press(&mut app, "S-Tab");
    assert_eq!(app.pane().dir, dst);
    press(&mut app, "C-Tab C-S-Tab");
    assert_eq!(app.pane().dir, dst);
    assert_eq!(app.active_side(), Side::Left);
}

#[test]
fn f8_unsplits_keeping_the_active_side() {
    let (_t, mut app) = sample();
    press(&mut app, "F8 Tab Enter Down Down");
    assert_eq!(current_name(&app), "c.bin");
    let fx = press(&mut app, "F8");
    assert_eq!(fx, vec![Effect::Redraw]);
    assert!(!app.is_split());
    assert!(app.inactive_pane().is_none());
    assert_eq!(app.active_side(), Side::Left);
    assert_eq!(*app.window(), Window::File(WindowKind::Normal));
    assert_eq!(current_name(&app), "c.bin");
    // Splitting again copies this state to the right.
    press(&mut app, "F8");
    assert_eq!(app.inactive_pane().unwrap().file_row, 2);
}

#[test]
fn sort_order_is_common_to_both_sides() {
    // Manual 1.8: the sort order is common while the Alt-Sort F8 setting
    // is 'Same' (its default).
    let (_t, mut app) = sample();
    press(&mut app, "Enter F8 A-s s");
    assert_eq!(app.pane().sort.key, SortKey::Size);
    press(&mut app, "Tab");
    assert_eq!(app.pane().sort.key, SortKey::Size);
}

// ---------------------------------------------------------------------------
// Tags (separate per side, 1.8)
// ---------------------------------------------------------------------------

#[test]
fn tags_are_copied_at_split_and_then_kept_per_side() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter t"); // a.txt tagged before the split
    let root = app.tree().root();
    let a = fref(&app, root, "a.txt");
    let b = fref(&app, root, "b.txt");
    press(&mut app, "F8");
    assert!(app.inactive_tagged(a));
    assert!(!app.inactive_tagged(b));
    // Tag b.txt on the left only (the highlight is on b.txt now).
    press(&mut app, "t");
    assert!(is_tagged(&app, b));
    assert!(!app.inactive_tagged(b), "the right side keeps its own tags");
    press(&mut app, "Tab");
    assert!(is_tagged(&app, a));
    assert!(!is_tagged(&app, b));
    assert!(app.inactive_tagged(b));
    // Untag a.txt on the right: the left keeps it.
    press(&mut app, "Enter u");
    assert!(!is_tagged(&app, a));
    press(&mut app, "Tab");
    assert!(is_tagged(&app, a));
    assert!(is_tagged(&app, b));
}

#[test]
fn unsplit_loses_the_tags_unique_to_the_opposite_side() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter F8 t Tab");
    let root = app.tree().root();
    let a = fref(&app, root, "a.txt");
    assert!(!is_tagged(&app, a));
    press(&mut app, "F8");
    assert!(!is_tagged(&app, a));
    press(&mut app, "F8 Tab");
    assert!(!is_tagged(&app, a));
}

#[test]
fn tags_only_count_of_the_inactive_side() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter t t F8 Tab");
    assert_eq!(app.inactive_listed_tagged(), 2);
    press(&mut app, "C-u");
    assert_eq!(app.inactive_listed_tagged(), 2);
    press(&mut app, "Tab");
    assert_eq!(app.inactive_listed_tagged(), 0);
}

// ---------------------------------------------------------------------------
// Copy / Move destination (1.8, 2.1.2)
// ---------------------------------------------------------------------------

#[test]
fn copy_proposes_the_opposite_sides_directory() {
    let (t, mut app) = sample();
    press(&mut app, "F8 Down"); // left: dst
    press(&mut app, "Tab Enter c Enter");
    assert_eq!(app.prompt().unwrap().kind, PromptKind::OpDest);
    assert_eq!(line(&app), t.path().join("dst").display().to_string());
    press(&mut app, "Esc");
    // Also with a previous destination ("always" in split mode), and for
    // the Ctrl and Alt forms and Move.
    press(&mut app, "c Enter");
    set_line(&mut app, &t.path().join("x").display().to_string());
    press(&mut app, "Enter");
    assert!(app.prompt().is_none());
    let dst = t.path().join("dst").display().to_string();
    for seq in ["c", "m", "t C-c", "C-m", "A-c", "A-m"] {
        press(&mut app, &format!("{seq} Enter"));
        assert_eq!(line(&app), dst, "{seq}");
        press(&mut app, "Esc");
    }
}

#[test]
fn copy_from_the_left_proposes_the_right_side() {
    let (t, mut app) = sample();
    press(&mut app, "F8 Tab Down Down Tab"); // right: x
    assert_eq!(app.active_side(), Side::Left);
    press(&mut app, "Enter c Enter");
    assert_eq!(line(&app), t.path().join("x").display().to_string());
}

#[test]
fn opposite_branch_window_proposes_the_directory_of_its_current_file() {
    let (t, mut app) = sample();
    // Right side: Showall window, highlight on x/d.txt (sorted by name:
    // a.txt b.txt c.bin d.txt).
    press(&mut app, "F8 Tab s Down Down Down");
    assert_eq!(current_name(&app), "d.txt");
    press(&mut app, "Tab Enter c Enter");
    assert_eq!(line(&app), t.path().join("x").display().to_string());
    // Tab cycle: current directory, opposite current directory (root, the
    // Showall window's directory, already listed), ..., default.
    press(&mut app, "Tab");
    assert_eq!(line(&app), t.path().display().to_string());
}

#[test]
fn copy_to_the_opposite_side_runs_and_refreshes_both_sides() {
    let (t, _) = sample();
    // Left: Normal File Window of dst, listing nothing (only a filter change
    // leaves a window like that). Right: root files.
    fs::write(t.path().join("dst/z.tmp"), "z").unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "F8 Down Enter f");
    set_line(&mut app, "b*.*");
    press(&mut app, "Enter Tab Enter Down");
    assert_eq!(current_name(&app), "b.txt");
    let fx = press(&mut app, "m Enter");
    assert!(start_op(&fx).is_none());
    let fx = press(&mut app, "Enter");
    let req = start_op(&fx).expect("StartOp").clone();
    match &req {
        OpRequest::Files(plan) => {
            assert_eq!(plan.kind, OpKind::Move);
            assert_eq!(plan.dest, t.path().join("dst"));
        }
        other => panic!("{other:?}"),
    }
    run_job(&mut app, &req);
    assert!(t.path().join("dst/b.txt").exists());
    assert_valid(&app);
    // The right side lost b.txt and keeps a sensible highlight.
    assert_eq!(app.visible_files().len(), 2);
    assert_eq!(current_name(&app), "c.bin");
    // The left side shows the moved file once it is active.
    let other = app.inactive_pane().unwrap();
    assert_eq!(other.files.len(), 1);
    press(&mut app, "Tab");
    assert_eq!(current_name(&app), "b.txt");
    assert_valid(&app);
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn non_utf8_opposite_directory_keeps_its_raw_path() {
    let (t, mut app) = sample();
    let raw = OsStr::from_bytes(b"n\xffu");
    fs::create_dir(t.path().join(raw)).unwrap();
    let mut app2 = App::new(logged(t.path()));
    std::mem::swap(&mut app, &mut app2);
    // Rows: root, dst, n?u, x.
    press(&mut app, "F8 Down Down");
    assert_eq!(app.tree().dir_name(app.pane().dir), raw);
    press(&mut app, "Tab Enter");
    let fx = press(&mut app, "c Enter Enter");
    let req = start_op(&fx).expect("StartOp");
    match req {
        OpRequest::Files(plan) => assert_eq!(plan.dest, t.path().join(raw)),
        other => panic!("{other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Modal prompts, busy state, relogs
// ---------------------------------------------------------------------------

#[test]
fn tab_in_an_open_prompt_does_not_switch_sides() {
    let (t, mut app) = sample();
    press(&mut app, "Enter F8 c Enter");
    let before = line(&app);
    press(&mut app, "Tab");
    assert_eq!(app.active_side(), Side::Left);
    assert_eq!(app.prompt().unwrap().kind, PromptKind::OpDest);
    // Tab cycles the destination prompt instead (first: the current dir).
    assert_eq!(line(&app), t.path().display().to_string());
    assert_eq!(before, t.path().display().to_string());
    press(&mut app, "Esc");
    // A one-key menu is modal too.
    press(&mut app, "A-s Tab");
    assert_eq!(app.active_side(), Side::Left);
    press(&mut app, "Esc Tab");
    assert_eq!(app.active_side(), Side::Right);
}

#[test]
fn tab_while_busy_does_not_switch_sides() {
    let (t, mut app) = sample();
    press(&mut app, "Enter F8 c Enter");
    set_line(&mut app, &t.path().join("dst").display().to_string());
    let fx = press(&mut app, "Enter");
    let req = start_op(&fx).unwrap().clone();
    let tree = app.take_tree_for_job(&req);
    let fx = press(&mut app, "Tab");
    assert_eq!(fx, vec![Effect::Beep]);
    assert_eq!(app.active_side(), Side::Left);
    let fx = press(&mut app, "F8");
    assert_eq!(fx, vec![Effect::Beep]);
    assert!(app.is_split());
    app.finish_job(tree, &OpReport::default(), false);
    assert_valid(&app);
}

#[test]
fn relog_with_a_vanished_directory_in_the_inactive_side() {
    let (t, mut app) = sample();
    // Left: Normal File Window of x. Right active, on root.
    press(&mut app, "F8 Down Down Enter Tab");
    let x = dir_id(&app, "x");
    assert_eq!(app.inactive_pane().unwrap().dir, x);
    fs::remove_dir_all(t.path().join("x")).unwrap();
    let root = app.tree().root();
    app.install_log(root, logged(t.path()));
    assert_valid(&app);
    assert_eq!(app.inactive_pane().unwrap().dir, root);
    press(&mut app, "Tab");
    assert_eq!(app.pane().dir, root);
    assert_valid(&app);
}

#[test]
fn relog_drops_the_inactive_sides_tags_in_the_branch() {
    let (t, mut app) = sample();
    press(&mut app, "Enter t F8 Tab");
    let root = app.tree().root();
    let a = fref(&app, root, "a.txt");
    assert!(app.inactive_tagged(a));
    app.install_log(root, logged(t.path()));
    // Relogging replaces the file lists, which drops tags (on both sides).
    let a = fref(&app, root, "a.txt");
    assert!(!app.inactive_tagged(a));
    press(&mut app, "Tab");
    assert!(!is_tagged(&app, a));
}

#[test]
fn finish_job_with_a_fresh_tree_leaves_both_sides_valid() {
    let (t, mut app) = sample();
    press(&mut app, "F8 Down Down Enter Tab Enter c Enter");
    set_line(&mut app, &t.path().join("dst").display().to_string());
    let fx = press(&mut app, "Enter");
    let req = start_op(&fx).unwrap().clone();
    let _lost = app.take_tree_for_job(&req);
    // The worker's tree was lost: only the root exists.
    app.finish_job(
        Tree::new(PathBuf::from(t.path())),
        &OpReport::default(),
        false,
    );
    assert_valid(&app);
    press(&mut app, "Tab");
    assert_valid(&app);
    press(&mut app, "Down Up Tab F8");
    assert_valid(&app);
}

#[test]
fn view_and_ops_still_work_on_the_active_side() {
    let (t, mut app) = sample();
    press(&mut app, "F8 Tab Enter Down");
    let fx = press(&mut app, "v");
    assert_eq!(fx, vec![Effect::OpenViewer(t.path().join("b.txt"))]);
    let fx = press(&mut app, "d y");
    let req = start_op(&fx).expect("delete request").clone();
    run_job(&mut app, &req);
    assert!(!t.path().join("b.txt").exists());
    assert_valid(&app);
    // The left side still lists only valid files.
    press(&mut app, "Tab");
    assert_valid(&app);
}

// ---------------------------------------------------------------------------
// Key table and tag sets
// ---------------------------------------------------------------------------

#[test]
fn key_table_split_bindings() {
    use tzw_core::keys::{Command, KeyMap};
    let km = KeyMap::default();
    let f = Window::File(WindowKind::Branch);
    for w in [Window::Dir, f] {
        assert_eq!(km.lookup(&w, key("F8")), Some(Command::Split));
        assert_eq!(
            km.lookup_split(&w, key("Tab"), true),
            Some(Command::SwitchSide)
        );
        assert_ne!(
            km.lookup_split(&w, key("C-Tab"), true),
            Some(Command::SwitchSide)
        );
    }
    assert_eq!(
        km.lookup_split(&Window::Dir, key("Tab"), false),
        Some(Command::NextSibling)
    );
    assert_eq!(
        km.lookup_split(&Window::Dir, key("C-Tab"), true),
        Some(Command::NextSibling)
    );
    assert_eq!(
        km.lookup_split(&Window::Dir, key("S-Tab"), true),
        Some(Command::PrevSibling)
    );
    assert_eq!(km.lookup_split(&f, key("Tab"), false), None);
    assert_eq!(km.lookup_split(&Window::Viewer, key("Tab"), true), None);
}

#[test]
fn tag_bits_per_side_and_the_tag_side_selector() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter Down t"); // b.txt, side 0
    let tree = app.tree_mut();
    let root = tree.root();
    assert_eq!(tree.tag_side(), 0);
    let g = tree.tag_generation();
    let s = tree.structure_generation();
    tree.copy_tags_to_other_side();
    assert_eq!((tree.tag_generation(), tree.structure_generation()), (g, s));
    assert!(tree.files(root)[1].tagged_on(1));
    tree.set_tag_side(1);
    assert!(tree.tag_generation() > g, "switching sides is a tag change");
    assert_eq!(tree.structure_generation(), s);
    tree.set_tag(root, 0, true);
    assert!(tree.is_tagged(&tree.files(root)[0]));
    assert!(!tree.files(root)[0].tagged_on(0));
    tree.clear_other_side_tags();
    assert!(!tree.files(root)[1].tagged_on(0));
    assert!(tree.files(root)[1].tagged_on(1));
    let g = tree.tag_generation();
    tree.set_tag_side(1);
    assert_eq!(tree.tag_generation(), g, "no change, no bump");
}

#[test]
fn tags_only_list_of_the_active_side_survives_an_inactive_refresh() {
    let (t, mut app) = sample();
    // Right side: Tags-Only window with a.txt and b.txt; untag a.txt (it
    // stays listed until a refresh, 1.7.1).
    press(&mut app, "Enter t t F8 Tab C-Enter");
    assert_eq!(app.visible_files().len(), 2);
    press(&mut app, "Up u");
    assert_eq!(app.visible_files().len(), 2);
    // A structural change (new directory) rebuilds both sides once; the
    // tag swaps of the inactive refresh do not count as a tag change of
    // the active side, so the next refresh rebuilds nothing.
    let root = app.tree().root();
    fs::create_dir(t.path().join("new")).unwrap();
    app.tree_mut().add_child(root, OsStr::new("new"));
    app.refresh();
    assert_valid(&app);
    let n = app.list_rebuilds();
    app.refresh();
    assert_eq!(app.list_rebuilds(), n);
}

// ---------------------------------------------------------------------------
// Fix round 1: tags belong to file entries, per side (data-loss class)
// ---------------------------------------------------------------------------

/// Like [`sample`], plus root/x: a.txt b.txt (different files with the
/// names of root files). x rows: a.txt b.txt d.txt.
fn sample_twins() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir_all(p.join("x")).unwrap();
    fs::create_dir_all(p.join("dst")).unwrap();
    for n in ["a.txt", "b.txt", "c.bin", "x/d.txt"] {
        fs::write(p.join(n), n).unwrap();
    }
    fs::write(p.join("x/a.txt"), "other a").unwrap();
    fs::write(p.join("x/b.txt"), "other b").unwrap();
    let app = App::new(logged(p));
    (t, app)
}

fn tagged_names(app: &App, dir: DirId) -> Vec<String> {
    let tree = app.tree();
    tree.files(dir)
        .iter()
        .filter(|e| tree.is_tagged(e))
        .map(|e| e.name.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_new_file_with_the_name_of_a_deleted_tagged_one_is_not_tagged() {
    let (t, mut app) = sample_twins();
    let root = app.tree().root();
    // Right (B): tag a.txt. Left (A): delete a.txt, then copy x/a.txt
    // into the root.
    press(&mut app, "Enter F8 Tab t Tab");
    assert_eq!(current_name(&app), "a.txt");
    let fx = press(&mut app, "d y");
    run_job(&mut app, start_op(&fx).unwrap());
    assert!(!t.path().join("a.txt").exists());
    press(&mut app, "Esc Down Down Down Enter"); // rows root dst x: x
    assert_eq!(current_name(&app), "a.txt");
    press(&mut app, "c Enter");
    set_line(&mut app, &t.path().display().to_string());
    let fx = press(&mut app, "Enter");
    run_job(&mut app, start_op(&fx).expect("copy request"));
    assert_eq!(fs::read(t.path().join("a.txt")).unwrap(), b"other a");
    press(&mut app, "Tab");
    assert_eq!(tagged_names(&app, root), Vec::<String>::new());
    let fx = press(&mut app, "C-d");
    assert!(start_op(&fx).is_none());
    assert!(
        app.prompt().is_none(),
        "no tagged files: nothing to confirm"
    );
}

#[test]
fn rename_on_one_side_keeps_the_other_sides_tag_on_the_entry() {
    let (_t, mut app) = sample();
    let root = app.tree().root();
    press(&mut app, "Enter F8 Tab t Tab"); // a.txt tagged on B only
    assert_eq!(current_name(&app), "a.txt");
    press(&mut app, "r");
    set_line(&mut app, "z.txt");
    let fx = press(&mut app, "Enter");
    run_job(&mut app, start_op(&fx).expect("rename request"));
    assert_eq!(tagged_names(&app, root), Vec::<String>::new());
    press(&mut app, "Tab");
    assert_eq!(tagged_names(&app, root), vec!["z.txt".to_string()]);
}

#[test]
fn overwriting_a_file_does_not_hand_its_tag_to_the_new_content() {
    let (t, mut app) = sample_twins();
    let root = app.tree().root();
    press(&mut app, "Enter F8 Tab Down t Tab"); // b.txt tagged on B
    press(&mut app, "Esc Down Down Down Enter Down"); // A: x/b.txt
    assert_eq!(current_name(&app), "b.txt");
    press(&mut app, "c Enter");
    set_line(&mut app, &t.path().display().to_string());
    press(&mut app, "Enter");
    assert_eq!(app.prompt().unwrap().kind, PromptKind::FileExists);
    let fx = press(&mut app, "y");
    run_job(&mut app, start_op(&fx).expect("copy request"));
    assert_eq!(fs::read(t.path().join("b.txt")).unwrap(), b"other b");
    press(&mut app, "Tab");
    assert_eq!(tagged_names(&app, root), Vec::<String>::new());
}

#[test]
fn tagged_delete_and_move_use_only_the_active_sides_tags() {
    for (cmd, gone_to) in [("C-d y a", None), ("C-m", Some("dst"))] {
        let (t, mut app) = sample();
        let root = app.tree().root();
        // Left tags a.txt, right tags b.txt.
        press(&mut app, "Enter F8 t Tab Down t");
        assert_eq!(tagged_names(&app, root), vec!["b.txt".to_string()]);
        let mut fx = press(
            &mut app,
            &if gone_to.is_some() {
                format!("{cmd} Enter")
            } else {
                cmd.to_string()
            },
        );
        if let Some(d) = gone_to {
            set_line(&mut app, &t.path().join(d).display().to_string());
            fx = press(&mut app, "Enter");
            if start_op(&fx).is_none() {
                fx = press(&mut app, "n"); // automatically replace? no
            }
        }
        let req = start_op(&fx)
            .unwrap_or_else(|| panic!("{cmd}: no request"))
            .clone();
        run_job(&mut app, &req);
        assert!(t.path().join("a.txt").exists(), "{cmd}");
        assert!(!t.path().join("b.txt").exists(), "{cmd}");
        assert!(t.path().join("c.bin").exists(), "{cmd}");
        if let Some(d) = gone_to {
            assert!(t.path().join(d).join("b.txt").exists(), "{cmd}");
        }
        assert_valid(&app);
        press(&mut app, "Tab");
        let root = app.tree().root();
        assert_eq!(tagged_names(&app, root), vec!["a.txt".to_string()], "{cmd}");
        if gone_to.is_some() {
            let dst = dir_id(&app, "dst");
            assert_eq!(tagged_names(&app, dst), Vec::<String>::new(), "{cmd}");
        }
    }
}

/// Tab only switches which tag bit is active: no per-file work. Release
/// only (`cargo test --release -p tzw-core --test app_split -- --ignored`).
#[test]
#[ignore]
fn tab_does_no_per_file_work_at_200k_files() {
    use std::ffi::OsString;
    use std::time::{Duration, Instant, SystemTime};
    use tzw_core::tree::FileEntry;
    let mut tree = Tree::new(PathBuf::from("/perf-root"));
    let root = tree.root();
    let files = tree.files_mut(root);
    for k in 0..200_000u32 {
        files.push(FileEntry {
            name: OsString::from(format!("f{k:07}")),
            size: 1,
            mtime: SystemTime::UNIX_EPOCH,
            mode: 0o100644,
            id: (0, 0),
            tags: 0,
        });
    }
    let mut app = App::new(tree);
    press(&mut app, "C-t F8"); // all tagged, on both sides
    let start = Instant::now();
    for _ in 0..1000 {
        press(&mut app, "Tab");
    }
    let took = start.elapsed();
    assert!(took < Duration::from_millis(100), "1000 Tabs took {took:?}");
}
