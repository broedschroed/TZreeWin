// SPDX-License-Identifier: GPL-3.0-or-later

//! Extracting from an open archive: C / Ctrl-C / Alt-C in the File
//! Windows, C / Alt-C in the Directory Window, the prompts, the job on the
//! real tree, conflicts, hostile archives, cancel, a full disk, and V / O
//! on a private read-only copy of a member.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tzw_archive::{Format, Pick};
use tzw_core::app::{
    run_request, App, Effect, ExtractPlan, ExtractPurpose, LaunchKind, OpRequest, PromptKind,
};
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::ops::Conflict;
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};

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
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        f if f.len() > 1 && f.starts_with('F') => KeyCode::F(f[1..].parse().unwrap()),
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

const MEMBERS: [(&str, &str); 6] = [
    ("in.txt", "inside"),
    (".hidden", "h"),
    ("d/e.txt", "deep"),
    ("d/f/g.txt", "ggg"),
    ("d/f/h.dat", "hhhhhh"),
    ("z.dat", "zz"),
];

fn make_archive(dir: &Path, name: &str, format: Format) -> PathBuf {
    let src = tempfile::tempdir().unwrap();
    let mut pairs = Vec::new();
    for (n, data) in MEMBERS {
        let p = src.path().join(n);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, data).unwrap();
        pairs.push((p, PathBuf::from(n)));
    }
    let out = dir.join(name);
    tzw_archive::create(format, &out, &pairs, &tzw_archive::NoCancel).unwrap();
    out
}

/// root: a.txt, b.txt, pack.zip, dst/ (empty). The archive is open
/// (Shift-F5) in its Directory Window, at its top.
fn setup() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("dst")).unwrap();
    fs::write(p.join("a.txt"), "aaa").unwrap();
    fs::write(p.join("b.txt"), "bbb").unwrap();
    make_archive(p, "pack.zip", Format::Zip);
    let mut app = App::new(logged(p));
    press(&mut app, "Enter Down Down S-F5");
    assert!(app.in_archive());
    (t, app)
}

fn highlighted(app: &App) -> String {
    let r = app.cursor().file.expect("a file window");
    app.tree().files(r.dir)[r.idx]
        .name
        .to_string_lossy()
        .into_owned()
}

/// Highlights the listed file `name`.
fn select(app: &mut App, name: &str) {
    press(app, "Home");
    for _ in 0..50 {
        if highlighted(app) == name {
            return;
        }
        press(app, "Down");
    }
    panic!("{name} not listed");
}

fn is_tagged(app: &App, name: &str) -> bool {
    let r = (app.visible_files().iter())
        .find(|r| app.tree().files(r.dir)[r.idx].name == name)
        .unwrap();
    app.tree().is_tagged(&app.tree().files(r.dir)[r.idx])
}

fn kind(app: &App) -> Option<PromptKind> {
    app.prompt().map(|p| p.kind)
}

fn label(app: &App) -> String {
    app.prompt().expect("prompt").label()
}

fn line(app: &App) -> String {
    app.input().expect("text prompt").1.text.clone()
}

fn extract(fx: &[Effect]) -> ExtractPlan {
    fx.iter()
        .find_map(|e| match e {
            Effect::StartOp(OpRequest::Extract(p)) => Some(p.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no extraction in {fx:?}"))
}

/// Runs the extraction of `fx` as the front end would; the effects the App
/// leaves for after the job.
fn run(app: &mut App, fx: &[Effect]) -> (ExtractPlan, Vec<Effect>) {
    run_with(app, fx, &CancelToken::default())
}

fn run_with(app: &mut App, fx: &[Effect], cancel: &CancelToken) -> (ExtractPlan, Vec<Effect>) {
    let plan = extract(fx);
    let req = OpRequest::Extract(plan.clone());
    let mut tree = app.take_tree_for_job(&req);
    // The worker gets the real tree: the disk's root.
    assert_eq!(tree.path(tree.root()), app.archive_dir_for_test());
    // The progress as the front end passes it on.
    let mut events = Vec::new();
    let report = run_request(&mut tree, &req, cancel, &mut |p| {
        events.push((p.path.clone(), p.phase));
    });
    for (path, phase) in events {
        app.job_item(&path, phase);
    }
    app.finish_job(tree, &report, cancel.is_cancelled());
    (plan, app.take_after_job())
}

/// Every file below `root` with its content.
fn snapshot(root: &Path) -> BTreeSet<(PathBuf, Vec<u8>)> {
    let mut out = BTreeSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                out.insert((p.clone(), Vec::new()));
                stack.push(p);
            } else if m.is_file() {
                out.insert((p.clone(), fs::read(&p).unwrap()));
            } else {
                out.insert((p.clone(), b"<special>".to_vec()));
            }
        }
    }
    out
}

/// Everything below `dir`, relative, with contents (`None`: directory).
fn tree_of(dir: &Path) -> Vec<(String, Option<String>)> {
    let mut v: Vec<(String, Option<String>)> = snapshot(dir)
        .into_iter()
        .map(|(p, data)| {
            let rel = p.strip_prefix(dir).unwrap().display().to_string();
            if p.is_dir() {
                (rel, None)
            } else {
                (rel, Some(String::from_utf8(data).unwrap()))
            }
        })
        .collect();
    v.sort();
    v
}

fn entries(items: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
    let mut v: Vec<(String, Option<String>)> = items
        .iter()
        .map(|(a, b)| (a.to_string(), b.map(str::to_string)))
        .collect();
    v.sort();
    v
}

trait ForTest {
    fn archive_dir_for_test(&self) -> PathBuf;
}

impl ForTest for App {
    fn archive_dir_for_test(&self) -> PathBuf {
        self.archive_path().unwrap().parent().unwrap().to_path_buf()
    }
}

// -- C on a file ------------------------------------------------------------------

