// SPDX-License-Identifier: GPL-3.0-or-later

//! The internal viewer screen (manual 3.8.2):
//!
//! ```text
//! row 0        full path of the viewed file
//! row 1        ┌── top border (ruler; ┤Line n├ in Line mode) ──┐
//! rows 2..     │ text rows                                      │
//! rows-3       └── bottom border, ═══ marks the visible part ───┘
//! rows-2       VIEW menu (or prompt / message)        position  %
//! rows-1       COMMANDS (Esc ↓ when a search is active)   ALPHA ...
//! ```
//!
//! The rows come from [`Viewer::rows`]; this module only places them
//! (horizontal scroll, wide characters) and styles search hits and the
//! Line mode highlight.

use tzw_core::viewer::{Hit, Mode, Viewer};

use super::menu::{draw_input_line, draw_menu_line, Item};
use crate::grid::{char_width, keep_end, str_width, Grid, Palette, Style};

/// Smallest viewer screen; smaller sizes show only a message.
pub const VIEW_MIN_COLS: usize = 20;
pub const VIEW_MIN_ROWS: usize = 6;

/// The menu line while the hex editor is open (manual 3.8.6).
const EDIT_MENU: &[Item] = &[
    ("Tab", " area"),
    ("Enter", " save"),
    ("F8", " undo"),
    ("Esc", " cancel"),
    ("PgUp/PgDn", " save+page"),
];

/// The first menu line in Hex mode: Edit (the hex editor, only there).
const VIEW_MENU_HEX: &[Item] = &[
    ("A", "lpha"),
    ("B", "ackward"),
    ("D", "ump"),
    ("E", "dit"),
    ("F", "ind"),
    ("H", "ex"),
    ("J", "unk"),
    ("L", "ine"),
    ("M", "ask"),
    ("O", "ffset"),
    ("Q", "uit"),
    ("R", "uler"),
    ("W", "rap"),
];

const VIEW_MENU: &[Item] = &[
    ("A", "lpha"),
    ("B", "ackward"),
    ("D", "ump"),
    ("F", "ind"),
    ("H", "ex"),
    ("J", "unk"),
    ("L", "ine"),
    ("M", "ask"),
    ("O", "ffset"),
    ("Q", "uit"),
    ("R", "uler"),
    ("W", "rap"),
];

/// Text area (columns, rows) of the viewer at this screen size.
pub fn viewer_text_size(cols: usize, rows: usize) -> (usize, usize) {
    (cols.saturating_sub(2).max(1), rows.saturating_sub(5).max(1))
}

pub(super) fn draw(g: &mut Grid, pal: &Palette, v: &Viewer) {
    let (cols, rows) = (g.cols, g.rows);
    if cols < VIEW_MIN_COLS || rows < VIEW_MIN_ROWS {
        if rows > 0 {
            let msg = format!("Viewer needs {VIEW_MIN_COLS}x{VIEW_MIN_ROWS}");
            g.put_str(rows / 2, 0, cols, &msg, pal.error);
        }
        return;
    }
    let (w, h) = viewer_text_size(cols, rows);
    let path = crate::grid::display_name(v.shown_path().as_os_str());
    g.put_str(0, 0, cols, &keep_end(&path, cols), pal.title);

    let view_rows = v.rows_visible(w, h);
    let page_end = match view_rows.last() {
        Some(_) if view_rows.len() == h => v.page_end(),
        _ => v.len(),
    };
    frame(g, pal, v, h, page_end);

    let left = if matches!(v.mode(), Mode::Alpha | Mode::Hex) {
        v.left()
    } else {
        0
    };
    let hit_style = pal.hit;
    let other_style = pal.other_hit;
    for r in 2..2 + h {
        g.fill(r, 1, w, ' ', pal.view);
    }
    for (i, row) in view_rows.iter().enumerate() {
        let r = 2 + i;
        let cursor = v.line_mode() && i == v.cursor_row();
        let base = if cursor { pal.highlight } else { pal.view };
        if cursor {
            g.fill(r, 1, w, ' ', base);
        }
        let mut col = 0; // display column within the row
        for cell in &row.cells {
            let cw = char_width(cell.ch);
            if cw == 0 {
                continue;
            }
            // Search marks are stale while editing (disk bytes): not drawn.
            let hit = if v.is_editing() { Hit::None } else { cell.hit };
            let style = match hit {
                _ if cell.edit.cursor => pal.hit,
                _ if cell.edit.mirror => Style {
                    fg: pal.error.fg,
                    bg: pal.view.bg,
                    bold: true,
                },
                _ if cell.edit.changed => other_style,
                Hit::Current if cursor => pal.error,
                Hit::Current => hit_style,
                Hit::Other => other_style,
                Hit::None => base,
            };
            let start = col;
            col += cw;
            if col <= left {
                continue;
            }
            if start < left {
                // A wide character cut by the left edge.
                g.put(r, 1, ' ', style);
                continue;
            }
            let x = start - left;
            if x >= w {
                break;
            }
            let mut buf = [0u8; 4];
            g.put_str(r, 1 + x, w - x, cell.ch.encode_utf8(&mut buf), style);
        }
    }
    menus(g, pal, v, page_end);
}

