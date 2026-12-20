// SPDX-License-Identifier: GPL-3.0-or-later

//! The display inside an archive: title and path line, the ARCHIVE
//! indication, the menu lines (only what works there) and the refusal
//! message, at 80x24 and 110x40.

use std::fs;
use std::path::Path;

use tzw_archive::Format;
use tzw_core::app::{App, NOT_IN_ARCHIVE};
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_ui::grid::Grid;
use tzw_ui::render::{render_with, Held, RenderCtx};

const SIZES: [(usize, usize); 2] = [(80, 24), (110, 40)];

fn open_app(root: &Path) -> App {
    let src = root.join("src");
    fs::create_dir_all(src.join("d")).unwrap();
    fs::write(src.join("in.txt"), "inside").unwrap();
    fs::write(src.join("d/e.txt"), "deep").unwrap();
    let pairs = vec![
        (src.join("in.txt"), "in.txt".into()),
        (src.join("d/e.txt"), "d/e.txt".into()),
    ];
    tzw_archive::create(
        Format::Zip,
        &root.join("pack.zip"),
        &pairs,
        &tzw_archive::NoCancel,
    )
    .unwrap();
    fs::remove_dir_all(&src).unwrap();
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
    let mut app = App::new(tree);
    app.set_ext_width(0);
    app.handle_key(Key::plain(KeyCode::Enter));
    app.handle_key(Key::plain(KeyCode::Down));
    app.handle_key(Key::new(
        KeyCode::F(5),
        Mods {
            shift: true,
            ..Mods::default()
        },
    ));
    assert!(app.in_archive());
    // Any key clears the opening message from the bottom line.
    app.handle_key(Key::plain(KeyCode::Down));
    app.handle_key(Key::plain(KeyCode::Up));
    app
}

fn draw(app: &mut App, cols: usize, rows: usize, held: Option<Held>) -> Grid {
    tzw_ui::render::sync_size(app, cols, rows);
    let ctx = RenderCtx {
        held,
        ..RenderCtx::default()
    };
    render_with(app, cols, rows, &ctx)
}

fn all(g: &Grid) -> String {
    (0..g.rows)
        .map(|r| g.text_of_row(r))
        .collect::<Vec<_>>()
        .join("\n")
}

fn menu(g: &Grid) -> String {
    format!(
        "{}\n{}",
        g.text_of_row(g.rows - 2),
        g.text_of_row(g.rows - 1)
    )
}

#[test]
fn directory_window_shows_the_archive() {
    let t = tempfile::tempdir().unwrap();
    let mut app = open_app(t.path());
    for (cols, rows) in SIZES {
        let g = draw(&mut app, cols, rows, None);
        let text = all(&g);
        assert!(g.text_of_row(0).contains("pack.zip"), "{text}");
        assert!(g.text_of_row(1).contains("pack.zip"), "{text}");
        assert!(text.contains("ARCHIVE  pack.zip"), "{text}");
        assert!(text.contains("Format"), "{text}");
        assert!(text.contains("ARCHIVE Statistics"), "{text}");
        assert!(!text.contains("DISK"), "{text}");
        let m = menu(&g);
        assert!(m.starts_with("ARCHIVE"), "{m}");
        for want in [
            "Enter files",
            "Branch",
            "Showall",
            "Global",
            "C extract",
            "Tag",
            "Untag",
            "Esc leave archive",
            "Quit",
        ] {
            assert!(m.contains(want), "{want} missing at {cols}x{rows}:\n{m}");
        }
        for refused in [
            "S-F5", "Copy", "Delete", "Mkdir", "Rename", "treespec", "execute",
        ] {
            assert!(!m.contains(refused), "{refused} listed:\n{m}");
        }
        for (held, title, want) in [
            (Held::Ctrl, "CTRL ARC", "tags-only"),
            (Held::Alt, "ALT ARC", "extract with paths"),
        ] {
            let m = menu(&draw(&mut app, cols, rows, Some(held)));
            assert!(m.starts_with(title) && m.contains(want), "{m}");
            assert!(!m.contains("Graft") && !m.contains("Prune"), "{m}");
        }
    }
}

