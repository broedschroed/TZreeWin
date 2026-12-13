// SPDX-License-Identifier: GPL-3.0-or-later

//! The F1 help, over the whole window.

use crate::grid::{Grid, Palette};

pub(super) fn draw(g: &mut Grid, pal: &Palette, lines: &[&str], top: usize) {
    let (cols, rows) = (g.cols, g.rows);
    if rows < 3 || cols < 4 {
        return;
    }
    g.fill(0, 0, cols, ' ', pal.title);
    g.put_str(0, 1, cols - 2, "TZreeWin help", pal.title);
    for (r, line) in lines.iter().skip(top).take(rows - 2).enumerate() {
        g.put_str(r + 1, 1, cols - 2, line, pal.normal);
    }
    g.fill(rows - 1, 0, cols, ' ', pal.title);
    // Esc first: it must show in a narrow window too.
    let hint = "Esc close  Up/Down PgUp/PgDn move  Left/Right section  Home/End";
    g.put_str(rows - 1, 1, cols - 2, hint, pal.title);
}
