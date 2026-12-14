// SPDX-License-Identifier: GPL-3.0-or-later

//! The colors: scheme, file, the Ctrl-F10 screen and the areas drawn.

use std::fs;
use std::path::Path;

use tzw_core::app::{App, Effect};
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_ui::colors::{Item, Scheme};
use tzw_ui::grid::{Color, Grid};
use tzw_ui::render::RenderCtx;
use tzw_ui::session::Session;

const RED: Color = Color::rgb(0xaa, 0, 0);
const GREEN: Color = Color::rgb(0, 0xaa, 0);

fn session(root: &Path) -> Session {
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
    // The tests look for whole names.
    app.set_ext_width(0);
    Session::new(app)
}

fn sample() -> tempfile::TempDir {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    fs::create_dir(t.path().join("sub")).unwrap();
    fs::write(t.path().join("alpha.txt"), b"needle and needle\n").unwrap();
    fs::write(t.path().join("beta.txt"), b"2").unwrap();
    t
}

fn press(s: &mut Session, k: KeyCode) -> Vec<Effect> {
    s.handle_key(Key::plain(k))
}

fn typ(s: &mut Session, text: &str) {
    for c in text.chars() {
        s.handle_key(Key::char(c));
    }
}

fn with(s: &mut Session, k: KeyCode, ctrl: bool, alt: bool, shift: bool) -> Vec<Effect> {
    let mods = Mods { ctrl, alt, shift };
    s.handle_key(Key::new(k, mods))
}

fn open(s: &mut Session) {
    with(s, KeyCode::F(10), true, false, false);
}

fn draw(s: &mut Session) -> Grid {
    s.render_guarded(100, 30, &RenderCtx::default())
}

fn text(g: &Grid) -> String {
    (0..g.rows)
        .map(|r| g.text_of_row(r))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Background and text color of the first cell where `what` is written.
fn colors_at(g: &Grid, what: &str) -> (Color, Color) {
    for r in 0..g.rows {
        let row = g.text_of_row(r);
        if let Some(byte) = row.find(what) {
            let cell = g.cell(r, row[..byte].chars().count());
            return (cell.fg, cell.bg);
        }
    }
    panic!("{what:?} not on screen:\n{}", text(g));
}

#[test]
fn the_scheme_survives_the_file_and_takes_any_color() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("cfg/colors");
    let mut s = Scheme::default();
    s.set(Item::File, Some(RED), Some(GREEN));
    s.set(Item::Dir, None, Some(RED));
    s.tagged_line = true;
    s.save(&file).unwrap();
    assert_eq!(Scheme::load(&file), s);

    fs::write(&file, "# mine\nfile = #010203 -\nnonsense\ndir = red\n").unwrap();
    let back = Scheme::load(&file);
    assert_eq!(back.get(Item::File), (Some(Color::rgb(1, 2, 3)), None));
    assert_eq!(back.get(Item::Dir), Scheme::default().get(Item::Dir));
    assert_eq!(Scheme::load(&t.path().join("none")), Scheme::default());
    // The general text and the bar have nothing below them.
    fs::write(&file, "general = - -\n").unwrap();
    assert_eq!(Scheme::load(&file), Scheme::default());
}

#[test]
fn each_area_is_drawn_in_its_colors() {
    let t = sample();
    let mut s = session(t.path());
    let mut scheme = Scheme::default();
    scheme.set(
        Item::General,
        Some(Color::rgb(1, 1, 1)),
        Some(Color::rgb(9, 9, 9)),
    );
    scheme.set(Item::Dir, Some(RED), Some(GREEN));
    scheme.set(Item::File, Some(GREEN), Some(RED));
    s.set_scheme(scheme);

    let g = draw(&mut s);
    // The small file window belongs to the directory window.
    assert_eq!(colors_at(&g, "alpha.txt"), (RED, GREEN));
    assert_eq!(colors_at(&g, "DISK").1, Color::rgb(9, 9, 9));
    assert_eq!(g.base, Color::rgb(9, 9, 9));

    press(&mut s, KeyCode::Enter);
    press(&mut s, KeyCode::Down);
    let g = draw(&mut s);
    assert_eq!(colors_at(&g, "alpha.txt"), (GREEN, RED));
    // Also the empty part of the list.
    assert_eq!(g.cell(15, 20).bg, RED);
}

