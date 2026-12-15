// SPDX-License-Identifier: GPL-3.0-or-later

//! Archive commands through the App's keys: F5 / Ctrl-F5 (archive the
//! highlighted / tagged files), Alt-F5 / Alt-Shift-F5 / Ctrl-Shift-F5
//! (extract), V on an archive (list in the viewer, manual 3.8.7), the
//! requests they produce and finishing the jobs.

use std::fs;
use std::path::{Path, PathBuf};

use tzw_core::app::{run_request, App, Effect, OpRequest, PromptKind, STALE_MSG};
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::ops::Conflict;
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_core::viewer::Mode;

use tzw_archive::Format;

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
        "F5" => KeyCode::F(5),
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

/// root: a.txt b.txt pack.zip (holding in.txt and d/e.txt), dst/ (empty),
/// x/ (y.txt). Starts in the Normal File Window of the root, a.txt
/// highlighted. Files sort: a.txt, b.txt, pack.zip.
fn setup(enter: bool) -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir_all(p.join("dst")).unwrap();
    fs::create_dir_all(p.join("x")).unwrap();
    fs::write(p.join("a.txt"), "aaa").unwrap();
    fs::write(p.join("b.txt"), "bbb").unwrap();
    fs::write(p.join("x/y.txt"), "yyy").unwrap();
    let src = tempfile::tempdir().unwrap();
    fs::create_dir(src.path().join("d")).unwrap();
    fs::write(src.path().join("in.txt"), "inside").unwrap();
    fs::write(src.path().join("d/e.txt"), "deep").unwrap();
    tzw_archive::create(
        Format::Zip,
        &p.join("pack.zip"),
        &[
            (src.path().join("in.txt"), "in.txt".into()),
            (src.path().join("d/e.txt"), "d/e.txt".into()),
        ],
        &tzw_archive::NoCancel,
    )
    .unwrap();
    let mut app = App::new(logged(p));
    if enter {
        press(&mut app, "Enter");
    }
    (t, app)
}

fn start_op(fx: &[Effect]) -> Option<&OpRequest> {
    fx.iter().find_map(|e| match e {
        Effect::StartOp(r) => Some(r),
        _ => None,
    })
}

fn kind(app: &App) -> Option<PromptKind> {
    app.prompt().map(|p| p.kind)
}

fn line(app: &App) -> String {
    app.input().expect("text prompt").1.text.clone()
}

fn label(app: &App) -> String {
    app.prompt().expect("prompt").label()
}

fn run_job(app: &mut App, req: &OpRequest) {
    let mut tree = app.take_tree_for_job(req);
    let report = run_request(&mut tree, req, &CancelToken::default(), &mut |_| {});
    app.finish_job(tree, &report, false);
}

