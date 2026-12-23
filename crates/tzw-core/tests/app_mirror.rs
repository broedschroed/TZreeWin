// SPDX-License-Identifier: GPL-3.0-or-later

//! Mirror (Alt-M in the Directory Window): copying the logged part of a
//! branch.

mod common;

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;
use std::time::{Duration, SystemTime};

use common::*;
use tzw_core::app::{App, Effect, PromptKind};
use tzw_core::dirops::{self, DirAction, DirOp};
use tzw_core::ops::Conflict;
use tzw_core::tree::CancelToken;

/// root/{out/, src/{new.txt, old.txt, same.txt, sub/{s.txt, empty/}}}
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    make(
        t.path(),
        &[
            "out/",
            "src/new.txt",
            "src/old.txt",
            "src/same.txt",
            "src/sub/s.txt",
            "src/sub/empty/",
        ],
    );
    let app = app_on(t.path());
    (t, app)
}

/// Alt-M to `text`, "Relative" paths, `keys` in the prompt before Enter.
fn mirror_with(app: &mut App, text: &str, keys: &str) -> Vec<Effect> {
    press(app, "A-m");
    set_line(app, text);
    press(app, keys);
    let mut fx = press(app, "Enter");
    if app.prompt().map(|p| p.kind) == Some(PromptKind::MakePath) {
        fx = press(app, "y");
    }
    if matches!(
        app.prompt().map(|p| p.kind),
        Some(PromptKind::SourcePaths { .. })
    ) {
        fx = press(app, "r");
    }
    fx
}

fn mirror(app: &mut App, text: &str) {
    let fx = mirror_with(app, text, "");
    run_effects(app, fx);
}

fn message(app: &App) -> String {
    app.message().unwrap_or_default().to_string()
}

fn label(app: &App) -> String {
    app.prompt().map(|p| p.label()).unwrap_or_default()
}

fn stamp(p: &Path, secs: u64) {
    fs::OpenOptions::new()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap()
}

const BRANCH: [&str; 6] = [
    "new.txt",
    "old.txt",
    "same.txt",
    "sub/",
    "sub/empty/",
    "sub/s.txt",
];

#[test]
fn mirror_copies_the_contents_with_empty_directories() {
    let (t, mut app) = sample();
    stamp(&t.path().join("src/sub/s.txt"), 1_000_000_000);
    go(&mut app, "src");
    mirror(&mut app, "../out/m");
    let m = t.path().join("out/m");
    assert_eq!(disk(&m), BRANCH, "{}", message(&app));
    assert_eq!(read(&m.join("sub/s.txt")), "src/sub/s.txt");
    assert_eq!(
        fs::metadata(m.join("sub/s.txt"))
            .unwrap()
            .modified()
            .unwrap(),
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)
    );
    assert!(message(&app).contains("4 copied"), "{}", message(&app));
    assert_eq!(app.cursor().dir, find(&app, "src").unwrap());
    let out = find(&app, "out/m").expect("shown in the tree");
    assert!(app.tree().parent(out).is_some());
}

#[test]
fn mirror_offers_full_current_and_relative() {
    // Current is preselected: Enter Enter keeps the branch's own name.
    for (key, sub) in [("r", ""), ("c", "src"), ("Enter", "src")] {
        let (t, mut app) = sample();
        go(&mut app, "src");
        press(&mut app, "A-m");
        set_line(&mut app, "../out");
        press(&mut app, "Enter");
        assert!(
            label(&app).starts_with("Source: Paths are (full / CURRENT"),
            "{}",
            label(&app)
        );
        act(&mut app, key);
        assert_eq!(disk(&t.path().join("out").join(sub)), BRANCH, "{key}");
    }
    let (t, mut app) = sample();
    go(&mut app, "src");
    press(&mut app, "A-m");
    set_line(&mut app, "../out");
    press(&mut app, "Enter");
    act(&mut app, "f");
    let full = t
        .path()
        .join("out")
        .join(t.path().join("src").strip_prefix("/").unwrap());
    assert_eq!(disk(&full), BRANCH);
}

/// The destination has an older `old.txt`, a newer `new.txt`, a
/// `same.txt` with the source's time but other content, and more.
fn with_destination(t: &Path) {
    make(t, &["out/extra.txt", "out/sub/mine/x.txt"]);
    for (name, src_time, dst_time) in [
        ("old.txt", 2_000, 1_000),
        ("new.txt", 1_000, 2_000),
        ("same.txt", 1_500, 1_500),
    ] {
        fs::write(t.join("out").join(name), "destination").unwrap();
        stamp(&t.join("src").join(name), src_time);
        stamp(&t.join("out").join(name), dst_time);
    }
}