#[test]
fn c_extracts_the_highlighted_member_byte_exact() {
    let (t, mut app) = setup();
    press(&mut app, "Enter");
    select(&mut app, "in.txt");
    let fx = press(&mut app, "c");
    assert!(fx.iter().all(|e| !matches!(e, Effect::StartOp(_))));
    assert_eq!(kind(&app), Some(PromptKind::OpDest));
    assert_eq!(label(&app), "Extract in.txt to:");
    // The extraction's To: shares the prompt kind but is not selected.
    assert!(!app.prompt_selected());
    // Tab (the destinations) replaces the line here too, unselected.
    press(&mut app, "Tab");
    assert!(!app.prompt_selected());
    // The default: the archive's directory.
    assert_eq!(line(&app), t.path().display().to_string());
    // A relative destination is relative to the archive's directory.
    set_line(&mut app, "dst");
    let fx = press(&mut app, "Enter");
    let (plan, after) = run(&mut app, &fx);
    assert_eq!(plan.dest, t.path().join("dst"));
    assert_eq!(
        plan.picks,
        [Pick {
            member: "in.txt".into(),
            target: "in.txt".into()
        }]
    );
    assert_eq!(plan.purpose, ExtractPurpose::Copy);
    assert!(after.is_empty());
    assert_eq!(fs::read(t.path().join("dst/in.txt")).unwrap(), b"inside");
    assert_eq!(tree_of(&t.path().join("dst")).len(), 1);
    let msg = app.message().unwrap_or_default().to_string();
    assert!(msg.contains("extracted"), "{msg}");
    // Still in the archive, same window, same highlight.
    assert!(app.in_archive());
    assert!(!app.is_busy());
    assert_eq!(highlighted(&app), "in.txt");
    // The real tree knows the new file.
    let real = app.real_tree();
    let dst = real.find_dir(&t.path().join("dst")).unwrap();
    assert!(real.files(dst).iter().any(|f| f.name == "in.txt"));
    // The previous destination is the next default.
    select(&mut app, "z.dat");
    press(&mut app, "c");
    assert_eq!(line(&app), "dst");
}

#[test]
fn an_existing_file_asks_and_only_y_replaces() {
    let (t, mut app) = setup();
    let dst = t.path().join("dst");
    fs::write(dst.join("in.txt"), "old").unwrap();
    press(&mut app, "Enter");
    select(&mut app, "in.txt");
    press(&mut app, "c");
    set_line(&mut app, &dst.display().to_string());
    let fx = press(&mut app, "Enter");
    assert!(fx.iter().all(|e| !matches!(e, Effect::StartOp(_))));
    assert_eq!(kind(&app), Some(PromptKind::FileExists));
    press(&mut app, "n");
    assert!(app.prompt().is_none());
    assert_eq!(fs::read(dst.join("in.txt")).unwrap(), b"old");
    press(&mut app, "c");
    set_line(&mut app, &dst.display().to_string());
    press(&mut app, "Enter");
    let fx = press(&mut app, "y");
    let (plan, _) = run(&mut app, &fx);
    assert_eq!(plan.conflict, Conflict::Overwrite);
    assert_eq!(fs::read(dst.join("in.txt")).unwrap(), b"inside");
}

#[test]
fn a_missing_destination_is_made_after_asking() {
    let (t, mut app) = setup();
    press(&mut app, "Enter");
    select(&mut app, "z.dat");
    press(&mut app, "c");
    let new = t.path().join("new/deeper");
    set_line(&mut app, &new.display().to_string());
    press(&mut app, "Enter");
    assert_eq!(kind(&app), Some(PromptKind::MakePath));
    let fx = press(&mut app, "y");
    run(&mut app, &fx);
    assert_eq!(fs::read(new.join("z.dat")).unwrap(), b"zz");
    // A file is not a destination.
    press(&mut app, "c");
    set_line(&mut app, &t.path().join("a.txt").display().to_string());
    let fx = press(&mut app, "Enter");
    assert!(fx.contains(&Effect::Beep), "{fx:?}");
    assert!(app.prompt().is_none());
    assert!(app.message().unwrap().contains("not a directory"));
    assert_eq!(fs::read(t.path().join("a.txt")).unwrap(), b"aaa");
}

#[test]
fn links_and_special_members_are_not_offered() {
    let t = tempfile::tempdir().unwrap();
    let bytes = tar_of(&[
        tar_member(b"file", b'0', b"data", b""),
        tar_member(b"link", b'2', b"", b"/etc/passwd"),
    ]);
    fs::write(t.path().join("l.tar"), bytes).unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter S-F5 Enter");
    select(&mut app, "link");
    for k in ["c", "v", "o"] {
        let fx = press(&mut app, k);
        assert!(fx.contains(&Effect::Beep), "{k}: {fx:?}");
        assert!(app.prompt().is_none());
        let msg = app.message().unwrap();
        assert!(msg.contains("links and special files"), "{msg}");
    }
}

// -- Ctrl-C and Alt-C -------------------------------------------------------------

#[test]
fn ctrl_c_extracts_the_tagged_files_flat_and_takes_their_tags() {
    let (t, mut app) = setup();
    // The Branch File Window of the top: every file.
    press(&mut app, "b");
    select(&mut app, "g.txt");
    press(&mut app, "t");
    select(&mut app, "e.txt");
    press(&mut app, "t");
    let fx = press(&mut app, "C-c");
    assert!(fx.iter().all(|e| !matches!(e, Effect::StartOp(_))));
    assert_eq!(label(&app), "Extract 2 tagged files to:");
    set_line(&mut app, "dst");
    press(&mut app, "Enter");
    assert_eq!(kind(&app), Some(PromptKind::ReplaceMenu));
    let fx = press(&mut app, "Enter");
    let (plan, _) = run(&mut app, &fx);
    assert_eq!(plan.conflict, Conflict::Ask);
    assert_eq!(
        tree_of(&t.path().join("dst")),
        entries(&[("e.txt", Some("deep")), ("g.txt", Some("ggg"))])
    );
    assert!(!is_tagged(&app, "g.txt"));
    assert!(!is_tagged(&app, "e.txt"));
    // Again: both exist, Enter keeps them (and their tags).
    press(&mut app, "C-t C-c");
    set_line(&mut app, "dst");
    press(&mut app, "Enter");
    let fx = press(&mut app, "Enter");
    fs::write(t.path().join("dst/g.txt"), "mine").unwrap();
    run(&mut app, &fx);
    assert_eq!(fs::read(t.path().join("dst/g.txt")).unwrap(), b"mine");
    assert!(is_tagged(&app, "g.txt"));
    assert!(!is_tagged(&app, "in.txt"));
    let msg = app.message().unwrap().to_string();
    assert!(
        msg.contains("not replaced") || msg.contains("exist"),
        "{msg}"
    );
}