fn listed(app: &App) -> Vec<String> {
    app.visible_files()
        .iter()
        .map(|r| {
            app.tree().files(r.dir)[r.idx]
                .name
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

fn is_tagged(app: &App, name: &str) -> bool {
    let root = app.tree().root();
    let f = app
        .tree()
        .files(root)
        .iter()
        .find(|f| f.name == name)
        .unwrap();
    app.tree().is_tagged(f)
}

// -- Pack ----------------------------------------------------------------------

#[test]
fn f5_archives_the_highlighted_file() {
    let (t, mut app) = setup(true);
    let fx = press(&mut app, "F5");
    assert_eq!(kind(&app), Some(PromptKind::PackName));
    assert_eq!(line(&app), t.path().join("a.zip").display().to_string());
    assert!(label(&app).contains("Archive a.txt as:"), "{}", label(&app));
    assert!(start_op(&fx).is_none());
    let fx = press(&mut app, "Enter");
    assert_eq!(
        start_op(&fx),
        Some(&OpRequest::Pack {
            items: vec![app.visible_files()[0]],
            sources: vec![(t.path().join("a.txt"), PathBuf::from("a.txt"))],
            out: t.path().join("a.zip"),
            format: Format::Zip,
            overwrite: false,
        })
    );
    assert!(app.prompt().is_none());
}

#[test]
fn tab_cycles_the_archive_type_and_unknown_types_are_refused() {
    let (t, mut app) = setup(true);
    press(&mut app, "F5 Tab");
    assert_eq!(line(&app), t.path().join("a.tar").display().to_string());
    press(&mut app, "Tab");
    assert_eq!(line(&app), t.path().join("a.tar.gz").display().to_string());
    press(&mut app, "S-Tab S-Tab S-Tab");
    assert_eq!(line(&app), t.path().join("a.7z").display().to_string());
    set_line(&mut app, &t.path().join("a.doc").display().to_string());
    let fx = press(&mut app, "Enter");
    assert!(fx.contains(&Effect::Beep));
    assert_eq!(kind(&app), Some(PromptKind::PackName));
    assert!(
        label(&app).contains("Unknown archive type"),
        "{}",
        label(&app)
    );
    set_line(&mut app, &t.path().join("a.rar").display().to_string());
    press(&mut app, "Enter");
    assert!(label(&app).contains("RAR"), "{}", label(&app));
}

#[test]
fn esc_cancels_and_relative_names_resolve_against_the_current_directory() {
    let (t, mut app) = setup(true);
    let fx = press(&mut app, "F5 Esc");
    assert!(start_op(&fx).is_none());
    assert!(app.prompt().is_none());
    press(&mut app, "F5");
    set_line(&mut app, "dst/out.tar.xz");
    let fx = press(&mut app, "Enter");
    match start_op(&fx) {
        Some(OpRequest::Pack { out, format, .. }) => {
            assert_eq!(out, &t.path().join("dst/out.tar.xz"));
            assert_eq!(*format, Format::TarXz);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn ctrl_f5_archives_tagged_files_with_paths_relative_to_the_directory() {
    let (t, mut app) = setup(false);
    // Branch window of the root: a.txt b.txt pack.zip x/y.txt.
    press(&mut app, "b");
    let fx = press(&mut app, "C-F5");
    assert!(fx.contains(&Effect::Beep));
    assert_eq!(app.message(), Some("No tagged files"));
    // Tag a.txt and x/y.txt.
    let names = listed(&app);
    let y = names.iter().position(|n| n == "y.txt").unwrap();
    press(&mut app, "t");
    for _ in 1..y {
        press(&mut app, "Down");
    }
    press(&mut app, "t Up");
    press(&mut app, "C-F5");
    assert_eq!(kind(&app), Some(PromptKind::PackName));
    assert!(label(&app).contains("2 tagged files"), "{}", label(&app));
    set_line(&mut app, &t.path().join("both.tar").display().to_string());
    let fx = press(&mut app, "Enter");
    match start_op(&fx) {
        Some(OpRequest::Pack { sources, .. }) => assert_eq!(
            sources,
            &vec![
                (t.path().join("a.txt"), PathBuf::from("a.txt")),
                (t.path().join("x/y.txt"), PathBuf::from("x/y.txt")),
            ]
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn ctrl_f5_defaults_to_the_highlighted_archive_name() {
    let (t, mut app) = setup(true);
    press(&mut app, "t Down"); // tag a.txt, highlight pack.zip
    press(&mut app, "C-F5");
    assert_eq!(line(&app), t.path().join("pack.zip").display().to_string());
}

#[test]
fn existing_archive_asks_before_replacing() {
    let (t, mut app) = setup(true);
    press(&mut app, "F5");
    set_line(&mut app, &t.path().join("pack.zip").display().to_string());
    let fx = press(&mut app, "Enter");
    assert!(start_op(&fx).is_none());
    assert_eq!(kind(&app), Some(PromptKind::ArchiveExists));
    let fx = press(&mut app, "n");
    assert!(start_op(&fx).is_none());
    assert!(app.prompt().is_none());
    press(&mut app, "F5");
    set_line(&mut app, &t.path().join("pack.zip").display().to_string());
    let fx = press(&mut app, "Enter y");
    match start_op(&fx) {
        Some(OpRequest::Pack { overwrite, .. }) => assert!(*overwrite),
        other => panic!("{other:?}"),
    }
}

#[test]
fn missing_directory_or_directory_target_is_refused() {
    let (t, mut app) = setup(true);
    press(&mut app, "F5");
    set_line(&mut app, &t.path().join("nope/a.zip").display().to_string());
    let fx = press(&mut app, "Enter");
    assert!(start_op(&fx).is_none());
    assert!(app.prompt().is_none());
    assert!(
        app.message().unwrap().contains("does not exist"),
        "{:?}",
        app.message()
    );
    press(&mut app, "F5");
    set_line(&mut app, &t.path().join("dst").display().to_string());
    let fx = press(&mut app, "Enter");
    assert!(fx.contains(&Effect::Beep));
    assert!(start_op(&fx).is_none());
}

#[test]
fn pack_job_writes_the_archive_untags_and_lists_it() {
    let (t, mut app) = setup(true);
    press(&mut app, "t t"); // tag a.txt, b.txt
    press(&mut app, "C-F5");
    set_line(&mut app, &t.path().join("ab.tar.gz").display().to_string());
    let fx = press(&mut app, "Enter");
    let req = start_op(&fx).unwrap().clone();
    run_job(&mut app, &req);
    assert_eq!(app.message(), Some("2 archived"));
    assert!(listed(&app).contains(&"ab.tar.gz".to_string()));
    assert!(!is_tagged(&app, "a.txt"));
    assert!(!is_tagged(&app, "b.txt"));
    let entries = tzw_archive::list(&t.path().join("ab.tar.gz")).unwrap();
    let names: Vec<_> = entries.iter().map(|e| e.path.clone()).collect();
    assert_eq!(names, [PathBuf::from("a.txt"), PathBuf::from("b.txt")]);
}

#[test]
fn stale_pack_draft_is_refused() {
    let (t, mut app) = setup(true);
    press(&mut app, "F5");
    fs::write(t.path().join("a0.txt"), "new").unwrap();
    let root = app.tree().root();
    app.install_log(root, logged(t.path()));
    assert!(app.prompt().is_none());
    assert_eq!(app.message(), Some(STALE_MSG));
    // And a graft behind the App's back is caught at Enter.
    press(&mut app, "F5");
    fs::write(t.path().join("a1.txt"), "new").unwrap();
    let sub = logged(t.path());
    let root = app.tree().root();
    app.tree_mut().graft(root, sub);
    let fx = press(&mut app, "Enter");
    assert!(start_op(&fx).is_none());
    assert_eq!(app.message(), Some(STALE_MSG));
    assert!(!t.path().join("a.zip").exists());
}

// -- Unpack --------------------------------------------------------------------

/// Manual l.4229-4230: a file not recognised as an archive is opened in
/// the viewer (review M7).
#[test]
fn alt_f5_on_a_non_archive_opens_the_viewer() {
    let (t, mut app) = setup(true);
    let fx = press(&mut app, "A-F5");
    assert!(
        fx.contains(&Effect::OpenViewer(t.path().join("a.txt"))),
        "{fx:?}"
    );
    assert!(app.prompt().is_none());
    assert!(start_op(&fx).is_none());
}

#[test]
fn alt_f5_extracts_the_highlighted_archive() {
    let (t, mut app) = setup(true);
    press(&mut app, "Down Down"); // pack.zip
    press(&mut app, "A-F5");
    assert_eq!(kind(&app), Some(PromptKind::OpDest));
    assert!(
        label(&app).contains("Extract pack.zip to:"),
        "{}",
        label(&app)
    );
    assert_eq!(line(&app), t.path().display().to_string());
    set_line(&mut app, "dst");
    press(&mut app, "Enter");
    assert_eq!(kind(&app), Some(PromptKind::ReplaceMenu));
    let fx = press(&mut app, "o");
    assert_eq!(
        start_op(&fx),
        Some(&OpRequest::Unpack {
            items: vec![app.visible_files()[2]],
            archives: vec![t.path().join("pack.zip")],
            dest: t.path().join("dst"),
            conflict: Conflict::Newer,
        })
    );
    // Alt-Shift-F5 is the same command (manual 2.7).
    press(&mut app, "A-S-F5");
    assert_eq!(kind(&app), Some(PromptKind::OpDest));
}

#[test]
fn unpack_into_a_missing_directory_asks_to_make_it() {
    let (t, mut app) = setup(true);
    press(&mut app, "Down Down A-F5");
    set_line(&mut app, "new/dir");
    press(&mut app, "Enter");
    assert_eq!(kind(&app), Some(PromptKind::MakePath));
    press(&mut app, "y");
    assert_eq!(kind(&app), Some(PromptKind::ReplaceMenu));
    let fx = press(&mut app, "Enter");
    let req = start_op(&fx).unwrap().clone();
    run_job(&mut app, &req);
    assert_eq!(
        fs::read_to_string(t.path().join("new/dir/d/e.txt")).unwrap(),
        "deep"
    );
    assert_eq!(app.message(), Some("2 extracted"));
}

#[test]
fn unpack_job_refreshes_the_destination_and_keeps_tags() {
    let (t, mut app) = setup(true);
    // Tag b.txt (in the destination, the root) and pack.zip; T moves
    // down, so the highlight ends on pack.zip.
    press(&mut app, "Down t t");
    assert!(is_tagged(&app, "b.txt") && is_tagged(&app, "pack.zip"));
    // A-F5, Enter (dest = the root), Enter (replace menu: No).
    let fx = press(&mut app, "A-F5 Enter Enter");
    let req = start_op(&fx).unwrap().clone();
    run_job(&mut app, &req);
    assert_eq!(app.message(), Some("2 extracted"));
    let names = listed(&app);
    assert!(names.contains(&"in.txt".to_string()), "{names:?}");
    assert!(is_tagged(&app, "b.txt"), "unrelated tag kept");
    assert!(!is_tagged(&app, "pack.zip"), "extracted archive untagged");
    let root = app.tree().root();
    let d = app
        .tree()
        .children(root)
        .iter()
        .copied()
        .find(|d| app.tree().dir_name(*d) == "d")
        .expect("new directory in the tree");
    assert_eq!(app.tree().files(d)[0].name, "e.txt");
    assert_eq!(
        fs::read_to_string(t.path().join("in.txt")).unwrap(),
        "inside"
    );

    // Again with the default (No): conflicts, nothing replaced.
    fs::write(t.path().join("in.txt"), "mine").unwrap();
    press(&mut app, "A-F5 Enter");
    let fx = press(&mut app, "Enter");
    let req = start_op(&fx).unwrap().clone();
    run_job(&mut app, &req);
    assert!(
        app.message()
            .unwrap()
            .starts_with("0 extracted, 2 conflicts"),
        "{:?}",
        app.message()
    );
    assert_eq!(fs::read_to_string(t.path().join("in.txt")).unwrap(), "mine");
}

#[test]
fn ctrl_shift_f5_extracts_tagged_archives_and_refuses_non_archives() {
    let (t, mut app) = setup(true);
    press(&mut app, "t Down t"); // a.txt and pack.zip tagged
    let fx = press(&mut app, "C-S-F5");
    assert!(fx.contains(&Effect::Beep));
    assert!(
        app.message().unwrap().contains("a.txt"),
        "{:?}",
        app.message()
    );
    press(&mut app, "Up Up u Down Down C-S-F5");
    assert!(
        label(&app).contains("Extract 1 tagged archive to:"),
        "{}",
        label(&app)
    );
    set_line(&mut app, "dst");
    let fx = press(&mut app, "Enter y");
    match start_op(&fx) {
        Some(OpRequest::Unpack {
            archives, conflict, ..
        }) => {
            assert_eq!(archives, &vec![t.path().join("pack.zip")]);
            assert_eq!(*conflict, Conflict::Overwrite);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn rar_is_refused_with_a_clear_message() {
    let (t, mut app) = setup(false);
    fs::write(t.path().join("old.rar"), b"Rar!\x1a\x07\x00junk").unwrap();
    let root = app.tree().root();
    app.install_log(root, logged(t.path()));
    press(&mut app, "Enter Down Down"); // a.txt b.txt old.rar pack.zip
    let fx = press(&mut app, "A-F5");
    assert!(fx.contains(&Effect::Beep));
    assert!(
        app.message().unwrap().contains("RAR"),
        "{:?}",
        app.message()
    );
}

#[test]
fn stale_unpack_draft_is_refused() {
    let (t, mut app) = setup(true);
    press(&mut app, "Down Down A-F5");
    set_line(&mut app, "dst");
    fs::write(t.path().join("a0.txt"), "new").unwrap();
    let sub = logged(t.path());
    let root = app.tree().root();
    app.tree_mut().graft(root, sub);
    let fx = press(&mut app, "Enter");
    assert!(start_op(&fx).is_none());
    assert_eq!(app.message(), Some(STALE_MSG));
}

#[test]
fn split_screen_default_destination_is_the_other_side() {
    let (t, mut app) = setup(false);
    // Right side to dst, back left, Normal File Window of the root.
    press(&mut app, "F8 Tab Down Tab Enter Down Down A-F5");
    assert_eq!(line(&app), t.path().join("dst").display().to_string());
    press(&mut app, "Esc Up Up F5");
    assert_eq!(line(&app), t.path().join("dst/a.zip").display().to_string());
}

#[test]
fn archive_keys_are_unbound_in_the_directory_window() {
    let (_t, mut app) = setup(false);
    for k in ["F5", "C-F5", "A-F5"] {
        let fx = press(&mut app, k);
        assert!(start_op(&fx).is_none());
        assert!(app.prompt().is_none(), "{k}");
    }
}

// -- View (manual 3.8.7) -------------------------------------------------------

#[test]
fn view_on_an_archive_shows_its_listing_and_mode_keys_show_the_file() {
    let (t, mut app) = setup(true);
    let fx = press(&mut app, "Down Down v");
    let path = t.path().join("pack.zip");
    assert!(fx.contains(&Effect::OpenViewer(path.clone())), "{fx:?}");
    app.open_viewer(&path);
    let v = app.viewer().expect("viewer open");
    assert_eq!(v.shown_path(), path.as_path());
    let temp = v.path().to_path_buf();
    assert_ne!(temp, path);
    let text = fs::read_to_string(&temp).unwrap();
    assert!(
        text.contains("in.txt") && text.contains("d/e.txt"),
        "{text}"
    );
    assert!(text.contains("ZIP"), "{text}");
    // The temporary listing is private.
    use std::os::unix::fs::PermissionsExt;
    let dir_mode = fs::metadata(temp.parent().unwrap())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(dir_mode & 0o777, 0o700);
    // H: the archive file itself in Hex mode; the listing is removed.
    press(&mut app, "h");
    let v = app.viewer().unwrap();
    assert_eq!(v.path(), path.as_path());
    assert_eq!(v.mode(), Mode::Hex);
    assert!(!temp.exists());
    assert!(!temp.parent().unwrap().exists());
}

#[test]
fn closing_the_listing_removes_the_temporary_file() {
    let (t, mut app) = setup(true);
    let path = t.path().join("pack.zip");
    app.open_viewer(&path);
    let temp = app.viewer().unwrap().path().to_path_buf();
    assert!(temp.exists());
    press(&mut app, "Esc");
    assert!(app.viewer().is_none());
    assert!(!temp.exists());
    // A plain file opens as itself.
    app.open_viewer(&t.path().join("a.txt"));
    assert_eq!(app.viewer().unwrap().path(), t.path().join("a.txt"));
    assert_eq!(app.viewer().unwrap().shown_path(), t.path().join("a.txt"));
}

#[test]
fn stale_drafts_are_refused_at_the_last_steps_too() {
    // Unpack: at the replace menu.
    let (t, mut app) = setup(true);
    press(&mut app, "Down Down A-F5 Enter");
    assert_eq!(kind(&app), Some(PromptKind::ReplaceMenu));
    fs::write(t.path().join("a0.txt"), "new").unwrap();
    let sub = logged(t.path());
    let root = app.tree().root();
    app.tree_mut().graft(root, sub);
    let fx = press(&mut app, "y");
    assert!(start_op(&fx).is_none());
    assert_eq!(app.message(), Some(STALE_MSG));

    // Pack: at "Archive exists: Replace?".
    let (t, mut app) = setup(true);
    press(&mut app, "F5");
    set_line(&mut app, &t.path().join("pack.zip").display().to_string());
    press(&mut app, "Enter");
    assert_eq!(kind(&app), Some(PromptKind::ArchiveExists));
    fs::write(t.path().join("a0.txt"), "new").unwrap();
    let sub = logged(t.path());
    let root = app.tree().root();
    app.tree_mut().graft(root, sub);
    let fx = press(&mut app, "y");
    assert!(start_op(&fx).is_none());
    assert_eq!(app.message(), Some(STALE_MSG));
}

#[test]
fn cancelled_pack_leaves_no_archive_and_keeps_tags() {
    let (t, mut app) = setup(true);
    press(&mut app, "t t");
    press(&mut app, "C-F5");
    set_line(&mut app, &t.path().join("c.7z").display().to_string());
    let fx = press(&mut app, "Enter");
    let req = start_op(&fx).unwrap().clone();
    let mut tree = app.take_tree_for_job(&req);
    let cancel = CancelToken::default();
    cancel.cancel();
    let report = run_request(&mut tree, &req, &cancel, &mut |_| {});
    app.finish_job(tree, &report, true);
    assert!(!t.path().join("c.7z").exists());
    assert!(is_tagged(&app, "a.txt") && is_tagged(&app, "b.txt"));
    assert!(
        app.message().unwrap().starts_with("Aborted: 0 archived"),
        "{:?}",
        app.message()
    );
}

// -- review fix round 1 -------------------------------------------------------

/// "Into itself" is decided by identity: a symlink spelling of a source
/// is caught too (review M6).
#[test]
fn packing_into_a_link_to_a_source_is_refused() {
    let (t, mut app) = setup(true);
    std::os::unix::fs::symlink(t.path().join("a.txt"), t.path().join("alias.zip")).unwrap();
    press(&mut app, "F5"); // a.txt
    set_line(&mut app, &t.path().join("alias.zip").display().to_string());
    let fx = press(&mut app, "Enter");
    assert!(start_op(&fx).is_none(), "{fx:?}");
    assert!(
        app.message().unwrap_or("").contains("into itself"),
        "{:?}",
        app.message()
    );
    assert_eq!(fs::read(t.path().join("a.txt")).unwrap(), b"aaa");
}

/// The result message says why files were skipped (review M8).
#[test]
fn pack_result_names_the_skip_reasons() {
    let (t, mut app) = setup(true);
    std::os::unix::fs::symlink(t.path().join("a.txt"), t.path().join("ln")).unwrap();
    let items = app.visible_files()[..3].to_vec();
    let req = OpRequest::Pack {
        items,
        sources: vec![
            (t.path().join("a.txt"), PathBuf::from("a.txt")),
            (t.path().join("ln"), PathBuf::from("ln")),
            (t.path().join("b.txt"), PathBuf::from("../b.txt")),
        ],
        out: t.path().join("out.zip"),
        format: Format::Zip,
        overwrite: false,
    };
    run_job(&mut app, &req);
    let msg = app.message().unwrap_or("").to_string();
    assert!(msg.starts_with("1 archived, 2 skipped ("), "{msg}");
    assert!(msg.contains("1 symbolic link not stored"), "{msg}");
    assert!(msg.contains("1 name not storable"), "{msg}");
}

#[test]
fn shift_f5_extracts_like_alt_f5() {
    let (t, mut app) = setup(true);
    press(&mut app, "Down Down"); // pack.zip
    press(&mut app, "S-F5");
    assert_eq!(kind(&app), Some(PromptKind::OpDest));
    assert!(
        label(&app).contains("Extract pack.zip to:"),
        "{}",
        label(&app)
    );
    assert_eq!(line(&app), t.path().display().to_string());
}