#[test]
fn the_replace_options() {
    // F4 presses, the label, which of old/new/same were replaced.
    for (keys, name, replaced) in [
        ("", "Older", [true, false, false]),
        ("F4", "Diff", [true, true, true]),
        ("F4 F4", "Always", [true, true, true]),
        ("F4 F4 F4", "neVer", [false, false, false]),
        ("F4 F4 F4 F4", "Older", [true, false, false]),
    ] {
        let (t, _) = sample();
        with_destination(t.path());
        let mut app = app_on(t.path());
        go(&mut app, "src");
        press(&mut app, "A-m");
        press(&mut app, keys);
        assert!(label(&app).contains(name), "{keys}: {}", label(&app));
        press(&mut app, "Esc");
        let fx = mirror_with(&mut app, "../out", keys);
        run_effects(&mut app, fx);
        for (file, yes) in ["old.txt", "new.txt", "same.txt"].iter().zip(replaced) {
            let content = read(&t.path().join("out").join(file));
            let expected = if yes {
                format!("src/{file}")
            } else {
                "destination".into()
            };
            assert_eq!(content, expected, "{name} {file}");
        }
        // Only there: never touched.
        assert_eq!(read(&t.path().join("out/extra.txt")), "out/extra.txt");
        assert_eq!(
            read(&t.path().join("out/sub/mine/x.txt")),
            "out/sub/mine/x.txt"
        );
        assert_eq!(read(&t.path().join("out/sub/s.txt")), "src/sub/s.txt");
    }
}

#[test]
fn diff_leaves_a_file_with_the_same_size_and_time() {
    let (t, _) = sample();
    make(t.path(), &["out/same.txt"]);
    fs::write(t.path().join("out/same.txt"), "SRC/SAME.TXT").unwrap();
    stamp(&t.path().join("out/same.txt"), 1_000);
    stamp(&t.path().join("src/same.txt"), 1_000);
    let mut app = app_on(t.path());
    go(&mut app, "src");
    let fx = mirror_with(&mut app, "../out", "F4");
    run_effects(&mut app, fx);
    assert_eq!(read(&t.path().join("out/same.txt")), "SRC/SAME.TXT");
}