#[test]
fn the_replace_menu_offers_every_letter() {
    for (letter, conflict) in [
        ("y", Conflict::Overwrite),
        ("n", Conflict::Ask),
        ("d", Conflict::Diff),
        ("o", Conflict::Newer),
        ("v", Conflict::Skip),
        ("r", Conflict::Rename),
    ] {
        let (_t, mut app) = setup();
        press(&mut app, "b C-t C-c");
        set_line(&mut app, "dst");
        press(&mut app, "Enter");
        let fx = press(&mut app, letter);
        assert_eq!(extract(&fx).conflict, conflict, "{letter}");
    }
}

#[test]
fn rename_seq_keeps_both_files() {
    let (t, mut app) = setup();
    let dst = t.path().join("dst");
    fs::write(dst.join("z.dat"), "old").unwrap();
    press(&mut app, "Enter");
    select(&mut app, "z.dat");
    press(&mut app, "t C-c");
    set_line(&mut app, "dst");
    press(&mut app, "Enter");
    let fx = press(&mut app, "r");
    run(&mut app, &fx);
    let all = tree_of(&dst);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(fs::read(dst.join("z.dat")).unwrap(), b"old");
    assert!(all.iter().any(|(_, d)| d.as_deref() == Some("zz")));
}

#[test]
fn alt_c_keeps_the_paths_current_or_relative() {
    let (t, mut app) = setup();
    // The Branch File Window of d: e.txt, f/g.txt, f/h.dat.
    press(&mut app, "Down b C-t");
    let fx = press(&mut app, "A-c");
    assert!(fx.iter().all(|e| !matches!(e, Effect::StartOp(_))));
    assert_eq!(label(&app), "Extract 3 tagged files with paths to:");
    set_line(&mut app, "dst");
    press(&mut app, "Enter");
    assert_eq!(
        kind(&app),
        Some(PromptKind::ExtractPaths {
            mode: tzw_core::app::PathMode::Current
        })
    );
    assert_eq!(label(&app), "Source: Paths are (CURRENT / relative)");
    press(&mut app, "p");
    assert_eq!(label(&app), "Source: Paths are (current / RELATIVE)");
    press(&mut app, "p");
    // Full is not offered.
    let fx = press(&mut app, "f");
    assert!(fx.contains(&Effect::Beep));
    press(&mut app, "Enter");
    assert_eq!(kind(&app), Some(PromptKind::ReplaceMenu));
    let fx = press(&mut app, "Enter");
    run(&mut app, &fx);
    assert_eq!(
        tree_of(&t.path().join("dst")),
        entries(&[
            ("d", None),
            ("d/e.txt", Some("deep")),
            ("d/f", None),
            ("d/f/g.txt", Some("ggg")),
            ("d/f/h.dat", Some("hhhhhh")),
        ])
    );
    // Relative: below d.
    press(&mut app, "C-t A-c");
    set_line(&mut app, "rel");
    press(&mut app, "Enter y r");
    let fx = press(&mut app, "Enter");
    run(&mut app, &fx);
    assert_eq!(
        tree_of(&t.path().join("rel")),
        entries(&[
            ("e.txt", Some("deep")),
            ("f", None),
            ("f/g.txt", Some("ggg")),
            ("f/h.dat", Some("hhhhhh")),
        ])
    );
}

#[test]
fn alt_c_in_a_global_window_starts_at_the_archives_top() {
    let (t, mut app) = setup();
    press(&mut app, "Down Down g");
    select(&mut app, "g.txt");
    press(&mut app, "t A-c");
    set_line(&mut app, "dst");
    press(&mut app, "Enter c");
    let fx = press(&mut app, "Enter");
    run(&mut app, &fx);
    assert_eq!(
        tree_of(&t.path().join("dst")),
        entries(&[
            ("pack", None),
            ("pack/d", None),
            ("pack/d/f", None),
            ("pack/d/f/g.txt", Some("ggg")),
        ])
    );
}

// -- the Directory Window ---------------------------------------------------------

#[test]
fn c_in_the_directory_window_extracts_the_branch_with_its_name() {
    let (t, mut app) = setup();
    // The top: all of it, under the archive's name without .zip.
    let fx = press(&mut app, "c");
    assert!(fx.iter().all(|e| !matches!(e, Effect::StartOp(_))));
    assert_eq!(label(&app), "Extract all of pack.zip to:");
    set_line(&mut app, "dst");
    press(&mut app, "Enter");
    assert_eq!(kind(&app), Some(PromptKind::ReplaceMenu));
    let fx = press(&mut app, "Enter");
    let (plan, _) = run(&mut app, &fx);
    assert_eq!(plan.files, None);
    let mut want = vec![("pack", None), ("pack/d", None), ("pack/d/f", None)];
    for (n, data) in MEMBERS {
        want.push((Box::leak(format!("pack/{n}").into_boxed_str()), Some(data)));
    }
    assert_eq!(tree_of(&t.path().join("dst")), entries(&want));
    // d: its name first.
    press(&mut app, "Down");
    let fx = press(&mut app, "c");
    assert!(fx.iter().all(|e| !matches!(e, Effect::StartOp(_))));
    assert_eq!(label(&app), "Extract d with its branch to:");
    set_line(&mut app, "two");
    press(&mut app, "Enter y");
    let fx = press(&mut app, "Enter");
    run(&mut app, &fx);
    assert_eq!(
        tree_of(&t.path().join("two")),
        entries(&[
            ("d", None),
            ("d/e.txt", Some("deep")),
            ("d/f", None),
            ("d/f/g.txt", Some("ggg")),
            ("d/f/h.dat", Some("hhhhhh")),
        ])
    );
    // Alt-C, Relative: only what is below d.
    press(&mut app, "A-c");
    set_line(&mut app, "three");
    press(&mut app, "Enter y");
    assert!(matches!(kind(&app), Some(PromptKind::ExtractPaths { .. })));
    press(&mut app, "r");
    let fx = press(&mut app, "Enter");
    run(&mut app, &fx);
    assert_eq!(
        tree_of(&t.path().join("three")),
        entries(&[
            ("e.txt", Some("deep")),
            ("f", None),
            ("f/g.txt", Some("ggg")),
            ("f/h.dat", Some("hhhhhh")),
        ])
    );
}