/// Borders, ruler, Line number label, position marker.
fn frame(g: &mut Grid, pal: &Palette, v: &Viewer, h: usize, page_end: usize) {
    let cols = g.cols;
    let b = pal.border;
    let bottom = 2 + h;
    g.put(1, 0, '┌', b);
    g.fill(1, 1, cols - 2, '─', b);
    g.put(1, cols - 1, '┐', b);
    for r in 2..bottom {
        g.put(r, 0, '│', b);
        g.put(r, cols - 1, '│', b);
    }
    g.put(bottom, 0, '└', b);
    g.fill(bottom, 1, cols - 2, '─', b);
    g.put(bottom, cols - 1, '┘', b);

    if v.ruler() {
        let left = v.left();
        for i in 0..cols - 2 {
            let a = left + i + 1;
            let c = if a.is_multiple_of(10) {
                char::from_digit(((a / 10) % 10) as u32, 10).unwrap_or('|')
            } else if a.is_multiple_of(5) {
                '+'
            } else {
                '·'
            };
            g.put(1, 1 + i, c, pal.title);
        }
    }
    if v.line_mode() {
        let n = v
            .line_number_at(v.cursor_offset())
            .map_or_else(|| "?".to_string(), |n| n.to_string());
        let label = format!("Line {n}");
        let lw = str_width(&label);
        if lw + 4 <= cols {
            let start = cols - 3 - lw;
            g.put(1, start - 1, '┤', b);
            g.put_str(1, start, lw, &label, pal.title);
            g.put(1, start + lw, '├', b);
        }
    }
    // Double line: where the page is in the file and how much it shows.
    let len = v.len();
    let iw = cols - 2;
    if len > 0 {
        let c0 = (v.top() as u128 * iw as u128 / len as u128) as usize;
        let c1 = ((page_end as u128 * iw as u128).div_ceil(len as u128) as usize)
            .max(c0 + 1)
            .min(iw);
        for c in c0.min(iw - 1)..c1 {
            g.put(bottom, 1 + c, '═', b);
        }
    }
}

fn menus(g: &mut Grid, pal: &Palette, v: &Viewer, page_end: usize) {
    let (cols, rows) = (g.cols, g.rows);
    let (r1, r2) = (rows - 2, rows - 1);

    // Right side of the first menu line: position.
    let len = v.len();
    let pct = if len == 0 {
        100
    } else {
        (page_end as u128 * 100 / len as u128) as usize
    };
    let digits = v.offset_digits();
    let pos = format!("{:0digits$X}/{:0digits$X} {pct:>3}%", v.top(), len);
    // Right side of the second line: mode, character set, mask, tabs.
    let mut status = format!("{}  {}", v.mode().name(), v.charset().name());
    if v.mode().is_text() {
        status.push_str(&format!("  Tab {}", v.tab_width()));
    }
    if v.mask() {
        status.push_str("  MASK");
    }

    if let (Some(label), Some(p)) = (v.prompt_label(), v.prompt()) {
        draw_input_line(g, pal, r1, cols, &label, &p.line);
        let hint = v.prompt_hint().unwrap_or("");
        g.put_str(r2, 0, cols, hint, pal.normal);
        return;
    }

    let editing = v.edit_info();
    let pos_w = str_width(&pos);
    // While editing the offset is in the second line instead.
    let room1 = if editing.is_none() && pos_w + 12 <= cols {
        g.put_str(r1, cols - pos_w, pos_w, &pos, pal.normal);
        cols - pos_w - 1
    } else {
        cols
    };
    let msg = v
        .pending_status()
        .map(|s| format!("{s} - Esc stops"))
        .or_else(|| v.message().map(str::to_string));
    match msg {
        Some(m) => {
            g.put_str(r1, 0, room1, &m, pal.error);
        }
        None if editing.is_some() => {
            draw_menu_line(g, pal, r1, room1, "EDIT", EDIT_MENU);
        }
        None => {
            let items = if v.mode() == Mode::Hex {
                VIEW_MENU_HEX
            } else {
                VIEW_MENU
            };
            draw_menu_line(g, pal, r1, room1, "VIEW", items);
        }
    }

    let st_w = str_width(&status);
    let room2 = if st_w + 12 <= cols {
        g.put_str(r2, cols - st_w, st_w, &status, pal.title);
        cols - st_w - 1
    } else {
        cols
    };
    if let Some(info) = editing {
        // Whole fields only, in this priority; what does not fit is left out.
        let fields = [
            format!("Offset {:0digits$X}", info.offset),
            format!("Byte {:02X}", info.byte),
            format!("Changed {}", info.changed),
            format!("Char {}", info.ch),
            format!("Dec {}", info.byte),
        ];
        let avail = room2.saturating_sub(10);
        let mut keep = 0;
        let mut used = 0;
        for f in &fields {
            let w = str_width(f) + if keep > 0 { 2 } else { 0 };
            if used + w > avail {
                break;
            }
            used += w;
            keep += 1;
        }
        g.put_str(r2, 0, room2, "BYTE", pal.title);
        // Shown in the order Offset Byte Char Dec Changed.
        let order = [0, 1, 3, 4, 2];
        let text: Vec<&str> = order
            .iter()
            .filter(|&&i| i < keep)
            .map(|&i| fields[i].as_str())
            .collect();
        g.put_str(r2, 10.min(room2), avail, &text.join("  "), pal.normal);
        return;
    }
    let st = v.search_state();
    let esc: &'static str = match (&st.spec, st.forward) {
        (Some(_), true) => " ↓",
        (Some(_), false) => " ↑",
        (None, _) => "",
    };
    let items: [Item; 7] = [
        ("Esc", esc),
        ("C", "harset"),
        ("/ \\", " search"),
        ("+ - Space", " next"),
        ("^0-9", " mark"),
        ("Alt-0-9", " goto"),
        ("F3", " reload"),
    ];
    draw_menu_line(g, pal, r2, room2, "COMMANDS", &items);
}