#[test]
fn tagged_files_can_be_colored_as_a_whole_line() {
    let t = sample();
    let mut s = session(t.path());
    let mut scheme = Scheme::default();
    scheme.set(Item::Tag, Some(RED), None);
    s.set_scheme(scheme.clone());
    press(&mut s, KeyCode::Enter);
    typ(&mut s, "t");
    let plain = draw(&mut s);
    assert_eq!(colors_at(&plain, "◆").0, RED);
    assert_ne!(colors_at(&plain, "alpha.txt").0, RED);
    scheme.tagged_line = true;
    s.set_scheme(scheme);
    assert_eq!(colors_at(&draw(&mut s), "alpha.txt").0, RED);
}

#[test]
fn ctrl_f10_changes_colors_and_f3_keeps_them() {
    let t = sample();
    let file = t.path().join("colors");
    let mut s = session(t.path());
    s.use_colors_file(file.clone());
    open(&mut s);
    let screen = text(&draw(&mut s));
    for wanted in [
        "Color configuration",
        "Directory window",
        "F3 save",
        "Viewer",
    ] {
        assert!(screen.contains(wanted), "{wanted:?} missing:\n{screen}");
    }
    // Keys do not reach the program behind.
    typ(&mut s, "q");
    assert!(s.app().prompt().is_none());

    // The first item is the general text: F6 changes its background.
    let before = colors_at(&draw(&mut s), "General text").1;
    press(&mut s, KeyCode::F(6));
    let after = colors_at(&draw(&mut s), "General text").1;
    assert_ne!(before, after);
    with(&mut s, KeyCode::F(6), false, false, true);
    assert_eq!(colors_at(&draw(&mut s), "General text").1, before);
    press(&mut s, KeyCode::F(6));
    assert!(!file.exists(), "nothing is written before F3");
    press(&mut s, KeyCode::F(3));
    assert!(!text(&draw(&mut s)).contains("Color configuration"));
    assert_eq!(draw(&mut s).base, after);

    let mut again = session(t.path());
    again.use_colors_file(file);
    assert_eq!(draw(&mut again).base, after);
}

#[test]
fn esc_asks_before_it_discards_and_alt_f3_restores() {
    let t = sample();
    let mut s = session(t.path());
    open(&mut s);
    press(&mut s, KeyCode::Esc);
    assert!(!text(&draw(&mut s)).contains("Color configuration"));

    let base = draw(&mut s).base;
    open(&mut s);
    press(&mut s, KeyCode::F(6));
    press(&mut s, KeyCode::Esc);
    assert!(text(&draw(&mut s)).contains("Discard the changes?"));
    typ(&mut s, "n");
    assert!(text(&draw(&mut s)).contains("Color configuration"));
    with(&mut s, KeyCode::F(3), false, true, false);
    assert_eq!(draw(&mut s).base, base);
    press(&mut s, KeyCode::F(6));
    press(&mut s, KeyCode::Esc);
    typ(&mut s, "y");
    assert_eq!(draw(&mut s).base, base);
    assert!(!text(&draw(&mut s)).contains("Color configuration"));
}

#[test]
fn the_screen_fits_a_small_window() {
    let t = sample();
    let mut s = session(t.path());
    open(&mut s);
    for (cols, rows) in [(60, 24), (40, 10), (3, 2)] {
        let g = s.render_guarded(cols, rows, &RenderCtx::default());
        assert!(!text(&g).contains("internal"), "{cols}x{rows}");
    }
}