#[test]
fn the_split_screens_other_side_is_the_default() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("dst")).unwrap();
    fs::write(p.join("a.txt"), "aaa").unwrap();
    fs::write(p.join("b.txt"), "bbb").unwrap();
    make_archive(p, "pack.zip", Format::Zip);
    let mut app = App::new(logged(p));
    press(&mut app, "F8 Tab Down Tab Enter Down Down S-F5");
    assert!(app.in_archive());
    press(&mut app, "c");
    assert_eq!(line(&app), p.join("dst").display().to_string());
}

// -- hostile archives -------------------------------------------------------------

fn octal(field: &mut [u8], v: u64) {
    let w = field.len() - 1;
    let s = format!("{v:0w$o}");
    field[..w].copy_from_slice(s.as_bytes());
    field[w] = 0;
}

fn tar_header(name: &[u8], typeflag: u8, size: u64, link: &[u8]) -> Vec<u8> {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name);
    octal(&mut h[100..108], 0o644);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], size);
    octal(&mut h[136..148], 1_600_000_000);
    h[156] = typeflag;
    h[157..157 + link.len()].copy_from_slice(link);
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    h.to_vec()
}

fn tar_member(name: &[u8], typeflag: u8, data: &[u8], link: &[u8]) -> Vec<u8> {
    let mut v = tar_header(name, typeflag, data.len() as u64, link);
    v.extend_from_slice(data);
    v.resize(v.len().div_ceil(512) * 512, 0);
    v
}

fn tar_of(members: &[Vec<u8>]) -> Vec<u8> {
    let mut v: Vec<u8> = members.concat();
    v.extend_from_slice(&[0u8; 1024]);
    v
}

#[test]
fn a_hostile_archive_writes_nothing_outside_the_destination() {
    let t = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let abs = outside.path().join("abs.txt");
    let bytes = tar_of(&[
        tar_member(b"../evil.txt", b'0', b"x", b""),
        tar_member(abs.as_os_str().as_encoded_bytes(), b'0', b"x", b""),
        tar_member(b"a/../../evil2.txt", b'0', b"x", b""),
        tar_member(b"ok/link", b'2', b"", b"../../.."),
        tar_member(b"ok/link/escape.txt", b'0', b"x", b""),
        tar_member(b"ok/hard", b'1', b"", b"../../x"),
        tar_member(b"ok/fifo", b'6', b"", b""),
        tar_member(b"ok/file", b'0', b"first", b""),
        tar_member(b"ok/file", b'0', b"last", b""),
    ]);
    fs::create_dir(t.path().join("dst")).unwrap();
    fs::write(t.path().join("evil.tar"), bytes).unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter");
    select(&mut app, "evil.tar");
    press(&mut app, "S-F5");
    assert!(app.in_archive(), "{:?}", app.message());
    let before = snapshot(t.path());
    let outside_before = snapshot(outside.path());
    press(&mut app, "c");
    set_line(&mut app, "dst");
    press(&mut app, "Enter");
    let fx = press(&mut app, "Enter");
    run(&mut app, &fx);
    // Only dst changed, and in it only the safe regular file.
    let after = snapshot(t.path());
    let new: Vec<&(PathBuf, Vec<u8>)> = after.difference(&before).collect();
    for (p, _) in &new {
        assert!(p.starts_with(t.path().join("dst")), "{p:?}");
    }
    assert_eq!(snapshot(outside.path()), outside_before);
    assert!(!t.path().parent().unwrap().join("evil.txt").exists());
    assert!(!t.path().parent().unwrap().join("evil2.txt").exists());
    let dst = t.path().join("dst/evil");
    assert_eq!(fs::read(dst.join("ok/file")).unwrap(), b"last");
    for n in ["ok/hard", "ok/fifo"] {
        assert!(fs::symlink_metadata(dst.join(n)).is_err(), "{n}");
    }
    // ok/link is the directory of ok/link/escape.txt, never the link.
    assert!(fs::symlink_metadata(dst.join("ok/link")).unwrap().is_dir());
    assert_eq!(fs::read(dst.join("ok/link/escape.txt")).unwrap(), b"x");
    let msg = app.message().unwrap().to_string();
    assert!(msg.contains("unsafe name"), "{msg}");
    assert!(msg.contains("skipped"), "{msg}");
}

// -- cancel, failures, a full disk ------------------------------------------------

#[test]
fn a_cancelled_extraction_keeps_the_archive_open() {
    let (t, mut app) = setup();
    press(&mut app, "c");
    set_line(&mut app, "dst");
    press(&mut app, "Enter");
    let fx = press(&mut app, "Enter");
    let cancel = CancelToken::default();
    cancel.cancel();
    run_with(&mut app, &fx, &cancel);
    assert!(app.in_archive());
    assert!(!app.is_busy());
    assert!(tree_of(&t.path().join("dst")).is_empty());
    let msg = app.message().unwrap_or_default().to_lowercase();
    assert!(
        msg.contains("abort") || msg.contains("cancel") || msg.contains("stop"),
        "{msg}"
    );
    // The archive still works, the real tree comes back as it was.
    press(&mut app, "Esc");
    assert!(!app.in_archive());
    assert_eq!(highlighted(&app), "pack.zip");
}

