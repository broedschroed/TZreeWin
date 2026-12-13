// SPDX-License-Identifier: GPL-3.0-or-later

//! The Ctrl-F10 color screen: the areas with their colors, a sample of
//! them beside it (where there is room) and the keys.

use crate::colors::{color_name, Editor, Item, Scheme, ITEMS};
use crate::grid::{Grid, Style};

/// Width of the list of areas.
const LIST_W: usize = 56;
/// Width of the sample.
const SAMPLE_W: usize = 36;

/// The style an area is shown in.
fn shown(s: &Scheme, item: Item) -> Style {
    let p = s.palette_of(match item {
        Item::Dir | Item::File | Item::Global => item,
        _ => Item::General,
    });
    match item {
        Item::General => p.normal,
        Item::Border => p.border,
        Item::Title => p.title,
        Item::Keys => p.menu_key,
        Item::Dir | Item::File | Item::Global => p.list,
        Item::Tree => p.directory,
        Item::Bar => p.highlight,
        Item::Tag => p.tag,
        Item::Alert => p.error,
        Item::History => p.history,
        Item::View => p.view,
        Item::Hit => p.hit,
        Item::OtherHit => p.other_hit,
    }
}

pub(super) fn draw(g: &mut Grid, e: &Editor) {
    let s = &e.draft;
    let p = s.palette();
    let (cols, rows) = (g.cols, g.rows);
    if rows < 3 || cols < 20 {
        return;
    }
    g.put_str(0, 1, cols - 2, "Color configuration", p.title);
    // The list scrolls if the window is too low for all of it.
    let room = rows.saturating_sub(5).max(1);
    let first = (e.selected + 1).saturating_sub(room);
    let w = cols.min(LIST_W);
    let head = format!("  {:<24}{:<16}{}", "Area", "Text F5", "Background F6");
    g.put_str(1, 1, w.saturating_sub(1), &head, p.title);
    for (row, (i, &item)) in ITEMS.iter().enumerate().skip(first).take(room).enumerate() {
        let r = 2 + row;
        if i == e.selected {
            g.put(r, 1, '►', p.highlight);
        }
        // The name in its own colors: a swatch.
        g.put_str(
            r,
            3,
            22.min(w.saturating_sub(4)),
            item.label(),
            shown(s, item),
        );
        let (fg, bg) = s.get(item);
        let value = |g: &mut Grid, c: usize, text: String| {
            if c < w {
                g.put_str(r, c, w - c, &text, p.normal);
            }
        };
        value(g, 27, color_name(fg));
        value(g, 43, color_name(bg));
        if item == Item::Tag && w == LIST_W && cols < LIST_W + SAMPLE_W {
            let mode = if s.tagged_line { "line" } else { "mark" };
            g.put_str(r, 19, 6, mode, p.normal);
        }
    }
    if cols >= LIST_W + SAMPLE_W && rows >= 24 {
        sample(g, s, LIST_W + 1);
    }
    let tags = if s.tagged_line {
        "whole line"
    } else {
        "mark only"
    };
    let (first, second) = if e.confirm {
        ("Discard the changes? (Y/N)".to_owned(), String::new())
    } else {
        (
            format!("Up/Down area  F5/F6 text/background (Shift back)  Enter tagged: {tags}"),
            "F3 save  Esc cancel  Alt-F3 defaults".to_owned(),
        )
    };
    let style = if e.confirm { p.error } else { p.normal };
    g.put_str(rows - 2, 1, cols - 2, &first, style);
    g.put_str(rows - 1, 1, cols - 2, &second, p.normal);
}

/// Every area once, as it looks in the program, from column `x`.
fn sample(g: &mut Grid, s: &Scheme, x: usize) {
    let w = (g.cols - x - 1).min(SAMPLE_W);
    let p = s.palette();
    let line = |g: &mut Grid, r: usize, text: &str, style: Style| {
        g.fill(r, x, w, ' ', style);
        g.put_str(r, x, w, text, style);
    };
    let bar = "─".repeat(w);
    line(g, 2, &bar, p.border);
    line(g, 3, " DISK  titles", p.title);
    g.put_str(3, x + 14, 8, "- *.txt", p.error);

    let dir = s.palette_of(Item::Dir);
    line(g, 4, " ├──", dir.directory);
    g.put_str(4, x + 4, 12, "documents", dir.list);
    line(g, 5, " └──", dir.directory);
    g.put_str(5, x + 4, 12, "pictures", dir.highlight);

    let file = s.palette_of(Item::File);
    line(g, 7, "   report.txt", file.list);
    let tagged = if s.tagged_line { file.tag } else { file.list };
    let tag_bg = file.tag_bg.unwrap_or(file.list.bg);
    let tagged = Style {
        bg: if s.tagged_line { tag_bg } else { tagged.bg },
        ..tagged
    };
    line(g, 8, "   tagged.txt", tagged);
    g.put(
        8,
        x + 1,
        '◆',
        Style {
            bg: tag_bg,
            ..file.tag
        },
    );
    line(g, 9, "   selected.txt", file.highlight);
    let global = s.palette_of(Item::Global);
    line(g, 10, "   all/files/of/a/branch.txt", global.list);

    line(g, 12, " History", p.history);
    line(g, 13, " a  *.txt", p.history);
    line(g, 14, "    *.jpg", p.highlight);

    line(g, 16, " viewer: find the word word", p.view);
    g.put_str(16, x + 18, 4, "word", p.hit);
    g.put_str(16, x + 23, 4, "word", p.other_hit);
    line(g, 18, " ", p.normal);
    g.put_str(18, x + 1, 1, "F", p.menu_key);
    g.put_str(18, x + 2, 12, "ilter", p.normal);
}
