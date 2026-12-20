// SPDX-License-Identifier: GPL-3.0-or-later

//! The viewer screen (manual 3.8.2): path line, frame, text and hex rows,
//! position marker, menus and status, prompts, Line mode, search hits,
//! narrow sizes, empty files and wide characters.

use std::fs;
use std::path::{Path, PathBuf};

use tzw_core::app::App;
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_ui::grid::{default_palette, Grid, WIDE_CONTINUATION};
use tzw_ui::render::{render, sync_size, viewer_text_size};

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
    App::new(tree)
}

/// The viewer open on a file with `data`.
fn viewing(data: &[u8]) -> (tempfile::TempDir, App, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("view.txt");
    fs::write(&p, data).unwrap();
    let mut app = logged_app(t.path());
    app.open_viewer(&p);
    assert!(app.viewer().is_some());
    (t, app, p)
}

fn draw(app: &mut App, cols: usize, rows: usize) -> Grid {
    sync_size(app, cols, rows);
    render(app, cols, rows)
}

fn press(app: &mut App, keys: &[Key]) {
    for k in keys {
        app.handle_key(*k);
    }
}

fn row(g: &Grid, r: usize) -> String {
    g.text_of_row(r)
}

#[test]
fn text_mode_screen_layout() {
    let (_t, mut app, p) = viewing(b"hello\tworld\r\nsecond line\n");
    let g = draw(&mut app, 80, 24);
    assert!(row(&g, 0).starts_with(&p.display().to_string()));
    assert!(row(&g, 1).starts_with("┌───"));
    assert!(row(&g, 1).ends_with("──┐"));
    let r2 = row(&g, 2);
    assert!(r2.starts_with("│hello   world "), "{r2}");
    assert!(r2.ends_with(" │"));
    assert!(row(&g, 3).starts_with("│second line "));
    assert_eq!(row(&g, 4).trim_matches(|c| c == '│' || c == ' '), "");
    // The whole (short) file is on the page: the marker spans the border.
    assert_eq!(row(&g, 21), format!("└{}┘", "═".repeat(78)));
    let menu1 = row(&g, 22);
    assert!(
        menu1.starts_with("VIEW      Alpha  Backward  Dump  Find  Hex"),
        "{menu1}"
    );
    assert!(menu1.ends_with("00000000/00000019 100%"), "{menu1}");
    let menu2 = row(&g, 23);
    assert!(
        menu2.starts_with("COMMANDS  Esc  Charset  / \\ search"),
        "{menu2}"
    );
    assert!(menu2.ends_with("ALPHA  UTF-8  Tab 8"), "{menu2}");
}

#[test]
fn hex_mode_rows() {
    let (_t, mut app, _) = viewing(b"hello\tworld\r\nsecond line\n");
    app.handle_key(Key::char('h'));
    let g = draw(&mut app, 80, 24);
    assert_eq!(
        row(&g, 2),
        "│00000000  68 65 6C 6C 6F 09 77 6F  72 6C 64 0D 0A 73 65 63  hello○world♪◙sec  │"
    );
    assert!(row(&g, 3).starts_with("│00000010  6F 6E 64 20 6C 69 6E 65  0A"));
    assert!(row(&g, 23).ends_with("HEX  UTF-8"));
}

#[test]
fn position_marker_shows_the_visible_part() {
    let data: String = (0..1000).map(|i| format!("{i:04}\n")).collect();
    let (_t, mut app, _) = viewing(data.as_bytes());
    let g = draw(&mut app, 80, 24);
    let bottom = row(&g, 21);
    assert!(bottom.starts_with("└═"));
    assert!(bottom.contains('─'));
    assert!(row(&g, 22).ends_with("   1%"), "{}", row(&g, 22));
    app.handle_key(Key::plain(KeyCode::End));
    let g = draw(&mut app, 80, 24);
    assert!(row(&g, 21).ends_with("═┘"));
    assert!(row(&g, 22).ends_with("100%"));
}

#[test]
fn line_mode_highlights_the_line_and_shows_its_number() {
    let (_t, mut app, _) = viewing(b"one\ntwo\nthree\n");
    press(&mut app, &[Key::char('l'), Key::plain(KeyCode::Down)]);
    let g = draw(&mut app, 80, 24);
    let pal = default_palette();
    assert!(row(&g, 1).contains("┤Line 2├"), "{}", row(&g, 1));
    assert_eq!(g.cell(3, 1).bg, pal.highlight.bg);
    assert_eq!(g.cell(3, 40).bg, pal.highlight.bg);
    assert_eq!(g.cell(2, 1).bg, pal.normal.bg);
}