#[test]
fn a_damaged_archive_reports_the_failure() {
    let (t, mut app) = setup();
    press(&mut app, "Enter");
    select(&mut app, "in.txt");
    press(&mut app, "c");
    set_line(&mut app, "dst");
    let fx = press(&mut app, "Enter");
    fs::write(t.path().join("pack.zip"), b"garbage").unwrap();
    run(&mut app, &fx);
    assert!(tree_of(&t.path().join("dst")).is_empty());
    let msg = app.message().unwrap().to_string();
    assert!(msg.contains("failed") || msg.contains("Cannot"), "{msg}");
    assert!(app.in_archive());
}

#[test]
fn no_space_left_writes_no_partial_file() {
    let t = tempfile::tempdir().unwrap();
    let archive = make_archive(t.path(), "pack.zip", Format::Zip);
    let dest = t.path().join("out");
    let plan = ExtractPlan {
        archive,
        picks: vec![Pick {
            member: "d/f/h.dat".into(),
            target: "h.dat".into(),
        }],
        dest: dest.clone(),
        conflict: Conflict::Ask,
        files: Some(1),
        purpose: ExtractPurpose::Copy,
        // Fewer bytes than the member has: as if the disk were full.
        max_bytes: Some(3),
        same_name: Vec::new(),
    };
    let mut tree = logged(t.path());
    let report = run_request(
        &mut tree,
        &OpRequest::Extract(plan),
        &CancelToken::default(),
        &mut |_| {},
    );
    assert_eq!(report.done, 0);
    assert!(!report.failed.is_empty(), "{report:?}");
    assert!(tree_of(&dest).is_empty());
}

// -- a log while the prompt is open, Browse -----------------------------------------

#[test]
fn a_log_during_the_prompt_does_not_cancel_it() {
    let (t, mut app) = setup();
    press(&mut app, "Enter");
    select(&mut app, "in.txt");
    press(&mut app, "c");
    set_line(&mut app, "dst");
    fs::write(t.path().join("new.txt"), "n").unwrap();
    let root = app.real_tree().root();
    assert!(app.install_log(root, logged(t.path())));
    assert_eq!(kind(&app), Some(PromptKind::OpDest));
    assert_eq!(line(&app), "dst");
    let fx = press(&mut app, "Enter");
    run(&mut app, &fx);
    assert_eq!(fs::read(t.path().join("dst/in.txt")).unwrap(), b"inside");
    press(&mut app, "Esc Esc");
    assert!(!app.in_archive());
    assert!(app
        .visible_files()
        .iter()
        .any(|r| app.tree().files(r.dir)[r.idx].name == "new.txt"));
}

#[test]
fn f2_browses_the_disk_and_takes_a_directory() {
    let (t, mut app) = setup();
    press(&mut app, "Enter");
    select(&mut app, "in.txt");
    press(&mut app, "c");
    set_line(&mut app, "");
    press(&mut app, "F2");
    assert!(app.browse().is_some());
    // The window shows the disk.
    assert_eq!(app.tree().path(app.tree().root()), t.path());
    assert_eq!(app.real_tree().path(app.real_tree().root()), t.path());
    let path = app.browse_path().unwrap();
    assert!(path.starts_with(t.path()), "{path:?}");
    // A log arriving meanwhile goes to the tree shown.
    let root = app.real_tree().root();
    assert!(app.install_log(root, logged(t.path())));
    assert!(app.browse().is_some());
    // Down to dst (a.txt, b.txt are files; dst is the only directory).
    press(&mut app, "Home Down");
    assert_eq!(app.browse_path().unwrap(), t.path().join("dst"));
    press(&mut app, "Enter");
    assert!(app.browse().is_none());
    assert_eq!(kind(&app), Some(PromptKind::OpDest));
    assert_eq!(line(&app), t.path().join("dst").display().to_string());
    // The archive's tree is back.
    assert_eq!(highlighted(&app), "in.txt");
    let fx = press(&mut app, "Enter");
    run(&mut app, &fx);
    assert_eq!(fs::read(t.path().join("dst/in.txt")).unwrap(), b"inside");
    // Esc in the Browse Window closes only it.
    press(&mut app, "c");
    press(&mut app, "F2 Esc");
    assert!(app.browse().is_none());
    assert_eq!(kind(&app), Some(PromptKind::OpDest));
    assert_eq!(highlighted(&app), "in.txt");
}

// -- V and O -------------------------------------------------------------------------

#[test]
fn v_views_a_read_only_copy_that_goes_with_the_viewer() {
    let (t, mut app) = setup();
    press(&mut app, "Enter");
    select(&mut app, "z.dat");
    let fx = press(&mut app, "v");
    let (plan, after) = run(&mut app, &fx);
    assert!(after.is_empty());
    assert_eq!(plan.purpose, ExtractPurpose::View);
    assert!(plan
        .max_bytes
        .is_some_and(|m| m <= tzw_core::app::MEMBER_CAP));
    let v = app.viewer().expect("the viewer");
    assert!(v.is_member());
    assert_eq!(v.shown_path(), t.path().join("pack.zip/z.dat"));
    let copy = v.path().to_path_buf();
    assert_eq!(copy, plan.dest.join("z.dat"));
    assert!(!copy.starts_with(t.path()));
    assert_eq!(fs::read(&copy).unwrap(), b"zz");
    assert_eq!(fs::metadata(&copy).unwrap().permissions().mode() & 0o222, 0);
    let dir_mode = fs::metadata(&plan.dest).unwrap().permissions().mode();
    assert_eq!(dir_mode & 0o777, 0o700);
    // Not a tag taken, nothing written next to the archive.
    assert!(tree_of(&t.path().join("dst")).is_empty());
    press(&mut app, "Esc");
    assert!(app.viewer().is_none());
    assert!(!plan.dest.exists());
}

