// SPDX-License-Identifier: GPL-3.0-or-later

//! Split Screen rendering (manual 1, picture of the Split Screen, and 1.8):
//! two side-by-side displays with their own path line and frame, the
//! highlight bar on the active side, the `►` / highlighted tag marker on
//! the inactive side, per-side tags, and no panics at any size.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

use tzw_core::app::App;
use tzw_core::keys::{Key, KeyCode};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_ui::grid::{default_palette, str_width, Grid};
use tzw_ui::render::{page_rows_for, render, render_with, RenderCtx};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const MTIME: u64 = 1_767_323_045;

fn write(p: &Path, size: usize) {
    fs::write(p, vec![b'x'; size]).unwrap();
    let f = fs::OpenOptions::new().write(true).open(p).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(MTIME))
        .unwrap();
}

fn logged_app(root: &Path) -> App {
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
    app
}

/// root: a.txt(100) b.bin(2000) c.txt(5), root/docs: readme.txt(10),
/// root/src: main.rs(1234). Directory rows: root, docs, src.
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("docs")).unwrap();
    fs::create_dir(p.join("src")).unwrap();
    for (n, size) in [
        ("a.txt", 100),
        ("b.bin", 2000),
        ("c.txt", 5),
        ("docs/readme.txt", 10),
        ("src/main.rs", 1234),
    ] {
        write(&p.join(n), size);
    }
    let app = logged_app(p);
    (t, app)
}

fn ctx() -> RenderCtx {
    RenderCtx {
        datetime: "2026-12-12 10:00".into(),
        ..RenderCtx::default()
    }
}

fn draw(app: &mut App, cols: usize, rows: usize) -> Grid {
    app.set_page_rows(page_rows_for(app, cols, rows));
    render_with(app, cols, rows, &ctx())
}

fn k(code: KeyCode) -> Key {
    Key::plain(code)
}

fn press(app: &mut App, keys: &[Key]) {
    for key in keys {
        app.handle_key(*key);
    }
}

const F8: KeyCode = KeyCode::F(8);
const TAB: KeyCode = KeyCode::Tab;
const ENTER: KeyCode = KeyCode::Enter;

fn rows_text(g: &Grid) -> String {
    (0..g.rows).map(|r| g.text_of_row(r) + "\n").collect()
}

/// Text of columns `from..to` of row `r` (no wide characters in these
/// tests).
fn span(g: &Grid, r: usize, from: usize, to: usize) -> String {
    (from..to).map(|c| g.cell(r, c).ch).collect()
}

/// First row from 3 on whose columns `from..to` contain `needle`.
fn find_in(g: &Grid, from: usize, to: usize, needle: &str) -> Option<usize> {
    (3..g.rows - 2).find(|&r| span(g, r, from, to).contains(needle))
}

fn is_highlight(g: &Grid, r: usize, c: usize) -> bool {
    let p = default_palette();
    let cell = g.cell(r, c);
    cell.fg == p.highlight.fg && cell.bg == p.highlight.bg
}

fn assert_rows_full(g: &Grid, what: &str) {
    assert_eq!(g.cells.len(), g.cols * g.rows, "{what}");
    for r in 0..g.rows {
        assert_eq!(str_width(&g.text_of_row(r)), g.cols, "{what} row {r}");
    }
}