#[test]
fn search_hits_are_highlighted_and_the_arrow_shows_the_direction() {
    let (_t, mut app, _) = viewing(b"a foo b foo\n");
    app.handle_key(Key::char('f'));
    for c in "foo".chars() {
        app.handle_key(Key::char(c));
    }
    // The prompt with its options.
    let g = draw(&mut app, 80, 24);
    assert!(row(&g, 22).starts_with("Search ↓ (text, any case, each hit): foo"));
    assert!(g.cursor.is_some());
    app.handle_key(Key::plain(KeyCode::Enter));
    let g = draw(&mut app, 80, 24);
    let pal = default_palette();
    assert_eq!(g.cell(2, 3).bg, pal.highlight.bg, "current hit");
    assert_eq!(g.cell(2, 9).fg, pal.tag.fg, "other hit");
    assert_eq!(g.cell(2, 1).bg, pal.normal.bg);
    assert!(row(&g, 23).starts_with("COMMANDS  Esc ↓"));
}

#[test]
fn ruler_and_horizontal_scroll() {
    let (_t, mut app, _) = viewing(format!("{}\n", "abcdefghij".repeat(12)).as_bytes());
    app.handle_key(Key::char('r'));
    let g = draw(&mut app, 80, 24);
    assert!(
        row(&g, 1).starts_with("┌····+····1····+····2"),
        "{}",
        row(&g, 1)
    );
    app.handle_key(Key::plain(KeyCode::Right));
    let g = draw(&mut app, 80, 24);
    assert!(row(&g, 2).starts_with("│cdefghij"));
    assert!(row(&g, 1).starts_with("┌··+····1"));
}

#[test]
fn wide_characters_occupy_two_cells_and_scroll_cleanly() {
    let (_t, mut app, _) = viewing("日本語abc\n".as_bytes());
    let g = draw(&mut app, 20, 8);
    assert!(row(&g, 2).starts_with("│日本語abc "));
    assert_eq!(g.cell(2, 1).ch, '日');
    assert_eq!(g.cell(2, 2).ch, WIDE_CONTINUATION);
    // 18 columns are wider than the 9-column line: no horizontal scroll.
    app.handle_key(Key::plain(KeyCode::Right));
    assert_eq!(app.viewer().unwrap().left(), 0);
}

#[test]
fn wide_characters_cut_by_the_left_edge() {
    let (_t, mut app, _) = viewing(format!("日本語{}\n", "x".repeat(30)).as_bytes());
    sync_size(&mut app, 20, 8);
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    app.handle_key(Key::plain(KeyCode::Right));
    let g = render(&app, 20, 8);
    assert!(row(&g, 2).starts_with("│本語xxx"), "{}", row(&g, 2));
    app.handle_key(Key::plain(KeyCode::Left));
    app.handle_key(Key::new(KeyCode::Right, ctrl));
    let g = render(&app, 20, 8);
    // 20 columns: the line is 36 wide, at most 18 columns are hidden.
    assert_eq!(app.viewer().unwrap().left(), 18);
    assert!(
        row(&g, 2).starts_with("│xxxxxxxxxxxxxxxxxx│"),
        "{}",
        row(&g, 2)
    );
    // An odd offset cuts a wide character: its visible half is blank.
    app.handle_key(Key::new(KeyCode::Home, ctrl));
    app.viewer_mut().unwrap().set_size(18, 3);
    app.viewer_mut().unwrap().hscroll(1);
    let g = render(&app, 20, 8);
    assert!(row(&g, 2).starts_with("│ 本語xxx"), "{}", row(&g, 2));
}

#[test]
fn empty_file_renders_an_empty_frame() {
    let (_t, mut app, _) = viewing(b"");
    let g = draw(&mut app, 80, 24);
    assert_eq!(row(&g, 2), format!("│{}│", " ".repeat(78)));
    assert_eq!(row(&g, 21), format!("└{}┘", "─".repeat(78)));
    assert!(row(&g, 22).ends_with("00000000/00000000 100%"));
    app.handle_key(Key::char('h'));
    let g = draw(&mut app, 80, 24);
    assert_eq!(row(&g, 2), format!("│{}│", " ".repeat(78)));
}

