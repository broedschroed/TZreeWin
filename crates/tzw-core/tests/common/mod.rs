// SPDX-License-Identifier: GPL-3.0-or-later

//! Helpers of the directory operation tests. Everything happens in
//! temporary directories.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use tzw_core::app::{run_request, App, Effect};
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::ops::OpReport;
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};

pub fn key(tok: &str) -> Key {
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
        "Delete" => KeyCode::Delete,
        "Insert" => KeyCode::Insert,
        "Backspace" => KeyCode::Backspace,
        "Left" => KeyCode::Left,
        "Right" => KeyCode::Right,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "PgUp" => KeyCode::PgUp,
        "PgDn" => KeyCode::PgDn,
        "F1" => KeyCode::F(1),
        "F2" => KeyCode::F(2),
        "F3" => KeyCode::F(3),
        "F4" => KeyCode::F(4),
        "F5" => KeyCode::F(5),
        "F6" => KeyCode::F(6),
        "F7" => KeyCode::F(7),
        "F8" => KeyCode::F(8),
        "F9" => KeyCode::F(9),
        "F10" => KeyCode::F(10),
        "F11" => KeyCode::F(11),
        "F12" => KeyCode::F(12),
        c if c.chars().count() == 1 => KeyCode::Char(c.chars().next().unwrap()),
        other => panic!("unknown key token {other:?}"),
    };
    Key { code, mods }
}

pub fn press(app: &mut App, seq: &str) -> Vec<Effect> {
    seq.split_whitespace()
        .flat_map(|t| app.handle_key(key(t)))
        .collect()
}

/// Replaces the input line with `text`.
pub fn set_line(app: &mut App, text: &str) {
    app.handle_key(key("C-Backspace"));
    for c in text.chars() {
        app.handle_key(Key::char(c));
    }
}

/// Runs the operations among `fx` as the session does; the report of the
/// last one.
pub fn run_effects(app: &mut App, fx: Vec<Effect>) -> Option<OpReport> {
    let mut out = None;
    for e in fx {
        if let Effect::StartOp(req) = e {
            let mut tree = app.take_tree_for_job(&req);
            let report = run_request(&mut tree, &req, &CancelToken::default(), &mut |_| {});
            out = Some(OpReport {
                done: report.done,
                skipped: report.skipped,
                failed: Vec::new(),
                conflicts: report.conflicts.clone(),
                skip_reasons: report.skip_reasons.clone(),
                refused: report.refused,
                kept: report.kept.clone(),
            });
            if let (Some(o), false) = (out.as_mut(), report.failed.is_empty()) {
                o.failed = report
                    .failed
                    .iter()
                    .map(|(p, e)| (p.clone(), std::io::Error::other(e.to_string())))
                    .collect();
            }
            app.finish_job(tree, &report, false);
        }
    }
    out
}

/// Presses the keys and runs what they started.
pub fn act(app: &mut App, seq: &str) -> Option<OpReport> {
    let fx = press(app, seq);
    run_effects(app, fx)
}

pub fn logged(root: &Path, recursive: bool) -> Tree {
    let mut tree = Tree::new(root.to_path_buf());
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        recursive,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    tree
}

/// Creates files (with their path as content) and, for names ending in `/`,
/// directories below `root`.
pub fn make(root: &Path, names: &[&str]) {
    for n in names {
        let p = root.join(n);
        if n.ends_with('/') {
            fs::create_dir_all(&p).unwrap();
        } else {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, n).unwrap();
        }
    }
}

/// An App on a fully logged tree of `root`.
pub fn app_on(root: &Path) -> App {
    App::new(logged(root, true))
}

pub fn root_of(app: &App) -> PathBuf {
    app.tree().path(app.tree().root())
}

/// The directory `rel` (`a/b`) of the tree.
pub fn find(app: &App, rel: &str) -> Option<DirId> {
    let t = app.tree();
    let mut d = t.root();
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        d = *t.children(d).iter().find(|c| t.dir_name(**c) == part)?;
    }
    Some(d)
}

/// Highlights `rel` in the directory window.
pub fn go(app: &mut App, rel: &str) -> DirId {
    let target = find(app, rel).unwrap_or_else(|| panic!("{rel} not in the tree"));
    press(
        app,
        "Up Up Up Up Up Up Up Up Up Up Up Up Up Up Up Up Up Up Up Up",
    );
    for _ in 0..app.dir_rows().len() {
        if app.cursor().dir == target {
            return target;
        }
        press(app, "Down");
    }
    panic!("cannot highlight {rel}");
}

/// All entries of the disk below `root` as sorted `name`, `name/` and
/// `name@` (symlink) lines.
pub fn disk(root: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let rel = p.strip_prefix(base).unwrap().display().to_string();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                out.push(format!("{rel}/"));
                walk(base, &p, out);
            } else if m.file_type().is_symlink() {
                out.push(format!("{rel}@"));
            } else {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// What the tree lists below its root, in the format of [`disk`]; unlogged
/// directories end in `+/`. What other drives list has its full path.
pub fn listed(app: &App) -> Vec<String> {
    let t = app.tree();
    let base = root_of(app);
    let mut out = Vec::new();
    for d in t.attached_dirs() {
        let p = t.path(d);
        let rel = p.strip_prefix(&base).map_or(p.clone(), Path::to_path_buf);
        if d != t.root() {
            let mark = if t.is_logged(d) { "/" } else { "+/" };
            out.push(format!("{}{mark}", rel.display()));
        }
        for f in t.files(d) {
            let rel = rel.join(&f.name).display().to_string();
            if f.mode & 0o170000 == 0o120000 {
                out.push(format!("{rel}@"));
            } else {
                out.push(rel);
            }
        }
    }
    out.sort();
    out
}
