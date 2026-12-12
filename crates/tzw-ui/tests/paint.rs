// SPDX-License-Identifier: GPL-3.0-or-later

//! Display-independent painting helpers: cell runs, grid size, window title.

use tzw_core::app::App;
use tzw_core::keys::{Key, KeyCode};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_ui::grid::{default_palette, Grid};
use tzw_ui::paint::{grid_size, row_runs, window_title};

#[test]
fn ascii_cells_of_one_style_form_one_run() {
    let pal = default_palette();
    let mut g = Grid::new(10, 1, pal.normal);
    g.put_str(0, 2, 3, "abc", pal.highlight);
    let runs = row_runs(&g, 0);
    let texts: Vec<_> = runs
        .iter()
        .map(|r| (r.col, r.cells, r.text.as_str()))
        .collect();
    assert_eq!(texts, vec![(0, 2, "  "), (2, 3, "abc"), (5, 5, "     ")]);
    assert_eq!(runs[1].fg, pal.highlight.fg);
    assert_eq!(runs[1].bg, pal.highlight.bg);
    assert_eq!(runs[1].bold, pal.highlight.bold);
}

#[test]
fn non_ascii_cells_are_single_runs_and_wide_ones_span_two_cells() {
    let pal = default_palette();
    let mut g = Grid::new(8, 1, pal.normal);
    g.put_str(0, 0, 8, "a─漢b", pal.normal);
    let runs = row_runs(&g, 0);
    let texts: Vec<_> = runs
        .iter()
        .map(|r| (r.col, r.cells, r.text.as_str()))
        .collect();
    // The continuation cell of 漢 is skipped and covered by its run.
    assert_eq!(
        texts,
        vec![(0, 1, "a"), (1, 1, "─"), (2, 2, "漢"), (4, 4, "b   ")]
    );
}

#[test]
fn every_column_is_covered_exactly_once() {
    let pal = default_palette();
    let mut g = Grid::new(12, 2, pal.normal);
    g.put_str(1, 0, 12, "x漢─yy漢", pal.tag);
    for r in 0..2 {
        let runs = row_runs(&g, r);
        let mut next = 0;
        for run in &runs {
            assert_eq!(run.col, next);
            next += run.cells;
        }
        assert_eq!(next, 12);
    }
}

#[test]
fn grid_size_from_pixels_and_cell_size() {
    assert_eq!(grid_size(800, 600, 10.0, 20.0), (80, 30));
    assert_eq!(grid_size(805, 619, 9.6, 19.0), (83, 32));
    assert_eq!(grid_size(0, 0, 10.0, 20.0), (1, 1));
    assert_eq!(grid_size(100, 100, 0.0, 0.0), (1, 1));
}

#[test]
fn window_title_names_the_current_object() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("sub")).unwrap();
    std::fs::write(tmp.path().join("sub/f.txt"), "x").unwrap();
    let mut t = Tree::new(tmp.path().to_path_buf());
    let root = t.root();
    log_dir(
        &mut t,
        root,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    let mut app = App::new(t);
    let p = |rel: &str| tmp.path().join(rel).display().to_string();
    assert_eq!(
        window_title(&app),
        format!("TZreeWin — {}", tmp.path().display())
    );
    app.handle_key(Key::plain(KeyCode::Down));
    assert_eq!(window_title(&app), format!("TZreeWin — {}", p("sub")));
    app.handle_key(Key::plain(KeyCode::Enter));
    assert_eq!(window_title(&app), format!("TZreeWin — {}", p("sub/f.txt")));
}