#[test]
fn narrow_screens_clip_rows_and_menus() {
    let (_t, mut app, _) = viewing(b"hello world, a line longer than the window\n");
    app.handle_key(Key::char('h'));
    let g = draw(&mut app, 30, 8);
    assert_eq!(row(&g, 2), "│00000000  68 65 6C 6C 6F 20 │");
    assert_eq!(viewer_text_size(30, 8), (28, 3));
    for r in 0..8 {
        assert_eq!(row(&g, r).chars().count(), 30);
    }
    // Too small: a message, no panic.
    let g = draw(&mut app, 19, 8);
    assert!(row(&g, 4).starts_with("Viewer needs 20x6"));
}

#[test]
fn every_size_renders_without_panicking() {
    let mut data = "日本語 wide\ttab\r\n".repeat(50).into_bytes();
    data.extend_from_slice(&[0xff, 0xfe, 0, 1, 2]);
    let (_t, mut app, _) = viewing(&data);
    for mode in ['a', 'h', 'd', 'j', 'w'] {
        app.handle_key(Key::char(mode));
        app.handle_key(Key::plain(KeyCode::End));
        for cols in 1..=100 {
            for rows in [1, 2, 5, 6, 7, 24, 30] {
                let g = draw(&mut app, cols, rows);
                assert_eq!((g.cols, g.rows), (cols, rows));
            }
        }
        app.handle_key(Key::plain(KeyCode::Home));
    }
}

#[test]
fn window_title_shows_the_viewed_file() {
    let (_t, app, p) = viewing(b"x");
    assert!(tzw_ui::paint::window_title(&app).ends_with(&p.display().to_string()));
}

#[test]
fn rendering_only_reads_the_viewer() {
    let data: String = (0..100_000).map(|i| format!("line {i}\n")).collect();
    let (_t, mut app, _) = viewing(data.as_bytes());
    sync_size(&mut app, 80, 24);
    {
        let v = app.viewer_mut().unwrap();
        v.set_line_mode(true);
        v.goto_offset(900_000);
    }
    let before = app.viewer().unwrap().indexed_bytes();
    let g1 = render(&app, 80, 24);
    let g2 = render(&app, 80, 24);
    assert_eq!(g1, g2);
    assert_eq!(app.viewer().unwrap().indexed_bytes(), before);
    // The line number is not known yet: a placeholder.
    assert!(row(&g1, 1).contains("┤Line ?├"), "{}", row(&g1, 1));
}

/// Hex mode with the editor open on 40 bytes `00..40` (offsets as values).
fn editing() -> (tempfile::TempDir, App) {
    let data: Vec<u8> = (0x30..0x58).collect();
    let (t, mut app, _) = viewing(&data);
    press(&mut app, &[Key::char('h'), Key::char('e')]);
    assert!(app.viewer().unwrap().is_editing());
    (t, app)
}

fn typed(app: &mut App, s: &str) {
    for c in s.chars() {
        app.handle_key(Key::char(c));
    }
}

#[test]
fn hex_editor_cursor_is_marked_in_both_areas() {
    for (cols, rows) in [(80, 24), (110, 40)] {
        let (_t, mut app) = editing();
        let pal = default_palette();
        let g = draw(&mut app, cols, rows);
        // High digit of the first byte "30" at columns 11, 12; character at 61.
        assert_eq!(g.cell(2, 11).bg, pal.hit.bg, "{cols}x{rows} cursor digit");
        assert_eq!(g.cell(2, 11).ch, '3');
        assert_ne!(g.cell(2, 12).bg, pal.hit.bg, "low digit not marked");
        assert_eq!(g.cell(2, 61).ch, '0');
        assert_eq!(g.cell(2, 61).fg, pal.error.fg, "mirror character");
        // One digit typed: the cursor is on the low digit, the byte changed.
        typed(&mut app, "A");
        let g = draw(&mut app, cols, rows);
        assert_eq!(g.cell(2, 11).ch, 'A');
        assert_eq!(g.cell(2, 12).bg, pal.hit.bg, "low digit is the cursor");
        assert_ne!(g.cell(2, 11).bg, pal.hit.bg);
        assert_eq!(g.cell(2, 11).fg, pal.other_hit.fg, "changed digit");
    }
}

