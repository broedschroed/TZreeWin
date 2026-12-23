// SPDX-License-Identifier: GPL-3.0-or-later

//! Rendering several drives: the title names the current drive, each side
//! of a split screen draws its own drive, mount points are marked, the
//! menus list the drive commands. Everything happens in temporary
//! directories; mounts are given as a list.

use std::fs;
use std::path::{Path, PathBuf};

use tzw_core::app::{App, Effect};
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::mounts::Mounts;
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_ui::grid::Grid;
use tzw_ui::render::{page_rows_for, render_with, Held, RenderCtx};

fn logged(path: &Path, mounts: Mounts) -> Tree {
    let mut tree = Tree::with_mounts(path.to_path_buf(), mounts);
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

/// base/one/{alpha/f1} and base/two/{beta/f2, mnt/inner}, base/two/mnt
/// listed as mounted; drives one and two (current).
fn sample() -> (tempfile::TempDir, PathBuf, App) {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    for d in ["one/alpha", "two/beta", "two/mnt/inner"] {
        fs::create_dir_all(base.join(d)).unwrap();
    }
    fs::write(base.join("one/alpha/f1"), b"1").unwrap();
    fs::write(base.join("two/beta/f2"), b"2").unwrap();
    let mounts = Mounts::fixed(vec![base.join("two/mnt")]);
    let mut app = App::new(logged(&base.join("one"), mounts));
    app.handle_key(Key::char('l'));
    for c in base.join("two").to_str().unwrap().chars() {
        app.handle_key(Key::char(c));
    }
    for fx in app.handle_key(Key::plain(KeyCode::Enter)) {
        if let Effect::LogDrive(d) = fx {
            let sub = logged(&app.tree().path(d), app.tree().mounts().clone());
            app.install_log(d, sub);
        }
    }
    (t, base, app)
}

fn draw(app: &mut App, cols: usize, rows: usize, held: Option<Held>) -> Grid {
    app.set_page_rows(page_rows_for(app, cols, rows));
    let ctx = RenderCtx {
        datetime: "2026-12-13 10:00".into(),
        held,
        ..RenderCtx::default()
    };
    render_with(app, cols, rows, &ctx)
}

fn text(g: &Grid) -> String {
    (0..g.rows)
        .map(|r| g.text_of_row(r))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_title_and_the_tree_are_those_of_the_current_drive() {
    let (_t, base, mut app) = sample();
    let g = draw(&mut app, 100, 30, None);
    let all = text(&g);
    assert!(g
        .text_of_row(0)
        .contains(&base.join("two").display().to_string()));
    assert!(all.contains("beta") && !all.contains("alpha"), "{all}");
    app.handle_key(Key::char('<'));
    let g = draw(&mut app, 100, 30, None);
    let all = text(&g);
    assert!(g
        .text_of_row(0)
        .contains(&base.join("one").display().to_string()));
    assert!(all.contains("alpha") && !all.contains("beta"), "{all}");
}

#[test]
fn a_mount_point_is_marked_as_a_door() {
    let (_t, _base, mut app) = sample();
    let g = draw(&mut app, 100, 30, None);
    let row = (0..g.rows)
        .map(|r| g.text_of_row(r))
        .find(|r| r.contains("mnt"))
        .unwrap();
    assert!(row.contains("»└──mnt") || row.contains("»├──mnt"), "{row}");
}

#[test]
fn each_side_of_a_split_draws_its_own_drive() {
    let (_t, _base, mut app) = sample();
    app.handle_key(Key::plain(KeyCode::F(8)));
    app.handle_key(Key::plain(KeyCode::Tab));
    app.handle_key(Key::char('>'));
    let g = draw(&mut app, 100, 30, None);
    let all = text(&g);
    assert!(all.contains("alpha") && all.contains("beta"), "{all}");
}

#[test]
fn global_shows_other_drives_with_their_full_path() {
    let (_t, base, mut app) = sample();
    app.handle_key(Key::char('g'));
    let g = draw(&mut app, 120, 30, None);
    let all = text(&g);
    assert!(all.contains("f1") && all.contains("f2"), "{all}");
    let short = base.join("one/alpha").display().to_string();
    let f1 = all.lines().find(|l| l.contains("f1")).unwrap();
    let f2 = all.lines().find(|l| l.contains("f2")).unwrap();
    assert!(f2.contains("beta") && !f2.contains(&short), "{f2}");
    assert!(f1.contains("/alpha"), "{f1}");
}

#[test]
fn menus_list_log_drives_and_release() {
    let (_t, _base, mut app) = sample();
    // At the default width of 100 columns.
    let g = draw(&mut app, 100, 30, None);
    let menu = format!("{}\n{}", g.text_of_row(28), g.text_of_row(29));
    assert!(menu.contains("Log") && menu.contains("<> drive"), "{menu}");
    let g = draw(&mut app, 100, 30, Some(Held::Alt));
    let menu = g.text_of_row(28);
    assert!(menu.contains("Release drive"), "{menu}");
    let g = draw(&mut app, 100, 30, Some(Held::Ctrl));
    let menu = format!("{}\n{}", g.text_of_row(28), g.text_of_row(29));
    assert!(!menu.contains("Release") && !menu.contains("Log"), "{menu}");
    app.handle_key(Key::plain(KeyCode::Enter));
    let g = draw(&mut app, 100, 30, None);
    let menu = format!("{}\n{}", g.text_of_row(28), g.text_of_row(29));
    assert!(menu.contains("Log") && menu.contains("<> drive"), "{menu}");
    let g = draw(&mut app, 100, 30, Some(Held::Alt));
    assert!(g.text_of_row(28).contains("Release drive"));
    let _ = Mods::default();
}

#[test]
fn l_shows_the_list_above_the_input_line() {
    use tzw_core::volumes::{Volume, VolumeKind};
    let (_t, base, mut app) = sample();
    app.handle_key(Key::char('l'));
    app.set_volumes(vec![Volume {
        name: "Backup disk".into(),
        kind: VolumeKind::Device,
        path: None,
        address: None,
        id: "v".into(),
        can_unmount: false,
        removable: true,
    }]);
    app.handle_key(Key::plain(KeyCode::Up));
    let g = draw(&mut app, 100, 30, None);
    let rows: Vec<String> = (0..g.rows).map(|r| g.text_of_row(r)).collect();
    let line = rows.iter().position(|r| r.contains("Log drive")).unwrap();
    assert_eq!(line, 28);
    let at = |s: &str| rows.iter().position(|r| r.contains(s)).unwrap();
    // macOS long temp paths are left-truncated in the drive list (shown as
    // "…olders/.../one"); check the unique suffix that is always visible.
    let one_path = base.join("one").display().to_string();
    let one_key = {
        #[cfg(target_os = "macos")]
        {
            format!(
                "{}/one",
                base.file_name().unwrap().to_string_lossy()
            )
        }
        #[cfg(not(target_os = "macos"))]
        { one_path.clone() }
    };
    assert!(at("Drives, volumes and shares") < at(&one_key));
    assert!(
        at("Backup disk") == line - 2,
        "the last entry next to the line"
    );
    assert!(rows[line - 2].contains("mount") && rows[line - 2].contains("not mounted"));
}

#[test]
fn a_share_is_shown_by_its_address() {
    use std::sync::Arc;
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    let gvfs = base.join("gvfs");
    let share = gvfs.join("sftp:host=example,user=u");
    fs::create_dir_all(share.join("home")).unwrap();
    let g2 = gvfs.clone();
    let mounts = Mounts::identified(Arc::new(move || {
        vec![(g2.clone(), "50 0:60 / fuse.gvfsd-fuse".to_string())]
    }));
    let mut app = App::new(logged(&share, mounts));
    let g = draw(&mut app, 100, 30, None);
    assert!(
        g.text_of_row(0).contains("sftp://u@example"),
        "{}",
        g.text_of_row(0)
    );
    assert!(g.text_of_row(1).contains("sftp://u@example"));
    assert!(!text(&g).contains("sftp:host"));
}