#[test]
fn v_refuses_to_edit_the_copy() {
    let (_t, mut app) = setup();
    press(&mut app, "Enter");
    select(&mut app, "in.txt");
    let fx = press(&mut app, "v");
    let (plan, _) = run(&mut app, &fx);
    // Hex mode, then E.
    press(&mut app, "h e");
    let v = app.viewer().unwrap();
    assert!(!v.is_editing());
    let msg = v.message().unwrap_or_default().to_string();
    assert!(msg.contains("member of an archive"), "{msg}");
    assert_eq!(fs::read(plan.dest.join("in.txt")).unwrap(), b"inside");
    // Leaving the archive closes the viewer and removes the copy.
    assert!(app.leave_archive());
    assert!(app.viewer().is_none());
    assert!(!plan.dest.exists());
}

#[test]
fn a_failed_view_removes_its_copy() {
    let (t, mut app) = setup();
    press(&mut app, "Enter");
    select(&mut app, "in.txt");
    let fx = press(&mut app, "v");
    fs::write(t.path().join("pack.zip"), b"garbage").unwrap();
    let (plan, _) = run(&mut app, &fx);
    assert!(app.viewer().is_none());
    assert!(!plan.dest.exists());
    assert!(app.message().is_some());
    // And a cancelled one.
    make_archive(t.path(), "pack2.zip", Format::Zip);
    fs::rename(t.path().join("pack2.zip"), t.path().join("pack.zip")).unwrap();
    // A new archive: read again first (F3), the highlight stays.
    press(&mut app, "F3");
    assert_eq!(highlighted(&app), "in.txt");
    let fx = press(&mut app, "v");
    let cancel = CancelToken::default();
    cancel.cancel();
    let (plan, _) = run_with(&mut app, &fx, &cancel);
    assert!(app.viewer().is_none());
    assert!(!plan.dest.exists());
}

#[test]
fn o_opens_a_copy_kept_until_the_archive_is_left() {
    let (t, mut app) = setup();
    press(&mut app, "Enter");
    select(&mut app, "in.txt");
    let fx = press(&mut app, "o");
    let (plan, after) = run(&mut app, &fx);
    assert_eq!(plan.purpose, ExtractPurpose::Open);
    let copy = plan.dest.join("in.txt");
    match after.as_slice() {
        [Effect::Launch(req)] => {
            assert_eq!(req.kind, LaunchKind::Open);
            assert_eq!(req.files, std::slice::from_ref(&copy));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(fs::read(&copy).unwrap(), b"inside");
    assert_eq!(fs::metadata(&copy).unwrap().permissions().mode() & 0o222, 0);
    // Ctrl-O (the tagged files) is not offered.
    let fx = press(&mut app, "C-o");
    assert!(fx.contains(&Effect::Beep));
    assert!(copy.exists());
    press(&mut app, "Esc Esc");
    assert!(!app.in_archive());
    assert!(!plan.dest.exists());
    assert!(!t.path().join("in.txt").exists());
}

#[test]
fn the_end_of_the_program_removes_every_copy() {
    let (_t, mut app) = setup();
    press(&mut app, "Enter");
    select(&mut app, "in.txt");
    let fx = press(&mut app, "o");
    let (opened, _) = run(&mut app, &fx);
    let fx = press(&mut app, "v");
    let (viewed, _) = run(&mut app, &fx);
    assert!(opened.dest.exists() && viewed.dest.exists());
    app.remove_member_copies();
    assert!(app.viewer().is_none());
    assert!(!opened.dest.exists());
    assert!(!viewed.dest.exists());
}

#[test]
fn members_over_the_size_cap_are_not_copied() {
    let t = tempfile::tempdir().unwrap();
    let size = tzw_core::app::MEMBER_CAP + 1;
    let p = t.path().join("big.tar");
    let mut head = tar_header(b"big.bin", b'0', size, b"");
    head.extend(tar_header(b"small", b'0', 0, b""));
    fs::write(&p, &head[..512]).unwrap();
    // The data as a hole: nothing is written to the disk.
    let f = fs::OpenOptions::new().write(true).open(&p).unwrap();
    let data_end = 512 + size.div_ceil(512) * 512;
    f.set_len(data_end + 512 + 1024).unwrap();
    use std::os::unix::fs::FileExt;
    f.write_all_at(&head[512..], data_end).unwrap();
    drop(f);
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter S-F5");
    assert!(app.in_archive(), "{:?}", app.message());
    press(&mut app, "Enter");
    select(&mut app, "big.bin");
    for k in ["v", "o"] {
        let fx = press(&mut app, k);
        assert!(fx.contains(&Effect::Beep), "{fx:?}");
        assert!(fx.iter().all(|e| !matches!(e, Effect::StartOp(_))));
        let msg = app.message().unwrap();
        assert!(msg.contains("larger than 256 MiB"), "{msg}");
    }
}

// -- review fixes --------------------------------------------------------------------

/// An archive with `members` (name, data), open in its Directory Window.
fn open_with(members: &[(&str, &[u8])]) -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let src = tempfile::tempdir().unwrap();
    let mut pairs = Vec::new();
    for (n, data) in members {
        let p = src.path().join(n);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, data).unwrap();
        pairs.push((p, PathBuf::from(n)));
    }
    fs::create_dir(t.path().join("dst")).unwrap();
    let out = t.path().join("pack.zip");
    tzw_archive::create(Format::Zip, &out, &pairs, &tzw_archive::NoCancel).unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter");
    select(&mut app, "pack.zip");
    press(&mut app, "S-F5");
    assert!(app.in_archive());
    (t, app)
}

#[test]
fn a_nested_archive_stays_a_read_only_member_in_every_mode() {
    let inner = tempfile::tempdir().unwrap();
    let zip = make_archive(inner.path(), "inner.zip", Format::Zip);
    let (t, mut app) = open_with(&[("inner.zip", &fs::read(zip).unwrap())]);
    press(&mut app, "Enter");
    let fx = press(&mut app, "v");
    let (plan, _) = run(&mut app, &fx);
    let shown = t.path().join("pack.zip/inner.zip");
    let v = app.viewer().unwrap();
    assert!(v.is_member());
    assert_eq!(v.shown_path(), shown);
    // H: the archive file itself in Hex mode, still the member.
    press(&mut app, "h");
    let v = app.viewer().unwrap();
    assert!(v.is_member());
    assert_eq!(v.shown_path(), shown);
    press(&mut app, "e");
    let v = app.viewer().unwrap();
    assert!(!v.is_editing());
    let msg = v.message().unwrap_or_default().to_string();
    assert!(msg.contains("member of an archive"), "{msg}");
    press(&mut app, "Esc");
    assert!(app.viewer().is_none());
    assert!(!plan.dest.exists());
}