/// Column where `needle` starts in row `r`, searching from column `from`.
fn col_from(g: &Grid, r: usize, from: usize, needle: &str) -> Option<usize> {
    let text = span(g, r, from, g.cols);
    let byte = text.find(needle)?;
    Some(from + text[..byte].chars().count())
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

#[test]
fn split_80x24_shows_two_framed_sides() {
    let (t, mut app) = sample();
    press(&mut app, &[k(F8)]);
    let g = draw(&mut app, 80, 24);
    assert_rows_full(&g, "split 80x24");
    let text = rows_text(&g);
    // Frames: left 0..=39, right 40..=79, from row 2 to row 21.
    for (r, l, rr) in [(2, '┌', '┐'), (21, '└', '┘')] {
        assert_eq!(g.cell(r, 0).ch, l, "{text}");
        assert_eq!(g.cell(r, 39).ch, rr, "{text}");
        assert_eq!(g.cell(r, 40).ch, l, "{text}");
        assert_eq!(g.cell(r, 79).ch, rr, "{text}");
    }
    assert_eq!(g.cell(10, 39).ch, '│');
    assert_eq!(g.cell(10, 40).ch, '│');
    // Each side has its own path line; no date and time, no statistics.
    let root = t.path().display().to_string();
    let tail: String = root
        .chars()
        .rev()
        .take(20)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    assert!(span(&g, 1, 2, 40).contains(&tail), "{text}");
    assert!(span(&g, 1, 42, 80).contains(&tail), "{text}");
    assert!(!text.contains("2026-12-12 10:00"), "{text}");
    assert!(!text.contains("Statistics"), "{text}");
    // `<Mode: spec>` on the top border of both sides.
    assert!(span(&g, 2, 0, 40).contains("DIR: *.*"), "{text}");
    assert!(span(&g, 2, 40, 80).contains("DIR: *.*"), "{text}");
    // Both sides show the directory tree.
    assert!(find_in(&g, 0, 40, "docs").is_some(), "{text}");
    assert!(find_in(&g, 40, 80, "docs").is_some(), "{text}");
    // Menu lines as before.
    assert!(g.text_of_row(22).contains("ilter"), "{text}");
}

#[test]
fn active_side_has_the_highlight_and_the_inactive_side_a_pointer() {
    let (_t, mut app) = sample();
    press(&mut app, &[k(F8), k(KeyCode::Down)]); // left on docs
    let g = draw(&mut app, 80, 24);
    let text = rows_text(&g);
    let docs = find_in(&g, 0, 40, "docs").unwrap();
    let c = col_from(&g, docs, 0, "docs").unwrap();
    assert!(is_highlight(&g, docs, c), "{text}");
    // Right side: root is current, inactive: `►` in column 41, highlighted,
    // and the name itself not highlighted.
    let root_row = 3;
    assert_eq!(g.cell(root_row, 41).ch, '►', "{text}");
    assert!(is_highlight(&g, root_row, 41));
    assert!(!is_highlight(&g, root_row, 43), "{text}");
    assert_ne!(g.cell(docs, 1).ch, '►');

    // Tab: the highlight moves right, the pointer appears on the left.
    press(&mut app, &[k(TAB)]);
    let g = draw(&mut app, 80, 24);
    let text = rows_text(&g);
    assert_eq!(g.cell(docs, 1).ch, '►', "{text}");
    assert!(is_highlight(&g, docs, 1));
    assert!(!is_highlight(&g, docs, c), "{text}");
    assert!(is_highlight(&g, root_row, 43), "{text}");
    assert_ne!(g.cell(root_row, 41).ch, '►');
}

#[test]
fn split_160x48_with_file_windows() {
    let (_t, mut app) = sample();
    // Left: Normal File Window, highlight on b.bin. Right: Showall.
    press(&mut app, &[k(ENTER), k(F8), k(KeyCode::Down), k(TAB)]);
    press(&mut app, &[k(KeyCode::Esc), Key::char('s')]);
    let g = draw(&mut app, 160, 48);
    assert_rows_full(&g, "split 160x48");
    let text = rows_text(&g);
    assert_eq!(g.cell(2, 80).ch, '┌', "{text}");
    assert_eq!(g.cell(45, 159).ch, '┘', "{text}");
    assert!(span(&g, 2, 0, 80).contains("FILE: *.*"), "{text}");
    assert!(span(&g, 2, 80, 160).contains("SHOWALL: *.*"), "{text}");
    // Right (active) Showall: a.txt highlighted, directory column shown.
    let a = find_in(&g, 80, 160, "a.txt").unwrap();
    assert!(is_highlight(&g, a, 85), "{text}");
    assert!(find_in(&g, 80, 160, "main.rs").is_some(), "{text}");
    // Left (inactive) Normal window: pointer at b.bin, no highlight bar.
    let b = find_in(&g, 0, 80, "b.bin").unwrap();
    assert_eq!(g.cell(b, 2).ch, '►', "{text}");
    assert!(is_highlight(&g, b, 2));
    assert!(!is_highlight(&g, b, 5), "{text}");
    // Time shown at this width.
    assert!(span(&g, b, 0, 80).contains(':'), "{text}");
    // ord label on both bottom borders.
    assert!(span(&g, 45, 0, 80).contains("2/3"), "{text}");
    assert!(span(&g, 45, 80, 160).contains("1/5"), "{text}");
}

#[test]
fn inactive_tagged_current_file_highlights_its_tag() {
    let (_t, mut app) = sample();
    press(
        &mut app,
        &[k(ENTER), Key::char('t'), k(KeyCode::Up), k(F8), k(TAB)],
    );
    let g = draw(&mut app, 80, 24);
    let text = rows_text(&g);
    // Left (inactive): a.txt is current and tagged: its diamond is
    // highlighted instead of a pointer.
    let a = find_in(&g, 0, 40, "a.txt").unwrap();
    assert_eq!(g.cell(a, 2).ch, '◆', "{text}");
    assert!(is_highlight(&g, a, 2));
    // Right (active): tags were copied at the split; a.txt tagged there
    // too until it is untagged on that side.
    let ra = find_in(&g, 40, 80, "a.txt").unwrap();
    assert_eq!(g.cell(ra, 42).ch, '◆', "{text}");
    press(&mut app, &[Key::char('u')]);
    let g = draw(&mut app, 80, 24);
    let text = rows_text(&g);
    assert_ne!(g.cell(ra, 42).ch, '◆', "{text}");
    // The left side keeps its tag.
    assert_eq!(g.cell(a, 2).ch, '◆', "{text}");
}

#[test]
fn narrow_split_drops_the_time_but_keeps_names() {
    let (_t, mut app) = sample();
    press(&mut app, &[k(ENTER), k(F8)]);
    let g = draw(&mut app, 80, 24);
    let text = rows_text(&g);
    let a = find_in(&g, 0, 40, "a.txt").unwrap();
    assert!(span(&g, a, 0, 40).contains("2026-01-02"), "{text}");
    assert!(!span(&g, a, 0, 40).contains("03:04"), "{text}");
}

#[test]
fn viewer_covers_the_whole_split_screen() {
    let (t, mut app) = sample();
    press(&mut app, &[k(F8), k(TAB), k(ENTER)]);
    app.open_viewer(&t.path().join("a.txt"));
    let g = draw(&mut app, 80, 24);
    let text = rows_text(&g);
    assert_ne!(g.cell(2, 40).ch, '┌', "{text}");
    assert!(!text.contains("DIR: "), "{text}");
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS rejects non-UTF-8 byte sequences in filenames
fn non_utf8_names_in_both_sides() {
    let (t, _) = sample();
    fs::write(t.path().join(OsStr::from_bytes(b"n\xffu.txt")), "x").unwrap();
    let mut app = logged_app(t.path());
    press(
        &mut app,
        &[k(ENTER), k(KeyCode::End), k(F8), k(TAB), k(KeyCode::Up)],
    );
    for (cols, rows) in [(80, 24), (161, 48)] {
        let g = draw(&mut app, cols, rows);
        assert_rows_full(&g, "non-utf8");
        let half = cols / 2;
        assert!(
            find_in(&g, 0, half, "n\u{fffd}u.txt").is_some(),
            "{}",
            rows_text(&g)
        );
        assert!(
            find_in(&g, half, cols, "n\u{fffd}u.txt").is_some(),
            "{}",
            rows_text(&g)
        );
    }
}

// ---------------------------------------------------------------------------
// Robustness
// ---------------------------------------------------------------------------

type State = fn(&mut App);

fn states() -> Vec<(&'static str, State)> {
    vec![
        ("dir | dir", |a| press(a, &[k(F8)])),
        ("file | dir", |a| {
            press(a, &[k(ENTER), k(F8), k(TAB), k(KeyCode::Esc)])
        }),
        ("empty list | showall", |a| {
            press(
                a,
                &[k(KeyCode::End), k(ENTER), k(F8), k(TAB), Key::char('s')],
            );
            press(a, &[k(KeyCode::End)]);
        }),
        ("tags-only right", |a| {
            press(a, &[k(ENTER), Key::char('t'), k(F8), k(TAB)]);
            press(a, &[Key::ctrl(ENTER)]);
        }),
        ("prompt in split", |a| {
            press(a, &[k(ENTER), k(F8), Key::char('c')])
        }),
        ("quit confirmation", |a| press(a, &[k(F8), Key::char('q')])),
        ("filter on one side", |a| {
            press(a, &[k(F8), Key::char('f')]);
            for c in "*.txt".chars() {
                a.handle_key(Key::char(c));
            }
            press(a, &[k(ENTER), k(TAB)]);
        }),
    ]
}

#[test]
fn every_size_and_state_renders_without_panicking() {
    let mut sizes: Vec<(usize, usize)> = Vec::new();
    for c in 0..=10 {
        for r in 0..=10 {
            sizes.push((c, r));
        }
    }
    sizes.extend([
        (79, 24),
        (80, 23),
        (80, 24),
        (81, 25),
        (83, 30),
        (160, 48),
        (500, 200),
    ]);
    for (name, state) in states() {
        let (_t, mut app) = sample();
        state(&mut app);
        assert!(app.is_split(), "{name}");
        for &(cols, rows) in &sizes {
            let g = draw(&mut app, cols, rows);
            assert_rows_full(&g, &format!("{name} at {cols}x{rows}"));
            let _ = tzw_ui::render::current_path(&app);
        }
    }
}

#[test]
fn rendering_is_pure() {
    for (name, state) in states() {
        let (_t, mut app) = sample();
        state(&mut app);
        app.set_page_rows(page_rows_for(&app, 100, 30));
        let a = render(&app, 100, 30);
        let b = render(&app, 100, 30);
        assert_eq!(a, b, "{name}");
    }
}

#[test]
fn inactive_side_after_a_job_shows_valid_files() {
    let (t, mut app) = sample();
    // Left: Normal File Window of root (inactive). Right active: delete
    // a.txt there.
    press(&mut app, &[k(ENTER), k(F8), k(TAB)]);
    let fx = app.handle_key(Key::char('d'));
    assert!(fx
        .iter()
        .all(|e| !matches!(e, tzw_core::app::Effect::StartOp(_))));
    let fx = app.handle_key(Key::char('y'));
    let req = fx
        .iter()
        .find_map(|e| match e {
            tzw_core::app::Effect::StartOp(r) => Some(r.clone()),
            _ => None,
        })
        .unwrap();
    let mut tree = app.take_tree_for_job(&req);
    let g = draw(&mut app, 80, 24);
    assert_rows_full(&g, "busy split");
    let report = tzw_core::app::run_request(&mut tree, &req, &CancelToken::default(), &mut |_| {});
    app.finish_job(tree, &report, false);
    assert!(!t.path().join("a.txt").exists());
    let g = draw(&mut app, 80, 24);
    let text = rows_text(&g);
    assert!(find_in(&g, 0, 40, "a.txt").is_none(), "{text}");
    assert!(find_in(&g, 0, 40, "b.bin").is_some(), "{text}");
}