#[test]
fn hex_editor_text_area_cursor_and_mirror() {
    let (_t, mut app) = editing();
    let pal = default_palette();
    press(&mut app, &[Key::plain(KeyCode::Tab), Key::char('z')]);
    let g = draw(&mut app, 80, 24);
    // 'z' replaced the first byte: character cursor moved on to column 62.
    assert_eq!(g.cell(2, 61).ch, 'z');
    assert_eq!(g.cell(2, 61).fg, pal.other_hit.fg, "changed character");
    assert_eq!(g.cell(2, 62).bg, pal.hit.bg, "text cursor");
    // The mirror is the two digits of the second byte "31".
    assert_eq!(g.cell(2, 11).ch, '7', "7A written to the first byte");
    assert_eq!(g.cell(2, 14).ch, '3');
    assert_eq!(g.cell(2, 14).fg, pal.error.fg);
    assert_eq!(g.cell(2, 15).ch, '1');
    assert_eq!(g.cell(2, 15).fg, pal.error.fg);
}

#[test]
fn hex_editor_marks_every_changed_byte_and_counts_them() {
    let (_t, mut app) = editing();
    let pal = default_palette();
    typed(&mut app, "ffee");
    // Re-typing the original value is no change.
    typed(&mut app, "32");
    let g = draw(&mut app, 80, 24);
    for c in [11, 12, 14, 15] {
        assert_eq!(g.cell(2, c).fg, pal.other_hit.fg, "digit column {c}");
    }
    assert_eq!(g.cell(2, 17).fg, pal.normal.fg, "unchanged byte");
    assert!(row(&g, 23).contains("Changed 2"), "{}", row(&g, 23));
}

#[test]
fn hex_editor_menu_line_and_info_field() {
    for (cols, rows) in [(80, 24), (110, 40)] {
        let (_t, mut app) = editing();
        typed(&mut app, "a");
        let g = draw(&mut app, cols, rows);
        let m = row(&g, rows - 2);
        assert!(
            m.starts_with(
                "EDIT      Tab area  Enter save  F8 undo  Esc cancel  PgUp/PgDn save+page"
            ),
            "{m}"
        );
        assert!(m.trim_end().chars().count() <= 80);
        let i = row(&g, rows - 1);
        assert!(
            i.starts_with("BYTE      Offset 00000000  Byte A0  Char "),
            "{i}"
        );
        assert!(i.contains("Dec 160"), "{i}");
        assert!(i.contains("Changed 1"), "{i}");
        assert!(i.ends_with("HEX  UTF-8"), "{i}");
    }
}

#[test]
fn hex_editor_info_follows_the_cursor() {
    let (_t, mut app) = editing();
    press(
        &mut app,
        &[Key::plain(KeyCode::Down), Key::plain(KeyCode::Right)],
    );
    let g = draw(&mut app, 80, 24);
    let i = row(&g, 23);
    assert!(
        i.starts_with("BYTE      Offset 00000011  Byte 41  Char A  Dec 65  Changed 0"),
        "{i}"
    );
}

#[test]
fn hex_editor_messages_replace_the_menu_line() {
    let (_t, mut app) = editing();
    typed(&mut app, "ab");
    app.handle_key(Key::plain(KeyCode::F(8)));
    let g = draw(&mut app, 80, 24);
    assert!(row(&g, 22).starts_with("Changes undone"), "{}", row(&g, 22));
    press(&mut app, &[Key::plain(KeyCode::Esc)]);
    let g = draw(&mut app, 80, 24);
    assert!(row(&g, 22).starts_with("VIEW "), "{}", row(&g, 22));
    assert!(row(&g, 22).ends_with("%"));
    assert!(row(&g, 23).starts_with("COMMANDS"));
    let pal = default_palette();
    assert_ne!(g.cell(2, 11).bg, pal.hit.bg, "no cursor outside the editor");
}

#[test]
fn hex_editor_scrolls_left_to_keep_the_cursor_visible() {
    let (_t, mut app) = editing();
    let pal = default_palette();
    app.handle_key(Key::plain(KeyCode::Tab));
    // Last byte of the page: the character area lies far to the right.
    app.handle_key(Key::plain(KeyCode::End));
    let g = draw(&mut app, 40, 10);
    let v = app.viewer().unwrap();
    let (r, c) = v.edit_cursor_cell().unwrap();
    assert!(v.left() > 0, "the row was scrolled");
    let x = 1 + c - v.left();
    assert!(x < 39, "inside the frame");
    assert_eq!(g.cell(2 + r, x).bg, pal.hit.bg);
    assert!(row(&g, 8).starts_with("EDIT"), "{}", row(&g, 8));
}