#[test]
fn current_into_a_file_of_the_first_levels_name_is_refused_before_the_job() {
    let (t, mut app) = setup();
    fs::write(t.path().join("dst/pack"), "a file").unwrap();
    press(&mut app, "c");
    set_line(&mut app, "dst");
    press(&mut app, "Enter");
    let fx = press(&mut app, "y");
    assert!(
        fx.iter().all(|e| !matches!(e, Effect::StartOp(_))),
        "{fx:?}"
    );
    assert!(fx.contains(&Effect::Beep));
    let msg = app.message().unwrap();
    assert!(msg.contains("exists and is not a directory"), "{msg}");
    assert_eq!(fs::read(t.path().join("dst/pack")).unwrap(), b"a file");
}

#[test]
fn a_member_never_replaces_the_open_archive() {
    let (t, mut app) = open_with(&[("pack.zip", b"not the archive"), ("x", b"x")]);
    let before = fs::read(t.path().join("pack.zip")).unwrap();
    // C on the member, into the archive's directory, Y at "File exists".
    press(&mut app, "Enter");
    select(&mut app, "pack.zip");
    press(&mut app, "c");
    set_line(&mut app, &t.path().display().to_string());
    press(&mut app, "Enter");
    assert_eq!(kind(&app), Some(PromptKind::FileExists));
    let fx = press(&mut app, "y");
    assert!(
        fx.iter().all(|e| !matches!(e, Effect::StartOp(_))),
        "{fx:?}"
    );
    let msg = app.message().unwrap();
    assert!(msg.contains("over the archive itself"), "{msg}");
    // Relative from the top: the branch holds it too.
    press(&mut app, "Esc A-c");
    set_line(&mut app, &t.path().display().to_string());
    press(&mut app, "Enter r");
    let fx = press(&mut app, "y");
    assert!(
        fx.iter().all(|e| !matches!(e, Effect::StartOp(_))),
        "{fx:?}"
    );
    assert!(app.message().unwrap().contains("over the archive itself"));
    assert_eq!(fs::read(t.path().join("pack.zip")).unwrap(), before);
    assert!(app.in_archive());
}

#[test]
fn tagged_files_of_one_name_are_extracted_once_and_reported() {
    let (t, mut app) = open_with(&[("p/f", b"first"), ("q/f", b"second")]);
    press(&mut app, "b C-t C-c");
    set_line(&mut app, "dst");
    press(&mut app, "Enter");
    let fx = press(&mut app, "y");
    let (plan, _) = run(&mut app, &fx);
    assert_eq!(plan.picks.len(), 1);
    assert_eq!(plan.same_name, [PathBuf::from("q/f")]);
    assert_eq!(fs::read(t.path().join("dst/f")).unwrap(), b"first");
    let msg = app.message().unwrap();
    assert!(
        msg.starts_with("1 extracted, 1 skipped (1 another tagged file has its name)"),
        "{msg}"
    );
    // The skipped one keeps its tag, the extracted one lost it.
    let tagged: Vec<PathBuf> = (app.visible_files().iter())
        .filter(|r| app.tree().is_tagged(&app.tree().files(r.dir)[r.idx]))
        .map(|r| app.archive_member(*r).unwrap())
        .collect();
    assert_eq!(tagged, [PathBuf::from("q/f")]);
}

#[test]
fn an_extraction_that_stops_counts_only_files() {
    let t = tempfile::tempdir().unwrap();
    let archive = t.path().join("d.tar");
    let bytes = tar_of(&[
        tar_member(b"d/", b'5', b"", b""),
        tar_member(b"d/a", b'0', b"aaaa", b""),
        tar_member(b"d/b", b'0', b"bbbbbbbbbb", b""),
    ]);
    fs::write(&archive, bytes).unwrap();
    let dest = t.path().join("out");
    let plan = ExtractPlan {
        archive,
        picks: vec![Pick {
            member: "".into(),
            target: "".into(),
        }],
        dest: dest.clone(),
        conflict: Conflict::Ask,
        files: None,
        purpose: ExtractPurpose::Copy,
        max_bytes: Some(6),
        same_name: Vec::new(),
    };
    let mut tree = logged(t.path());
    let report = run_request(
        &mut tree,
        &OpRequest::Extract(plan),
        &CancelToken::default(),
        &mut |_| {},
    );
    assert!(!report.failed.is_empty(), "{report:?}");
    // d/a was written; the directory d is not a file extracted.
    assert_eq!(report.done, 1, "{report:?}");
    assert_eq!(fs::read(dest.join("d/a")).unwrap(), b"aaaa");
}

/// Extraction into a directory of the real tree: its tags stay, the new
/// files are listed after leaving the archive.
#[test]
fn the_destination_is_read_again_keeping_its_tags() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::write(p.join("a.txt"), "aaa").unwrap();
    fs::write(p.join("b.txt"), "bbb").unwrap();
    make_archive(p, "pack.zip", Format::Zip);
    let mut app = App::new(logged(p));
    press(&mut app, "Enter");
    select(&mut app, "b.txt");
    press(&mut app, "t");
    select(&mut app, "pack.zip");
    press(&mut app, "S-F5 A-c");
    set_line(&mut app, &p.display().to_string());
    press(&mut app, "Enter r");
    let fx = press(&mut app, "Enter");
    run(&mut app, &fx);
    assert!(
        app.message().unwrap().starts_with("6 extracted"),
        "{:?}",
        app.message()
    );
    press(&mut app, "Esc");
    assert!(!app.in_archive());
    assert!(is_tagged(&app, "b.txt"));
    assert!(!is_tagged(&app, "a.txt"));
    assert!(app
        .visible_files()
        .iter()
        .any(|r| app.tree().files(r.dir)[r.idx].name == "in.txt"));
    let real = app.tree();
    let d = real.find_dir(&p.join("d")).expect("the new directory");
    assert!(real.files(d).iter().any(|f| f.name == "e.txt"));
    // Again: everything exists, nothing replaced, the conflicts said.
    fs::write(p.join("in.txt"), "mine").unwrap();
    press(&mut app, "S-F5 A-c");
    set_line(&mut app, &p.display().to_string());
    press(&mut app, "Enter r");
    let fx = press(&mut app, "Enter");
    run(&mut app, &fx);
    let msg = app.message().unwrap();
    assert!(msg.starts_with("0 extracted, 6 conflicts"), "{msg}");
    assert_eq!(fs::read(p.join("in.txt")).unwrap(), b"mine");
}

