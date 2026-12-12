// SPDX-License-Identifier: GPL-3.0-or-later

//! Display-independent parts of painting a [`Grid`]: splitting a row into
//! runs that can be drawn with one text layout each, the grid size for a
//! widget size, and the window title.
//!
//! Runs: consecutive ASCII cells of the same colours and weight form one
//! run (a monospace font advances them exactly one cell each). Every other
//! character is a run of its own placed at its cell, so glyphs from
//! fallback fonts (box drawing, CJK) cannot shift the rest of the row; a
//! wide character's run covers its continuation cell
//! ([`crate::grid::WIDE_CONTINUATION`]), which is never drawn itself.

use tzw_core::app::App;

use crate::grid::{Color, Grid, WIDE_CONTINUATION};

/// Cells of one row drawn together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// First column.
    pub col: usize,
    /// Number of cells covered (background width).
    pub cells: usize,
    pub text: String,
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
}

/// Splits row `r` of `g` into runs covering every column exactly once.
pub fn row_runs(g: &Grid, r: usize) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for c in 0..g.cols {
        let cell = g.cell(r, c);
        if cell.ch == WIDE_CONTINUATION {
            match runs.last_mut() {
                Some(last) if !last.text.is_ascii() && last.col + last.cells == c => {
                    last.cells += 1;
                    continue;
                }
                // A stray continuation cell: paint it as a blank.
                _ => {}
            }
        }
        let ch = if cell.ch == WIDE_CONTINUATION || cell.ch.is_control() {
            ' '
        } else {
            cell.ch
        };
        if ch.is_ascii() {
            if let Some(last) = runs.last_mut() {
                if last.text.is_ascii()
                    && last.fg == cell.fg
                    && last.bg == cell.bg
                    && last.bold == cell.bold
                {
                    last.text.push(ch);
                    last.cells += 1;
                    continue;
                }
            }
        }
        runs.push(Run {
            col: c,
            cells: 1,
            text: ch.to_string(),
            fg: cell.fg,
            bg: cell.bg,
            bold: cell.bold,
        });
    }
    runs
}

/// Columns and rows of `cell_w` x `cell_h` cells that fit into a widget of
/// `width` x `height` pixels (at least 1 x 1).
pub fn grid_size(width: i32, height: i32, cell_w: f64, cell_h: f64) -> (usize, usize) {
    let fit = |px: i32, cell: f64| {
        if cell > 0.0 && px > 0 {
            ((f64::from(px) / cell).floor() as usize).max(1)
        } else {
            1
        }
    };
    (fit(width, cell_w), fit(height, cell_h))
}

/// Window title: the program name and the current object (the highlighted
/// directory or file), like the original's title line.
pub fn window_title(app: &App) -> String {
    format!("TZreeWin — {}", crate::render::current_path(app))
}