#[test]
fn path_line_follows_the_directory_inside() {
    let t = tempfile::tempdir().unwrap();
    let mut app = open_app(t.path());
    // Top directory "pack.zip", then "d".
    app.handle_key(Key::plain(KeyCode::Down));
    for (cols, rows) in SIZES {
        let g = draw(&mut app, cols, rows, None);
        let path = g.text_of_row(1);
        assert!(path.contains("pack.zip/d"), "{path}");
        assert!(
            g.text_of_row(0).contains("pack.zip"),
            "{}",
            g.text_of_row(0)
        );
    }
}

#[test]
fn file_window_lists_what_works() {
    let t = tempfile::tempdir().unwrap();
    let mut app = open_app(t.path());
    app.handle_key(Key::plain(KeyCode::Enter));
    for (cols, rows) in SIZES {
        let g = draw(&mut app, cols, rows, None);
        let text = all(&g);
        assert!(text.contains("in.txt"), "{text}");
        assert!(text.contains("ARCHIVE  pack.zip"), "{text}");
        assert!(g.text_of_row(1).contains("pack.zip/in.txt"), "{text}");
        let m = menu(&g);
        assert!(m.starts_with("ARCHIVE"), "{m}");
        for want in ["C extract", "View", "Open", "Esc dirs"] {
            assert!(m.contains(want), "{want} missing at {cols}x{rows}:\n{m}");
        }
        for refused in [
            "Copy", "Move", "Delete", "Rename", "Attrib", "Edit", "execute",
        ] {
            assert!(!m.contains(refused), "{refused} listed:\n{m}");
        }
        let m = menu(&draw(&mut app, cols, rows, Some(Held::Ctrl)));
        assert!(
            m.starts_with("CTRL ARC") && m.contains("extract tagged"),
            "{m}"
        );
        assert!(!m.contains("Delete") && !m.contains("pack"), "{m}");
        let m = menu(&draw(&mut app, cols, rows, Some(Held::Alt)));
        assert!(
            m.starts_with("ALT ARC") && m.contains("extract with paths"),
            "{m}"
        );
        assert!(!m.contains("Delete"), "{m}");
    }
}

#[test]
fn a_refused_key_shows_its_message_and_leaving_restores_the_menu() {
    let t = tempfile::tempdir().unwrap();
    let mut app = open_app(t.path());
    app.handle_key(Key::char('d')); // Delete: refused
    for (cols, rows) in SIZES {
        let g = draw(&mut app, cols, rows, None);
        let text = all(&g);
        // The statistics panel wraps the message; compare the first words.
        let _ = NOT_IN_ARCHIVE;
        assert!(text.contains("Not available inside"), "{text}");
    }
    app.handle_key(Key::plain(KeyCode::Esc));
    assert!(!app.in_archive());
    for (cols, rows) in SIZES {
        let g = draw(&mut app, cols, rows, None);
        let text = all(&g);
        assert!(!text.contains("ARCHIVE"), "{text}");
        assert!(
            menu(&g).starts_with("DIR") || menu(&g).starts_with("FILE"),
            "{}",
            menu(&g)
        );
        assert!(text.contains("DISK"), "{text}");
    }
}

#[test]
fn shift_f5_is_listed_as_open_archive() {
    let t = tempfile::tempdir().unwrap();
    let mut app = open_app(t.path());
    app.handle_key(Key::plain(KeyCode::Esc));
    // Back in the File Window of the real tree.
    for (cols, rows) in SIZES {
        let g = draw(&mut app, cols, rows, None);
        let m = menu(&g);
        assert!(!m.contains("S-F5 extract"), "{m}");
        {
            assert!(m.contains("S-F5 archive"), "{m}");
        }
    }
}