/// Every member gets a Start and an End event under its archive path;
/// the checking notes only an End.
#[test]
fn extraction_sends_a_pair_per_member() {
    let (t, mut app) = setup();
    press(&mut app, "c");
    set_line(&mut app, "dst");
    press(&mut app, "Enter");
    let fx = press(&mut app, "Enter");
    let req = OpRequest::Extract(extract(&fx));
    let mut tree = app.take_tree_for_job(&req);
    let mut events = Vec::new();
    let report = run_request(&mut tree, &req, &CancelToken::default(), &mut |p| {
        events.push((p.path.clone(), p.phase));
    });
    app.finish_job(tree, &report, false);
    let archive = t.path().join("pack.zip");
    let members: Vec<&(PathBuf, tzw_core::ops::Phase)> = events
        .iter()
        .filter(|(p, _)| p.starts_with(&archive))
        .collect();
    assert_eq!(members.len(), 2 * MEMBERS.len(), "{events:?}");
    for pair in members.chunks(2) {
        assert_eq!(pair[0].0, pair[1].0);
        assert_eq!(pair[0].1, tzw_core::ops::Phase::Start);
        assert!(matches!(pair[1].1, tzw_core::ops::Phase::End { .. }));
    }
    for (_, phase) in events.iter().filter(|(p, _)| !p.starts_with(&archive)) {
        assert!(matches!(phase, tzw_core::ops::Phase::End { untag: false }));
    }
}

// -- the archive changed since it was read --------------------------------------------

/// Ways the archive file can change after it was opened.
fn change(path: &Path, how: &str) {
    match how {
        "replaced" => {
            let tmp = path.with_extension("new");
            make_archive(path.parent().unwrap(), "x.zip", Format::Zip);
            fs::rename(path.parent().unwrap().join("x.zip"), &tmp).unwrap();
            fs::rename(&tmp, path).unwrap();
        }
        "modified" => {
            // Same size and inode, another time.
            let f = fs::OpenOptions::new().write(true).open(path).unwrap();
            let t = fs::metadata(path).unwrap().modified().unwrap();
            f.set_modified(t + std::time::Duration::from_secs(7))
                .unwrap();
        }
        "truncated" => {
            let f = fs::OpenOptions::new().write(true).open(path).unwrap();
            let len = f.metadata().unwrap().len();
            f.set_len(len / 2).unwrap();
        }
        "deleted" => fs::remove_file(path).unwrap(),
        _ => unreachable!(),
    }
}

const CHANGES: [&str; 4] = ["replaced", "modified", "truncated", "deleted"];

fn refused(app: &App, fx: &[Effect]) {
    assert!(fx.contains(&Effect::Beep), "{fx:?}");
    assert!(
        fx.iter().all(|e| !matches!(e, Effect::StartOp(_))),
        "{fx:?}"
    );
    assert_eq!(app.message(), Some(tzw_core::app::ARCHIVE_CHANGED));
    assert!(app.prompt().is_none());
}

#[test]
fn every_extraction_refuses_a_changed_archive() {
    for how in CHANGES {
        for keys in [
            "Enter c",
            "Enter C-t C-c",
            "Enter C-t A-c",
            "c",
            "A-c",
            "Enter v",
            "Enter o",
        ] {
            let (t, mut app) = setup();
            let archive = t.path().join("pack.zip");
            change(&archive, how);
            let fx = press(&mut app, keys);
            refused(&app, &fx);
            assert!(tree_of(&t.path().join("dst")).is_empty(), "{how} {keys}");
            assert!(app.in_archive());
        }
    }
}

#[test]
fn a_change_while_the_prompt_is_open_is_refused_at_the_end() {
    for how in CHANGES {
        let (t, mut app) = setup();
        press(&mut app, "Enter C-t C-c");
        set_line(&mut app, "dst");
        press(&mut app, "Enter");
        assert_eq!(kind(&app), Some(PromptKind::ReplaceMenu));
        change(&t.path().join("pack.zip"), how);
        let fx = press(&mut app, "y");
        refused(&app, &fx);
        assert!(tree_of(&t.path().join("dst")).is_empty(), "{how}");
    }
}

#[test]
fn f3_takes_the_changed_archive_as_the_new_one() {
    for how in ["replaced", "modified"] {
        let (t, mut app) = setup();
        change(&t.path().join("pack.zip"), how);
        press(&mut app, "Enter");
        select(&mut app, "in.txt");
        let fx = press(&mut app, "c");
        refused(&app, &fx);
        press(&mut app, "F3");
        assert_eq!(highlighted(&app), "in.txt");
        press(&mut app, "c");
        set_line(&mut app, "dst");
        let fx = press(&mut app, "Enter");
        run(&mut app, &fx);
        assert_eq!(
            fs::read(t.path().join("dst/in.txt")).unwrap(),
            b"inside",
            "{how}"
        );
        // V too.
        let fx = press(&mut app, "v");
        let (plan, _) = run(&mut app, &fx);
        assert!(app.viewer().is_some(), "{how}");
        press(&mut app, "Esc");
        assert!(!plan.dest.exists());
    }
}