#[test]
fn hex_editor_shows_no_search_marks() {
    let (_t, mut app, _) = viewing(b"foo bar foo bar foo bar foo bar foo bar\n");
    press(&mut app, &[Key::char('f')]);
    typed(&mut app, "foo");
    app.handle_key(Key::plain(KeyCode::Enter));
    press(&mut app, &[Key::char('h'), Key::char('e')]);
    assert!(app.viewer().unwrap().is_editing());
    let pal = default_palette();
    let g = draw(&mut app, 80, 24);
    for r in 2..6 {
        for c in 1..79 {
            let cell = g.cell(r, c);
            if cell.ch == ' ' {
                continue;
            }
            let cursor = cell.bg == pal.hit.bg && cell.fg == pal.hit.fg;
            let is_first = r == 2 && (c == 11 || c == 61);
            assert!(!cursor || is_first, "stray hit mark at {r},{c}");
            assert_ne!(cell.fg, pal.other_hit.fg, "changed-looking cell {r},{c}");
        }
    }
}

#[test]
fn hex_editor_mirror_uses_the_viewer_background_and_bold() {
    let (_t, mut app) = editing();
    let pal = default_palette();
    let g = draw(&mut app, 80, 24);
    let m = g.cell(2, 61);
    assert_eq!(m.bg, pal.view.bg);
    assert_eq!(m.fg, pal.error.fg);
    assert!(m.bold);
}

#[test]
fn hex_editor_info_line_never_cuts_a_field() {
    let data: Vec<u8> = (0x30..0x70).collect();
    let (_t, mut app, _) = viewing(&data);
    // Windows-1252 and Mask (the charset key prompt differs by version: use
    // the viewer API when present).
    {
        let v = app.viewer_mut().unwrap();
        v.set_charset(tzw_core::viewer::Charset::Windows1252);
        v.set_mask(true);
    }
    press(&mut app, &[Key::char('h'), Key::char('e')]);
    typed(&mut app, "a1b2c3d4e5f6a7b8c9d0e1f2");
    let g = draw(&mut app, 80, 24);
    let i = row(&g, 23);
    assert!(i.starts_with("BYTE      Offset 0000000C  Byte "), "{i}");
    let changed: Vec<&str> = i.split("Changed ").collect();
    if changed.len() == 2 {
        let n = changed[1].split_whitespace().next().unwrap();
        assert_eq!(n, "12", "{i}");
    }
    // Whatever is shown is a whole field.
    for part in ["Char", "Dec"] {
        if let Some(p) = i.find(part) {
            assert!(i[p..].len() > part.len() + 1, "{i}");
        }
    }
}

#[test]
fn hex_editor_scrolls_on_cursor_moves() {
    let (_t, mut app) = editing();
    let pal = default_palette();
    draw(&mut app, 40, 10);
    assert_eq!(app.viewer().unwrap().left(), 0);
    press(
        &mut app,
        &[Key::plain(KeyCode::Tab), Key::plain(KeyCode::End)],
    );
    let g = draw(&mut app, 40, 10);
    let v = app.viewer().unwrap();
    assert!(v.left() > 0, "moving the cursor scrolled the row");
    let (r, c) = v.edit_cursor_cell().unwrap();
    assert_eq!(g.cell(2 + r, 1 + c - v.left()).bg, pal.hit.bg);
}

#[test]
fn the_first_menu_line_lists_edit_in_hex_mode_only() {
    let (_t, mut app, _p) = viewing(&[0x41; 64]);
    let g = draw(&mut app, 110, 24);
    let alpha_menu = row(&g, 22);
    assert!(!alpha_menu.contains("Edit"), "{alpha_menu}");
    press(&mut app, &[Key::char('h')]);
    let g = draw(&mut app, 110, 24);
    let hex_menu = row(&g, 22);
    assert!(
        hex_menu.starts_with("VIEW      Alpha  Backward  Dump  Edit  Find  Hex"),
        "{hex_menu}"
    );
}