#[test]
fn links_are_copied_as_links_and_never_written_through() {
    let (t, _) = sample();
    let outside = tempfile::tempdir().unwrap();
    make(outside.path(), &["precious.txt", "dir/"]);
    symlink(outside.path(), t.path().join("src/link")).unwrap();
    // Destination links where the source has a file and a directory.
    symlink(
        outside.path().join("precious.txt"),
        t.path().join("out/old.txt"),
    )
    .unwrap();
    symlink(outside.path().join("dir"), t.path().join("out/sub")).unwrap();
    let before = disk(outside.path());
    let mut app = app_on(t.path());
    go(&mut app, "src");
    let fx = mirror_with(&mut app, "../out", "F4 F4"); // Always
    let report = run_effects(&mut app, fx).unwrap();
    assert_eq!(disk(outside.path()), before);
    assert_eq!(read(&outside.path().join("precious.txt")), "precious.txt");
    assert_eq!(
        fs::read_link(t.path().join("out/link")).unwrap(),
        outside.path()
    );
    // The link itself was replaced, as chosen; the directory link stays.
    assert!(fs::symlink_metadata(t.path().join("out/old.txt"))
        .unwrap()
        .is_file());
    assert!(fs::symlink_metadata(t.path().join("out/sub"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(report.failed.len(), 1, "{}", message(&app));
}

#[test]
fn a_file_and_a_directory_are_never_exchanged() {
    let (t, _) = sample();
    make(t.path(), &["out/old.txt/keep.txt"]);
    fs::write(t.path().join("out/sub"), "a file").unwrap();
    let mut app = app_on(t.path());
    go(&mut app, "src");
    let fx = mirror_with(&mut app, "../out", "F4 F4");
    let report = run_effects(&mut app, fx).unwrap();
    assert_eq!(report.failed.len(), 2, "{}", message(&app));
    assert_eq!(
        read(&t.path().join("out/old.txt/keep.txt")),
        "out/old.txt/keep.txt"
    );
    assert_eq!(read(&t.path().join("out/sub")), "a file");
}

#[test]
fn a_destination_inside_the_source_is_refused() {
    let (t, _) = sample();
    symlink(t.path().join("src/sub"), t.path().join("out/in")).unwrap();
    let before = disk(t.path());
    let mut app = app_on(t.path());
    go(&mut app, "src");
    for text in [".", "sub", "sub/new/er", "../out/in", "../out/in/x"] {
        press(&mut app, "A-m");
        set_line(&mut app, text);
        let fx = press(&mut app, "Enter");
        assert!(app.prompt().is_none(), "{text}");
        assert!(
            !fx.iter().any(|e| matches!(e, Effect::StartOp(_))),
            "{text}"
        );
        assert!(
            message(&app).contains("inside"),
            "{text}: {}",
            message(&app)
        );
    }
    // "Current" paths into the parent: the source itself.
    press(&mut app, "A-m");
    set_line(&mut app, "..");
    press(&mut app, "Enter");
    act(&mut app, "c");
    assert!(message(&app).contains("1 failed"), "{}", message(&app));
    assert_eq!(disk(t.path()), before);
}

#[test]
fn a_file_of_the_source_is_never_replaced() {
    // Mirroring a/b into a, where b has its own b/x: a/b/x is a source
    // file and also the destination of b/b/x.
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/b/x", "a/b/b/x", "a/b/b/y"]);
    let mut app = app_on(t.path());
    go(&mut app, "a/b");
    let fx = mirror_with(&mut app, "..", "F4 F4");
    run_effects(&mut app, fx);
    assert_eq!(read(&t.path().join("a/b/x")), "a/b/x");
    assert_eq!(read(&t.path().join("a/b/b/x")), "a/b/b/x");
    assert_eq!(read(&t.path().join("a/b/b/y")), "a/b/b/y");
}

#[test]
fn only_logged_directories_are_copied_and_the_prompt_says_so() {
    let (t, _) = sample();
    let mut app = App::new(logged(t.path(), false));
    go(&mut app, "src");
    press(&mut app, "A-m");
    assert!(app.prompt().is_none(), "nothing logged to mirror");
    press(&mut app, "+ A-m");
    assert!(label(&app).contains("not fully logged"), "{}", label(&app));
    press(&mut app, "Esc");
    mirror(&mut app, "../out");
    assert_eq!(
        disk(&t.path().join("out")),
        ["new.txt", "old.txt", "same.txt"]
    );
}

#[test]
fn an_abort_leaves_no_partial_file_and_a_true_tree() {
    let (t, _) = sample();
    let mut tree = logged(t.path(), true);
    let src = *tree
        .children(tree.root())
        .iter()
        .find(|c| tree.dir_name(**c) == "src")
        .unwrap();
    let op = DirOp {
        dir: src,
        name: "src".into(),
        ident: dirops::ident_at(&t.path().join("src")).unwrap(),
        action: DirAction::Mirror {
            dest: t.path().join("out"),
            below: Vec::new(),
            replace: Conflict::Newer,
        },
    };
    let cancel = CancelToken::default();
    let report = dirops::run(&mut tree, &op, &cancel, &mut |_| cancel.cancel());
    assert_eq!(report.done, 1);
    let out = disk(&t.path().join("out"));
    assert_eq!(out, ["new.txt"]);
    let o = tree.children(tree.root())[0];
    assert_eq!(tree.files(o).len(), 1);
}

#[test]
fn tags_outside_the_mirror_survive_and_modes_are_copied() {
    let (t, _) = sample();
    make(t.path(), &["out/extra.txt"]);
    fs::set_permissions(t.path().join("src/sub"), fs::Permissions::from_mode(0o500)).unwrap();
    let mut app = app_on(t.path());
    let out = find(&app, "out").unwrap();
    app.tree_mut().set_tag(out, 0, true);
    go(&mut app, "src");
    mirror(&mut app, "../out");
    let mode = fs::metadata(t.path().join("out/sub"))
        .unwrap()
        .permissions()
        .mode();
    for d in ["src/sub", "out/sub"] {
        fs::set_permissions(t.path().join(d), fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert_eq!(mode & 0o7777, 0o500);
    let extra = app
        .tree()
        .files(out)
        .iter()
        .find(|f| f.name == "extra.txt")
        .unwrap();
    assert!(app.tree().is_tagged(extra));
}

#[test]
fn a_link_never_replaces_the_file_it_points_to() {
    let (t, _) = sample();
    make(t.path(), &["out/keepme"]);
    fs::write(t.path().join("out/keepme"), "data").unwrap();
    symlink("../out/keepme", t.path().join("src/keepme")).unwrap();
    let mut app = app_on(t.path());
    go(&mut app, "src");
    let fx = mirror_with(&mut app, "../out", "F4 F4"); // Always
    run_effects(&mut app, fx);
    assert_eq!(read(&t.path().join("out/keepme")), "data");
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn mirror_keeps_non_utf8_names() {
    let t = tempfile::tempdir().unwrap();
    let name = OsString::from_vec(b"f\xff".to_vec());
    let dir = OsString::from_vec(b"d\xfe".to_vec());
    fs::create_dir_all(t.path().join("src").join(&dir)).unwrap();
    fs::write(t.path().join("src").join(&dir).join(&name), "x").unwrap();
    let mut app = app_on(t.path());
    go(&mut app, "src");
    mirror(&mut app, "../out");
    assert_eq!(read(&t.path().join("out").join(&dir).join(&name)), "x");
}

#[test]
fn the_operation_itself_creates_nothing_inside_the_source() {
    let (t, _) = sample();
    let before = disk(t.path());
    for action in [
        DirAction::Mirror {
            dest: t.path().join("src/sub/new/er"),
            below: Vec::new(),
            replace: Conflict::Overwrite,
        },
        DirAction::Mirror {
            dest: t.path().to_path_buf(),
            below: vec!["src".into()],
            replace: Conflict::Overwrite,
        },
        DirAction::Graft {
            dest: t.path().join("src/sub/new/er"),
            home: None,
        },
    ] {
        let mut tree = logged(t.path(), true);
        let src = *tree
            .children(tree.root())
            .iter()
            .find(|c| tree.dir_name(**c) == "src")
            .unwrap();
        let op = DirOp {
            dir: src,
            name: "src".into(),
            ident: dirops::ident_at(&t.path().join("src")).unwrap(),
            action,
        };
        let report = dirops::run(&mut tree, &op, &CancelToken::default(), &mut |_| {});
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.done, 0);
        assert_eq!(disk(t.path()), before);
    }
}

#[test]
fn a_hard_link_to_a_source_file_is_left_alone() {
    let (t, _) = sample();
    fs::hard_link(t.path().join("src/same.txt"), t.path().join("out/old.txt")).unwrap();
    let mut app = app_on(t.path());
    go(&mut app, "src");
    let fx = mirror_with(&mut app, "../out", "F4 F4"); // Always
    let report = run_effects(&mut app, fx).unwrap();
    assert_eq!(read(&t.path().join("out/old.txt")), "src/same.txt");
    assert_eq!(report.skipped, 1);
}

/// Times say nothing across a file and a link: here the source is always
/// the newer and differing side, and still only "Always" replaces.
#[test]
fn a_file_and_a_link_are_only_exchanged_under_always() {
    for (keys, name) in [("", "Older"), ("F4", "Diff")] {
        let (t, _) = sample();
        // A newer link over a real file.
        fs::remove_file(t.path().join("src/new.txt")).unwrap();
        symlink("elsewhere", t.path().join("src/new.txt")).unwrap();
        fs::write(t.path().join("out/new.txt"), "precious").unwrap();
        stamp(&t.path().join("out/new.txt"), 1_000);
        // A newer file over a link.
        stamp(&t.path().join("src/old.txt"), 4_000_000_000);
        symlink("kept-target", t.path().join("out/old.txt")).unwrap();
        let mut app = app_on(t.path());
        go(&mut app, "src");
        let fx = mirror_with(&mut app, "../out", keys);
        let report = run_effects(&mut app, fx).unwrap();
        assert_eq!(read(&t.path().join("out/new.txt")), "precious", "{name}");
        assert!(
            fs::symlink_metadata(t.path().join("out/new.txt"))
                .unwrap()
                .is_file(),
            "{name}"
        );
        assert_eq!(
            fs::read_link(t.path().join("out/old.txt")).unwrap(),
            Path::new("kept-target"),
            "{name}"
        );
        let mut failed: Vec<_> = report
            .failed
            .iter()
            .map(|(p, e)| (p.strip_prefix(t.path()).unwrap().to_owned(), e.to_string()))
            .collect();
        failed.sort();
        assert_eq!(
            failed,
            [
                ("src/new.txt".into(), "the destination is a file".into()),
                ("src/old.txt".into(), "the destination is a link".into()),
            ],
            "{name}"
        );
    }
}

#[test]
fn dot_dot_after_a_missing_level_is_refused_and_nothing_is_made() {
    let (t, mut app) = sample();
    let before = disk(t.path());
    let text = "nonexist/../src/new/../../out2";

    let mut tree = logged(t.path(), true);
    let dir = *tree
        .children(tree.root())
        .iter()
        .find(|c| tree.dir_name(**c) == "src")
        .unwrap();
    let op = DirOp {
        dir,
        name: "src".into(),
        ident: dirops::ident_at(&t.path().join("src")).unwrap(),
        action: DirAction::Mirror {
            dest: t.path().join(text),
            below: Vec::new(),
            replace: Conflict::Newer,
        },
    };
    let report = dirops::run(&mut tree, &op, &CancelToken::default(), &mut |_| {});
    assert_eq!(report.failed.len(), 1);
    let why = report.failed[0].1.to_string();
    assert!(why.contains(".."), "{why}");
    assert_eq!(disk(t.path()), before);

    go(&mut app, "src");
    press(&mut app, "A-m");
    set_line(&mut app, &format!("../{text}"));
    let fx = press(&mut app, "Enter");
    assert!(fx.contains(&Effect::Beep), "{fx:?}");
    assert!(app.prompt().is_none());
    assert!(message(&app).contains(".."), "{}", message(&app));
    assert_eq!(disk(t.path()), before);
}
