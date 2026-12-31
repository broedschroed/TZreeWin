// SPDX-License-Identifier: GPL-3.0-or-later

//! Grid renderer: layout of the main display (manual section 1), highlight
//! colors, tag marker (2.10), filter indicator (1.7.1, 1.7.3), statistics
//! (1.6.1), expanded file windows (1.2.2), prompts and size limits.

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

use tzw_core::app::App;
use tzw_core::filter::Date;
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::localtime::Zone;
use tzw_core::mounts::Mounts;
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_core::view::{EXT_DEFAULT, EXT_MAX};
use tzw_ui::grid::{default_palette, str_width, Grid};
use tzw_ui::render::{page_rows_for, render, render_with, Held, RenderCtx};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// 2026-01-02 03:04:05 UTC.
const MTIME: u64 = 1_767_323_045;

fn set_mtime(p: &Path, secs: u64) {
    let f = fs::OpenOptions::new().write(true).open(p).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

fn write(p: &Path, size: usize) {
    fs::write(p, vec![b'x'; size]).unwrap();
    set_mtime(p, MTIME);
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
    app.set_today(Date {
        y: 2026,
        m: 12,
        d: 12,
    });
    // Most tests look for whole names.
    app.set_ext_width(0);
    app
}

/// root: a.txt(100) b.bin(2000) c.txt(5)
/// root/docs: readme.txt(10)
/// root/docs/sub: deep.txt(7)
/// root/src: main.rs(1234)
/// root/zeta: (empty)
/// Directory rows: root, docs, sub, src, zeta. Total 6 files, 3356 bytes.
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir_all(p.join("docs/sub")).unwrap();
    fs::create_dir(p.join("src")).unwrap();
    fs::create_dir(p.join("zeta")).unwrap();
    for (n, size) in [
        ("a.txt", 100),
        ("b.bin", 2000),
        ("c.txt", 5),
        ("docs/readme.txt", 10),
        ("docs/sub/deep.txt", 7),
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

/// Renders after telling the app the real list height (as the GUI does).
fn draw(app: &mut App, cols: usize, rows: usize) -> Grid {
    app.set_page_rows(page_rows_for(app, cols, rows));
    render_with(app, cols, rows, &ctx())
}

fn key(code: KeyCode) -> Key {
    Key::plain(code)
}

fn ctrl(code: KeyCode) -> Key {
    Key::new(
        code,
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )
}

fn press(app: &mut App, keys: &[Key]) {
    for k in keys {
        app.handle_key(*k);
    }
}

fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        app.handle_key(Key::char(c));
    }
}

fn rows_text(g: &Grid) -> Vec<String> {
    (0..g.rows).map(|r| g.text_of_row(r)).collect()
}

/// First row below the title and path lines whose text contains `needle`.
fn find_row(g: &Grid, needle: &str) -> Option<usize> {
    (2..g.rows).find(|&r| g.text_of_row(r).contains(needle))
}

/// Like [`find_row`], but only searches the left area (directory and file
/// windows), not the right-hand boxes.
fn find_file_row(g: &Grid, needle: &str) -> Option<usize> {
    (2..g.rows).find(|&r| {
        let text = g.text_of_row(r);
        let right = right_panel(g, r);
        let left_len = text.chars().count() - right.chars().count() - 1;
        let left: String = text.chars().take(left_len).collect();
        left.contains(needle)
    })
}

/// Column (in cells) where `needle` starts in row `r`.
fn col_of(g: &Grid, r: usize, needle: &str) -> Option<usize> {
    let text = g.text_of_row(r);
    let byte = text.find(needle)?;
    Some(str_width(&text[..byte]))
}

fn is_highlight(g: &Grid, r: usize, c: usize) -> bool {
    let p = default_palette();
    let cell = &g.cells[r * g.cols + c];
    cell.fg == p.highlight.fg && cell.bg == p.highlight.bg
}

/// The statistics line following the header `section` ("Total",
/// "Matching", "Tagged") and the label `label` ("Files", "Bytes").
fn stat(g: &Grid, section: &str, label: &str) -> String {
    let start = (0..g.rows)
        .find(|&r| right_panel(g, r).trim() == section)
        .unwrap_or_else(|| panic!("no section {section:?}:\n{}", rows_text(g).join("\n")));
    let r = (start + 1..g.rows)
        .find(|&r| right_panel(g, r).trim_start().starts_with(label))
        .unwrap();
    right_panel(g, r)
        .trim()
        .trim_start_matches(label)
        .trim()
        .to_string()
}

/// Text of the right-hand boxes in row `r` (between the middle and the
/// right border; empty for rows without boxes).
fn right_panel(g: &Grid, r: usize) -> String {
    let text: Vec<char> = g.text_of_row(r).chars().collect();
    let end = text.len() - 1;
    match (1..end).rev().find(|&c| "│├┤┬┴┼".contains(text[c])) {
        Some(mid) => text[mid + 1..end].iter().collect(),
        None => String::new(),
    }
}

// ---------------------------------------------------------------------------
// Base layout
// ---------------------------------------------------------------------------

#[test]
fn base_layout_80x24() {
    let (t, mut app) = sample();
    let g = draw(&mut app, 80, 24);
    assert_eq!((g.cols, g.rows, g.cells.len()), (80, 24, 80 * 24));
    let rows = rows_text(&g);
    for (r, text) in rows.iter().enumerate() {
        assert_eq!(text.chars().count(), 80, "row {r}: {text:?}");
    }
    let root = t.path().to_string_lossy().into_owned();
    // Title line and path identification line with the date (1.0 picture).
    // macOS temp paths are long; the title may be truncated, starting with '…'.
    assert!(
        rows[0].contains("TZreeWin") || rows[0].starts_with('…'),
        "{}",
        rows[0]
    );
    assert!(
        rows[1].starts_with("  "),
        "no filter indicator: {}",
        rows[1]
    );
    assert!(rows[1].contains(&root));
    assert!(rows[1].trim_end().ends_with("2026-12-12 10:00"));
    // Frame.
    assert!(rows[2].starts_with('┌') && rows[2].ends_with('┐'));
    assert!(rows[2].contains('┬'));
    assert!(rows[21].starts_with('└') && rows[21].ends_with('┘'));
    assert!(rows[21].contains('┴'));
    // Directory window with branch characters.
    assert!(rows[3].starts_with('│'));
    // macOS temp paths exceed the tree window width; the unique dir suffix is
    // truncated (shown as "…/T/.tmp→"). Verify full path on Linux; on macOS
    // only check that the path was truncated (rows 4-7 verify the content).
    #[cfg(not(target_os = "macos"))]
    assert!(rows[3].contains(&root), "row3: {}", rows[3]);
    #[cfg(target_os = "macos")]
    assert!(
        rows[3].contains('→') || rows[3].contains(&root),
        "row3: {}",
        rows[3]
    );
    assert!(rows[4].contains("├──docs"), "{}", rows[4]);
    assert!(rows[5].contains("│  └──sub"), "{}", rows[5]);
    assert!(rows[6].contains("├──src"), "{}", rows[6]);
    assert!(rows[7].contains("└──zeta"), "{}", rows[7]);
    // Small file window below a separator line.
    let sep = (8..21).find(|&r| rows[r].starts_with('├')).unwrap();
    let a = find_row(&g, "a.txt").unwrap();
    let b = find_row(&g, "b.bin").unwrap();
    let c = find_row(&g, "c.txt").unwrap();
    assert_eq!((a, b, c), (sep + 1, sep + 2, sep + 3));
    // Sizes right-aligned in one column, dates aligned.
    let end = |r: usize, n: &str| col_of(&g, r, n).unwrap() + n.len();
    assert_eq!(end(a, "100"), end(b, "2,000"));
    assert_eq!(end(a, "100"), end(c, " 5"));
    assert_eq!(
        col_of(&g, a, "2026-01-02 03:04"),
        col_of(&g, c, "2026-01-02 03:04")
    );
    // Right-hand boxes: FILE filter, DISK spec, statistics.
    assert!(right_panel(&g, 3).contains("FILE"));
    assert!(right_panel(&g, 3).contains("*.*"));
    assert!(find_row(&g, "DISK").is_some());
    assert_eq!(stat(&g, "Total", "Files"), "6");
    assert_eq!(stat(&g, "Total", "Bytes"), "3,356");
    // Menu lines of the Directory Window.
    assert!(rows[22].contains("DIR") && rows[22].contains("Branch"));
    assert!(rows[22].contains("Showall") && rows[22].contains("Global"));
    assert!(rows[23].contains("COMMANDS"));
    assert_eq!(g.cursor, None);
}

#[test]
fn base_layout_120x40() {
    let (_t, mut app) = sample();
    let g = draw(&mut app, 120, 40);
    let rows = rows_text(&g);
    assert_eq!(rows.len(), 40);
    for text in &rows {
        assert_eq!(text.chars().count(), 120);
    }
    assert!(rows[2].starts_with('┌') && rows[2].ends_with('┐'));
    assert!(rows[37].starts_with('└') && rows[37].ends_with('┘'));
    assert!(rows[38].contains("DIR"));
    assert!(rows[4].contains("├──docs"));
    // The small file window is larger at 40 rows.
    let sep = (8..37).rev().find(|&r| rows[r].starts_with('├')).unwrap();
    assert!(37 - sep - 1 > 5, "small file window too small: sep {sep}");
    assert_eq!(stat(&g, "Matching", "Files"), "6");
}

// ---------------------------------------------------------------------------
// Highlight and scrolling
// ---------------------------------------------------------------------------

#[test]
fn current_directory_is_inverted() {
    let (_t, mut app) = sample();
    let g = draw(&mut app, 80, 24);
    let root_col = 2;
    assert!(is_highlight(&g, 3, root_col));
    let docs = col_of(&g, 4, "docs").unwrap();
    assert!(!is_highlight(&g, 4, docs));

    press(&mut app, &[key(KeyCode::Down)]);
    let g = draw(&mut app, 80, 24);
    assert!(!is_highlight(&g, 3, root_col));
    for c in docs..docs + 4 {
        assert!(is_highlight(&g, 4, c));
    }
    // The tree characters are not part of the highlight.
    assert!(!is_highlight(&g, 4, docs - 1));
}

#[test]
fn long_directory_list_scrolls() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..40 {
        fs::create_dir(t.path().join(format!("d{i:02}"))).unwrap();
    }
    let mut app = logged_app(t.path());
    for (cols, rows) in [(80, 24), (120, 40)] {
        let h = page_rows_for(&app, cols, rows);
        press(&mut app, &[key(KeyCode::Home)]);
        let g = draw(&mut app, cols, rows);
        // Rows: root, d00, d01, ...: the window ends with d(h-2).
        assert_eq!(find_row(&g, "d00"), Some(4));
        assert_eq!(find_row(&g, &format!("d{:02}", h - 2)), Some(3 + h - 1));
        assert_eq!(find_row(&g, &format!("d{:02}", h - 1)), None);

        press(&mut app, &[key(KeyCode::End)]);
        let g = draw(&mut app, cols, rows);
        let last = 3 + h - 1;
        assert_eq!(find_row(&g, "└──d39"), Some(last));
        let c = col_of(&g, last, "d39").unwrap();
        assert!(is_highlight(&g, last, c));
        // First visible row: list length 41 (root + 40), window height h.
        let first = format!("d{:02}", 41 - h - 1);
        assert_eq!(find_row(&g, &first), Some(3), "{cols}x{rows}");
        assert_eq!(app.pane().scroll, 41 - h);
    }
}

#[test]
fn file_window_scrolls_and_highlights_whole_row() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..50 {
        write(&t.path().join(format!("f{i:02}.txt")), i);
    }
    let mut app = logged_app(t.path());
    press(&mut app, &[key(KeyCode::Enter)]);
    let h = page_rows_for(&app, 80, 24);
    assert!(h > 12);
    let g = draw(&mut app, 80, 24);
    assert_eq!(find_file_row(&g, "f00.txt"), Some(3));
    assert!(is_highlight(&g, 3, 1) && is_highlight(&g, 3, 30));
    assert!(!is_highlight(&g, 4, 30));

    press(&mut app, &[key(KeyCode::End)]);
    let g = draw(&mut app, 80, 24);
    assert_eq!(find_file_row(&g, "f49.txt"), Some(3 + h - 1));
    assert_eq!(find_file_row(&g, &format!("f{:02}.txt", 50 - h)), Some(3));
    assert!(is_highlight(&g, 3 + h - 1, 10));
    // Ordinal on the bottom border (1, ord).
    assert!(g.text_of_row(21).contains("50/50"), "{}", g.text_of_row(21));
}

// ---------------------------------------------------------------------------
// Tags, filter indicator, statistics
// ---------------------------------------------------------------------------

#[test]
fn tagged_file_has_diamond_left_of_name() {
    let (_t, mut app) = sample();
    press(&mut app, &[key(KeyCode::Enter), Key::char('t')]);
    let g = draw(&mut app, 80, 24);
    let a = find_file_row(&g, "a.txt").unwrap();
    assert!(g.text_of_row(a).contains("◆a.txt"), "{}", g.text_of_row(a));
    let b = find_file_row(&g, "b.bin").unwrap();
    assert!(g.text_of_row(b).contains(" b.bin"));
    assert!(!g.text_of_row(b).contains('◆'));
    let p = default_palette();
    let d = col_of(&g, a, "◆").unwrap();
    assert_eq!(g.cells[a * 80 + d].fg, p.tag.fg);
    // The small file window shows the marker too.
    press(&mut app, &[key(KeyCode::Esc)]);
    let g = draw(&mut app, 80, 24);
    assert!(find_file_row(&g, "◆a.txt").is_some());
    assert_eq!(stat(&g, "Tagged", "Files"), "1");
    assert_eq!(stat(&g, "Tagged", "Bytes"), "100");
}

#[test]
fn filter_indicator_and_filter_box() {
    let (_t, mut app) = sample();
    press(&mut app, &[Key::char('f')]);
    typ(&mut app, "*.txt");
    press(&mut app, &[key(KeyCode::Enter)]);
    let g = draw(&mut app, 80, 24);
    let p = default_palette();
    assert!(g.text_of_row(1).starts_with("- "), "{}", g.text_of_row(1));
    assert_eq!(g.cells[80].fg, p.filter_active.fg);
    assert!(right_panel(&g, 3).contains("*.txt"));
    assert_eq!(find_row(&g, "b.bin"), None);
    assert!(find_row(&g, "a.txt").is_some());
    // Matching statistics over the disk (Directory Window, 1.6.1).
    assert_eq!(stat(&g, "Total", "Files"), "6");
    assert_eq!(stat(&g, "Matching", "Files"), "4");
    assert_eq!(stat(&g, "Matching", "Bytes"), "122");
}

#[test]
fn tags_only_indicator() {
    let (_t, mut app) = sample();
    press(
        &mut app,
        &[key(KeyCode::Enter), Key::char('t'), key(KeyCode::Esc)],
    );
    press(&mut app, &[ctrl(KeyCode::Enter)]);
    assert!(app.pane().tags_only);
    let g = draw(&mut app, 80, 24);
    assert!(g.text_of_row(1).starts_with("◆ "), "{}", g.text_of_row(1));
    let p = default_palette();
    assert_eq!(g.cells[80].fg, p.tags_only.fg);
    assert!(find_row(&g, "a.txt").is_some());
    assert_eq!(find_row(&g, "c.txt"), None);
}

#[test]
fn file_window_path_line_and_current_file_stats() {
    let (_t, mut app) = sample();
    press(&mut app, &[key(KeyCode::Enter), key(KeyCode::Down)]);
    let g = draw(&mut app, 80, 24);
    // The full path may be truncated on macOS (long /var/folders/… temp paths);
    // the filename always appears in the path line.
    assert!(g.text_of_row(1).contains("b.bin"), "{}", g.text_of_row(1));
    assert!(find_row(&g, "DIRECTORY").is_some());
    assert_eq!(stat(&g, "Matching", "Files"), "3");
    assert_eq!(stat(&g, "Matching", "Bytes"), "2,105");
    assert!(g.text_of_row(22).contains("FILE"));
}

// ---------------------------------------------------------------------------
// Expanded file windows (1.2.2)
// ---------------------------------------------------------------------------

#[test]
fn branch_showall_global_windows() {
    let (_t, mut app) = sample();
    press(&mut app, &[key(KeyCode::Down), Key::char('b')]);
    let g = draw(&mut app, 80, 24);
    assert!(find_row(&g, "BRANCH").is_some());
    assert!(find_row(&g, "readme.txt").is_some());
    let deep = find_row(&g, "deep.txt").unwrap();
    assert!(
        g.text_of_row(deep).contains("docs/sub"),
        "{}",
        g.text_of_row(deep)
    );
    assert_eq!(find_row(&g, "a.txt"), None);
    assert_eq!(stat(&g, "Matching", "Files"), "2");
    // No directory tree in the expanded window.
    assert_eq!(find_row(&g, "──sub"), None);

    press(&mut app, &[key(KeyCode::Esc), Key::char('s')]);
    let g = draw(&mut app, 80, 24);
    assert!(find_row(&g, "SHOWALL").is_some());
    for n in [
        "a.txt",
        "b.bin",
        "c.txt",
        "readme.txt",
        "deep.txt",
        "main.rs",
    ] {
        assert!(find_row(&g, n).is_some(), "{n} missing");
    }
    assert_eq!(stat(&g, "Matching", "Files"), "6");

    press(&mut app, &[key(KeyCode::Esc), Key::char('g')]);
    let g = draw(&mut app, 120, 40);
    assert!(find_row(&g, "GLOBAL").is_some());
    let m = find_row(&g, "main.rs").unwrap();
    assert!(g.text_of_row(m).contains("src"));
}

#[test]
fn empty_and_non_matching_file_windows_show_a_message() {
    let (_t, mut app) = sample();
    // zeta is empty.
    press(&mut app, &[key(KeyCode::End)]);
    let g = draw(&mut app, 80, 24);
    assert!(find_row(&g, "No files").is_some());
    press(&mut app, &[key(KeyCode::Home), Key::char('f')]);
    typ(&mut app, "*.none");
    press(&mut app, &[key(KeyCode::Enter)]);
    let g = draw(&mut app, 80, 24);
    assert!(find_row(&g, "No files match the filter").is_some());
}

// ---------------------------------------------------------------------------
// Prompts, quit confirmation, message line
// ---------------------------------------------------------------------------

#[test]
fn prompt_line_and_cursor() {
    let (_t, mut app) = sample();
    press(&mut app, &[Key::char('f')]);
    typ(&mut app, "*.t");
    let g = draw(&mut app, 80, 24);
    assert!(
        g.text_of_row(22).starts_with("Filter: *.t"),
        "{}",
        g.text_of_row(22)
    );
    assert!(g.text_of_row(23).contains("Esc"));
    assert_eq!(g.cursor, Some((22, 11)));
    press(&mut app, &[key(KeyCode::Left)]);
    let g = draw(&mut app, 80, 24);
    assert_eq!(g.cursor, Some((22, 10)));
}

#[test]
fn long_prompt_input_scrolls_to_keep_the_cursor_visible() {
    let (_t, mut app) = sample();
    press(&mut app, &[Key::char('f')]);
    let long = "x".repeat(150);
    typ(&mut app, &long);
    typ(&mut app, "END");
    let g = draw(&mut app, 80, 24);
    let (r, c) = g.cursor.unwrap();
    assert_eq!(r, 22);
    assert!(c < 80);
    assert!(g.text_of_row(22).contains("END"));
    assert_eq!(g.text_of_row(22).chars().count(), 80);
}

#[test]
fn quit_confirmation() {
    let (_t, mut app) = sample();
    press(&mut app, &[Key::char('q')]);
    let g = draw(&mut app, 80, 24);
    assert!(g.text_of_row(22).contains("Quit TZreeWin? (Y/N)"));
    assert!(!g.text_of_row(22).contains("Branch"));
}

#[test]
fn status_message_line() {
    let (_t, mut app) = sample();
    app.set_message("No tagged files match the filter");
    let g = draw(&mut app, 80, 24);
    let r = find_row(&g, "No tagged files match the filter").unwrap();
    assert!(r >= 22);
    let p = default_palette();
    let c = col_of(&g, r, "No tagged").unwrap();
    assert_eq!(g.cells[r * 80 + c].fg, p.error.fg);
}

#[test]
fn status_message_goes_to_the_statistics_panel_when_it_fits() {
    let (_t, mut app) = sample();
    app.set_message("No tagged files match the filter");
    let g = draw(&mut app, 120, 40);
    let r = find_row(&g, "No tagged files").unwrap();
    // In the right-hand panel, above the bottom border, and in error color.
    assert!(r < 38, "row {r}");
    assert!(right_panel(&g, r).contains("No tagged files"));
    let c = col_of(&g, r, "No tagged").unwrap();
    assert!(c > 120 - 34, "column {c}");
    assert_eq!(g.cells[r * 120 + c].fg, default_palette().error.fg);
    // The menu's first line stays.
    assert!(g.text_of_row(38).contains("DIR"));
    assert!(find_row(&g, "DISK Statistics").is_some());
}

#[test]
fn a_long_status_message_wraps_in_the_statistics_panel() {
    let (_t, mut app) = sample();
    app.set_message("Cannot read /a/very/long/path/name/that/does/not/fit: Permission denied");
    let g = draw(&mut app, 120, 40);
    let first = find_row(&g, "Cannot read").unwrap();
    assert!(!right_panel(&g, first + 1).trim().is_empty());
    assert!(g.text_of_row(38).contains("DIR"));
}

#[test]
fn status_message_keeps_the_menu_line_when_the_panel_is_too_short() {
    let (_t, mut app) = sample();
    app.set_message("No tagged files match the filter");
    let g = draw(&mut app, 80, 24);
    assert!(find_row(&g, "No tagged files").unwrap() >= 22);
}

#[test]
fn new_date_is_listed_in_the_menus_of_a_normal_sized_window() {
    // Directory window: the commands line.
    let (_t, mut app) = sample();
    let g = draw(&mut app, 110, 40);
    let menu: String = (g.rows - 2..g.rows).map(|r| g.text_of_row(r)).collect();
    assert!(menu.contains("New date"), "{menu}");
    // File window, Ctrl held: the tagged commands.
    press(&mut app, &[key(KeyCode::Enter)]);
    assert!(matches!(app.window(), tzw_core::keys::Window::File(_)));
    let g = draw(&mut app, 110, 40);
    let menu: String = (g.rows - 2..g.rows).map(|r| g.text_of_row(r)).collect();
    assert!(menu.contains("FILE"), "{menu}");
    assert!(menu.contains("New date"), "{menu}");
}

// ---------------------------------------------------------------------------
// Size limits, names, dates
// ---------------------------------------------------------------------------

#[test]
fn too_small_shows_a_message() {
    let (_t, app) = sample();
    for (cols, rows) in [(79, 24), (80, 23), (40, 10)] {
        let g = render(&app, cols, rows);
        assert_eq!((g.cols, g.rows, g.cells.len()), (cols, rows, cols * rows));
        let all = rows_text(&g).join("\n");
        assert!(all.contains("80x24"), "{cols}x{rows}: {all}");
        assert!(!all.contains("Branch"));
    }
    for (cols, rows) in [(0, 0), (0, 30), (100, 0), (5, 1)] {
        let g = render(&app, cols, rows);
        assert_eq!(g.cells.len(), cols * rows);
    }
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS rejects non-UTF-8 byte sequences in filenames
fn non_utf8_wide_and_control_names_keep_columns_aligned() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    let bad = std::ffi::OsStr::from_bytes(b"bad\xffname");
    write(&p.join(bad), 11);
    write(&p.join("日本語.txt"), 22);
    write(&p.join("bell\x07x"), 33);
    write(&p.join("plain"), 44);
    write(&p.join("宽".repeat(60)), 55);
    let mut app = logged_app(p);
    press(&mut app, &[key(KeyCode::Enter)]);
    let g = draw(&mut app, 80, 24);
    let rows: Vec<usize> = ["bad\u{FFFD}name", "日本語.txt", "bell?x", "plain", "宽宽宽"]
        .iter()
        .map(|n| find_file_row(&g, n).unwrap_or_else(|| panic!("{n} missing")))
        .collect();
    let ends: Vec<usize> = rows
        .iter()
        .zip(["11", "22", "33", "44", "55"])
        .map(|(&r, s)| col_of(&g, r, s).unwrap() + 2)
        .collect();
    assert!(ends.iter().all(|&e| e == ends[0]), "{ends:?}");
    for &r in &rows {
        let text = g.text_of_row(r);
        assert_eq!(str_width(&text), 80, "{text:?}");
        assert!(text.ends_with(['│', '┤']), "{text:?}");
    }
    // Path line with a wide name does not overflow either.
    press(&mut app, &[key(KeyCode::End)]);
    let g = draw(&mut app, 80, 24);
    assert_eq!(str_width(&g.text_of_row(1)), 80);
}

#[test]
fn file_dates_use_the_given_zone() {
    let (_t, mut app) = sample();
    app.set_page_rows(page_rows_for(&app, 80, 24));
    let c = RenderCtx {
        zone: Zone::Fixed(3600),
        ..ctx()
    };
    let g = render_with(&app, 80, 24, &c);
    let a = find_row(&g, "a.txt").unwrap();
    assert!(
        g.text_of_row(a).contains("2026-01-02 04:04"),
        "{}",
        g.text_of_row(a)
    );
}

#[test]
fn highlight_is_inverted_normal_text() {
    let p = default_palette();
    assert_eq!(p.highlight.fg, p.normal.bg);
    assert_eq!(p.highlight.bg, p.normal.fg);
}

// ---------------------------------------------------------------------------
// Review round 1: total path line, ord clamp, smoke tests, odd names
// ---------------------------------------------------------------------------

#[test]
fn overlong_datetime_does_not_break_the_path_line() {
    let (t, app) = sample();
    for len in [76, 77, 78, 90, 200] {
        let c = RenderCtx {
            datetime: "9".repeat(len),
            ..RenderCtx::default()
        };
        let g = render_with(&app, 80, 24, &c);
        let row = g.text_of_row(1);
        assert_eq!(str_width(&row), 80, "{len}: {row:?}");
        let root = t.path().to_string_lossy().into_owned();
        assert!(row.contains(&root[root.len() - 5..]), "{len}: {row:?}");
    }
}

#[test]
fn ord_after_the_list_shrinks() {
    let (_t, mut app) = sample();
    press(&mut app, &[key(KeyCode::Enter), key(KeyCode::End)]);
    let g = draw(&mut app, 80, 24);
    assert!(g.text_of_row(21).contains("3/3"));
    press(&mut app, &[Key::char('f')]);
    typ(&mut app, "a.*");
    press(&mut app, &[key(KeyCode::Enter)]);
    let g = draw(&mut app, 80, 24);
    assert!(g.text_of_row(21).contains("1/1"), "{}", g.text_of_row(21));
}

type State = fn(&mut App);

fn states() -> Vec<(&'static str, State)> {
    vec![
        ("directory window", |_| {}),
        ("file window", |a| press(a, &[key(KeyCode::Enter)])),
        ("empty file list", |a| {
            press(a, &[key(KeyCode::End), key(KeyCode::Enter)])
        }),
        ("list shrunk after highlight", |a| {
            press(a, &[key(KeyCode::Enter), key(KeyCode::End), Key::char('f')]);
            typ(a, "c.*");
            press(a, &[key(KeyCode::Enter)]);
        }),
        ("tags-only", |a| {
            press(
                a,
                &[key(KeyCode::Enter), Key::char('t'), ctrl(KeyCode::Enter)],
            )
        }),
        ("filter active", |a| {
            press(a, &[Key::char('f')]);
            typ(a, "*.txt");
            press(a, &[key(KeyCode::Enter)]);
        }),
        ("prompt open", |a| {
            press(a, &[Key::char('f')]);
            typ(a, "日本*.txt");
        }),
        ("quit confirmation", |a| press(a, &[Key::char('q')])),
        ("showall", |a| {
            press(a, &[Key::char('s'), key(KeyCode::End)])
        }),
        ("message", |a| a.set_message("x".repeat(300))),
    ]
}

fn assert_rows_full(g: &Grid, what: &str) {
    assert_eq!(g.cells.len(), g.cols * g.rows, "{what}");
    for r in 0..g.rows {
        assert_eq!(str_width(&g.text_of_row(r)), g.cols, "{what} row {r}");
    }
}

#[test]
fn smoke_sizes_and_states() {
    let sizes = [
        (80, 24),
        (81, 25),
        (120, 40),
        (500, 200),
        (79, 24),
        (80, 23),
        (0, 0),
    ];
    for (name, state) in states() {
        for (cols, rows) in sizes {
            let (_t, mut app) = sample();
            state(&mut app);
            let g = draw(&mut app, cols, rows);
            assert_rows_full(&g, &format!("{name} at {cols}x{rows}"));
        }
    }
    // An empty tree (root without files or subdirectories).
    let t = tempfile::tempdir().unwrap();
    let mut app = logged_app(t.path());
    for (cols, rows) in sizes {
        let g = draw(&mut app, cols, rows);
        assert_rows_full(&g, &format!("empty tree at {cols}x{rows}"));
    }
    press(&mut app, &[key(KeyCode::Enter)]);
    let g = draw(&mut app, 80, 24);
    assert_rows_full(&g, "empty tree file window");
    assert!(find_row(&g, "No files").is_some());
}

#[test]
fn names_with_control_characters_combining_marks_and_great_length() {
    // In memory: a 500-character name exceeds the 255-byte limit of most
    // file systems.
    use std::ffi::OsString;
    use tzw_core::tree::FileEntry;
    let long = "L".repeat(250) + &"長".repeat(250);
    assert_eq!(long.chars().count(), 500);
    let tmp = tempfile::tempdir().unwrap();
    let mut tree = Tree::new(tmp.path().to_path_buf());
    let root = tree.root();
    log_dir(
        &mut tree,
        root,
        false,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    tree.add_child(root, &OsString::from("dir\nname"));
    for (i, n) in [
        "new\nline",
        "tab\tbed",
        "esc\u{1b}[31m",
        "bel\u{7}l",
        "e\u{301}clair",
        long.as_str(),
    ]
    .iter()
    .enumerate()
    {
        tree.files_mut(root).push(FileEntry {
            name: OsString::from(n),
            size: i as u64 + 1,
            mtime: SystemTime::UNIX_EPOCH + Duration::from_secs(MTIME),
            mode: 0o100644,
            id: (0, 0),
            tags: 0,
        });
    }
    let mut app = App::new(tree);
    for (cols, rows) in [(80, 24), (120, 40)] {
        let g = draw(&mut app, cols, rows);
        assert_rows_full(&g, "directory window");
        assert!(find_row(&g, "dir?name").is_some());
        press(&mut app, &[key(KeyCode::Enter)]);
        let g = draw(&mut app, cols, rows);
        assert_rows_full(&g, "file window");
        for n in ["new?line", "tab?bed", "esc?[31m", "bel?l", "eclair", "LLLL"] {
            assert!(find_file_row(&g, n).is_some(), "{n} missing");
        }
        assert!(!rows_text(&g)
            .join("")
            .contains(['\n', '\t', '\u{1b}', '\u{7}']));
        press(&mut app, &[key(KeyCode::End)]);
        let g = draw(&mut app, cols, rows);
        assert_rows_full(&g, "long name highlighted");
        press(&mut app, &[key(KeyCode::Esc)]);
    }
}

#[test]
fn busy_app_renders_a_busy_screen_without_reading_the_placeholder_tree() {
    let (_t, mut app) = sample();
    // In the Directory Window the job does not show the files.
    app.handle_key(Key::plain(KeyCode::Down));
    let req = tzw_core::app::OpRequest::Files(tzw_core::ops::OpPlan {
        kind: tzw_core::ops::OpKind::Delete,
        items: app.visible_files().to_vec(),
        dest: Default::default(),
        layout: tzw_core::ops::DestLayout::Flat,
        conflict: tzw_core::ops::Conflict::Ask,
        target_names: Vec::new(),
    });
    let tree = app.take_tree_for_job(&req);
    app.set_busy_status("Deleting 1/2: x (Esc aborts)");
    for (cols, rows) in [(100, 30), (80, 24), (40, 10)] {
        let g = render(&app, cols, rows);
        let text: String = (0..g.rows).map(|r| g.text_of_row(r) + "\n").collect();
        if cols >= 80 {
            assert!(text.contains("Deleting 1/2"), "{text}");
        }
        let _ = page_rows_for(&app, cols, rows);
    }
    // The quit confirmation is shown on the busy screen.
    app.handle_key(Key::char('q'));
    let g = render(&app, 100, 30);
    let text: String = (0..g.rows).map(|r| g.text_of_row(r) + "\n").collect();
    assert!(text.contains("Quit"), "{text}");
    app.handle_key(Key::char('n'));
    let _ = tzw_ui::render::current_path(&app);
    app.finish_job(tree, &tzw_core::ops::OpReport::default(), false);
    let g = render(&app, 100, 30);
    // The result message sits at the bottom of the statistics panel.
    assert!(find_row(&g, "0 deleted").is_some());
}

#[test]
fn a_file_job_keeps_the_list_with_the_progress_below() {
    let (t, mut app) = sample();
    app.handle_key(Key::plain(KeyCode::Enter));
    app.handle_key(Key::ctrl(KeyCode::Char('t')));
    app.handle_key(Key::ctrl(KeyCode::Char('d')));
    app.handle_key(Key::char('y'));
    // The questions: yes to all.
    let fx = app.handle_key(Key::char('a'));
    let req = fx
        .into_iter()
        .find_map(|e| match e {
            tzw_core::app::Effect::StartOp(r) => Some(r),
            _ => None,
        })
        .unwrap();
    let tree = app.take_tree_for_job(&req);
    app.set_busy_status("Deleting 0/3: b.bin (Esc aborts)");
    app.job_item(&t.path().join("b.bin"), tzw_core::ops::Phase::Start);
    let g = render(&app, 100, 30);
    for name in ["a.txt", "b.bin", "c.txt"] {
        assert!(find_file_row(&g, name).is_some(), "{name}");
    }
    assert!(g.text_of_row(g.rows - 2).starts_with("Deleting 0/3: b.bin"));
    assert!(g
        .text_of_row(g.rows - 1)
        .starts_with("Esc aborts the operation"));
    assert!(g.text_of_row(1).contains("b.bin"), "the highlighted file");

    // A refused key: the progress stays.
    app.handle_key(Key::char('c'));
    let g = render(&app, 100, 30);
    assert!(g.text_of_row(g.rows - 2).starts_with("Deleting 0/3"));
    assert!(g.text_of_row(g.rows - 1).contains("in progress"));

    app.handle_key(Key::char('q'));
    let g = render(&app, 100, 30);
    assert!(g.text_of_row(g.rows - 2).contains("Quit"));
    assert!(g
        .text_of_row(g.rows - 1)
        .contains("aborts the operation and quits"));
    assert!(find_file_row(&g, "a.txt").is_some());
    app.finish_job(tree, &tzw_core::ops::OpReport::default(), true);
}

#[test]
fn archive_prompts_render_with_their_hints() {
    let (_t, mut app) = sample();
    app.handle_key(Key::plain(KeyCode::Enter));
    app.handle_key(Key::plain(KeyCode::F(5)));
    let g = render(&app, 120, 25);
    let rows = rows_text(&g);
    assert!(rows[23].contains("Archive a.txt as:"), "{}", rows[23]);
    assert!(rows[24].contains("Tab/Shift-Tab type"), "{}", rows[24]);
}

#[test]
fn unlogged_directories_carry_a_plus() {
    let (_t, mut app) = sample();
    let d = app.dir_rows()[1];
    app.tree_mut().release(d);
    app.refresh();
    let g = draw(&mut app, 100, 30);
    let row = |n| g.text_of_row(find_row(&g, n).unwrap());
    assert!(row("docs").contains("+├──docs"), "{}", row("docs"));
    assert!(row("src").contains(" ├──src"), "{}", row("src"));
}

#[test]
fn collapsed_directory_is_marked() {
    let (_t, mut app) = sample();
    press(&mut app, &[key(KeyCode::Down), key(KeyCode::F(6))]);
    let g = draw(&mut app, 100, 30);
    let r = find_file_row(&g, "docs").unwrap();
    assert!(
        g.text_of_row(r).contains("·├──docs"),
        "{}",
        g.text_of_row(r)
    );
    assert_eq!(col_of(&g, r, "·"), Some(1));
    assert!(find_file_row(&g, "sub").is_none());
}

#[test]
fn the_ctrl_file_menu_and_the_search_prompt_fit_80_columns() {
    let (_t, mut app) = sample();
    press(&mut app, &[key(KeyCode::Enter)]);
    let held = Some(Held::Ctrl);
    let g = render_with(&app, 80, 24, &RenderCtx { held, ..ctx() });
    let first = g.text_of_row(22);
    assert!(first.contains("Rename  Search"), "{first}");
    let second = g.text_of_row(23);
    assert!(second.contains("F5 pack  \\ spec"), "{second}");

    let ctrl = |c| {
        let mut k = key(KeyCode::Char(c));
        k.mods.ctrl = true;
        k
    };
    press(&mut app, &[ctrl('t'), ctrl('s')]);
    let g = draw(&mut app, 80, 24);
    let label = g.text_of_row(22);
    assert!(
        label.starts_with("Search tagged (text, any case, whole file, UTF-8):"),
        "{label}"
    );
    let hint = g.text_of_row(23);
    assert!(hint.contains("F6 KB  F7 charset"), "{hint}");
}

#[test]
fn ctrl_and_alt_show_their_own_commands() {
    let (_t, mut app) = sample();
    let menu = |app: &mut App, held| {
        app.set_page_rows(page_rows_for(app, 100, 30));
        let g = render_with(app, 100, 30, &RenderCtx { held, ..ctx() });
        format!("{}\n{}", g.text_of_row(28), g.text_of_row(29))
    };
    let normal = menu(&mut app, None);
    assert!(normal.starts_with("DIR "), "{normal}");
    let ctrl_dir = menu(&mut app, Some(Held::Ctrl));
    assert!(ctrl_dir.starts_with("CTRL DIR"), "{ctrl_dir}");
    assert!(ctrl_dir.contains("T/U all"), "{ctrl_dir}");
    assert!(!ctrl_dir.contains("Quit"), "{ctrl_dir}");
    let alt_dir = menu(&mut app, Some(Held::Alt));
    assert!(alt_dir.starts_with("ALT DIR"), "{alt_dir}");
    assert!(alt_dir.contains("Sort"), "{alt_dir}");
    assert!(!alt_dir.contains("Copy"), "{alt_dir}");

    press(&mut app, &[key(KeyCode::Enter)]);
    let ctrl_file = menu(&mut app, Some(Held::Ctrl));
    assert!(ctrl_file.starts_with("CTRL FILE"), "{ctrl_file}");
    assert!(
        ctrl_file.contains("Tagged:  Attrib  Copy  Delete"),
        "{ctrl_file}"
    );
    let alt_file = menu(&mut app, Some(Held::Alt));
    assert!(alt_file.starts_with("ALT FILE"), "{alt_file}");
    assert!(alt_file.contains("F5 open archive"), "{alt_file}");
    assert!(!alt_file.contains("Delete"), "{alt_file}");

    // An open prompt keeps its own lines.
    press(&mut app, &[key(KeyCode::Char('f'))]);
    let prompt = menu(&mut app, Some(Held::Ctrl));
    assert!(!prompt.contains("CTRL"), "{prompt}");
}

#[test]
fn normal_menus_show_split_and_the_directory_commands_within_100_columns() {
    let (_t, mut app) = sample();
    let menu = |app: &mut App, held| {
        app.set_page_rows(page_rows_for(app, 100, 30));
        let g = render_with(app, 100, 30, &RenderCtx { held, ..ctx() });
        format!("{}\n{}", g.text_of_row(28), g.text_of_row(29))
    };
    let dir = menu(&mut app, None);
    // The last item of each line: everything before it fitted too.
    for item in [
        "OpenFM",
        "* log",
        "Mkdir",
        "Rename",
        "Del",
        "Attrib",
        "F3 refresh",
        "F8 split",
    ] {
        assert!(dir.contains(item), "{item}: {dir}");
    }
    // Alt commands are listed only while Alt is held.
    assert!(!dir.contains("Alt-"), "{dir}");
    press(&mut app, &[key(KeyCode::Enter)]);
    let file = menu(&mut app, None);
    for item in ["Attrib", "View", "| spell", "F3 refresh", "F8 split"] {
        assert!(file.contains(item), "{item}: {file}");
    }
    assert!(!file.contains("Alt-"), "{file}");
}

#[test]
fn the_alt_menu_of_the_directory_window_lists_the_branch_commands() {
    let (_t, mut app) = sample();
    app.set_page_rows(page_rows_for(&app, 100, 30));
    let held = Some(Held::Alt);
    let g = render_with(&app, 100, 30, &RenderCtx { held, ..ctx() });
    let row = g.text_of_row(28);
    assert!(row.contains("Prune"), "{row}");
}

#[test]
fn the_prune_prompt_shows_the_path_the_warning_and_the_input() {
    let (t, _) = sample();
    let mut tree = Tree::new(t.path().to_path_buf());
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        false,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    let mut app = App::new(tree);
    press(&mut app, &[key(KeyCode::Down)]);
    app.handle_key(Key::new(
        KeyCode::Char('p'),
        Mods {
            alt: true,
            ..Mods::default()
        },
    ));
    for c in "pru".chars() {
        app.handle_key(Key::char(c));
    }
    // Narrower than the path and the label together.
    let g = render(&app, 80, 25);
    let rows = rows_text(&g);
    assert!(rows[23].starts_with("Prune "), "{}", rows[23]);
    assert!(rows[23].trim_end().ends_with("docs"), "{}", rows[23]);
    assert!(
        rows[24].contains("unseen files are deleted too"),
        "{}",
        rows[24]
    );
    assert!(rows[24].contains("PRUNE"), "{}", rows[24]);
    assert!(rows[24].contains("pru"), "{}", rows[24]);
    let (row, col) = g.cursor.expect("cursor");
    assert_eq!(row, 24);
    assert!(col < 80);
}

#[test]
fn destination_prompts_of_directories_show_their_hints() {
    let (_t, mut app) = sample();
    press(&mut app, &[key(KeyCode::Down)]);
    let alt = |c| {
        Key::new(
            KeyCode::Char(c),
            Mods {
                alt: true,
                ..Mods::default()
            },
        )
    };
    app.set_page_rows(page_rows_for(&app, 100, 30));
    let held = Some(Held::Alt);
    let g = render_with(&app, 100, 30, &RenderCtx { held, ..ctx() });
    let menu = g.text_of_row(28);
    for item in ["Graft", "Mirror", "Prune"] {
        assert!(menu.contains(item), "{item}: {menu}");
    }
    app.handle_key(alt('m'));
    let g = render(&app, 100, 30);
    assert!(g.text_of_row(28).starts_with("Mirror docs to [Older]:"));
    assert!(
        g.text_of_row(29).contains("F4 replace"),
        "{}",
        g.text_of_row(29)
    );
    app.handle_key(Key::plain(KeyCode::Esc));
    app.handle_key(alt('g'));
    let g = render(&app, 100, 30);
    assert!(g.text_of_row(28).starts_with("Graft docs to:"));
    assert!(
        g.text_of_row(29).contains("history"),
        "{}",
        g.text_of_row(29)
    );
}

#[test]
fn not_showing_hidden_files_is_indicated_and_the_prune_prompt_says_so() {
    let (t, _) = sample();
    fs::write(t.path().join("docs/.secret"), "x").unwrap();
    let mut app = logged_app(t.path());
    let g = draw(&mut app, 100, 30);
    assert!(!rows_text(&g).join("\n").contains("hidden off"));
    press(&mut app, &[ctrl(KeyCode::Char('h'))]);
    app.clear_message();
    let g = draw(&mut app, 100, 30);
    assert!(
        g.text_of_row(27).contains("┤hidden off├"),
        "{}",
        g.text_of_row(27)
    );
    press(&mut app, &[key(KeyCode::Down)]);
    app.handle_key(Key::alt(KeyCode::Char('p')));
    let g = draw(&mut app, 100, 30);
    assert!(
        g.text_of_row(29).contains("Hidden files are deleted too"),
        "{}",
        g.text_of_row(29)
    );
    press(&mut app, &[key(KeyCode::Esc), key(KeyCode::Char('s'))]);
    let g = draw(&mut app, 100, 30);
    assert!(rows_text(&g).join("\n").contains("hidden off"));
    assert!(!rows_text(&g).join("\n").contains(".secret"));
    // Both sides of a split screen say so.
    press(&mut app, &[key(KeyCode::F(8))]);
    let g = draw(&mut app, 100, 30);
    assert_eq!(g.text_of_row(27).matches("hidden off").count(), 2);
}

#[test]
fn the_ctrl_menus_name_the_hidden_files_key() {
    let (_t, mut app) = sample();
    let menu = |app: &mut App| {
        app.set_page_rows(page_rows_for(app, 100, 30));
        let held = Some(Held::Ctrl);
        let g = render_with(app, 100, 30, &RenderCtx { held, ..ctx() });
        format!("{}\n{}", g.text_of_row(28), g.text_of_row(29))
    };
    let dir = menu(&mut app);
    assert!(dir.contains("Hidden"), "{dir}");
    press(&mut app, &[key(KeyCode::Enter)]);
    let file = menu(&mut app);
    for item in ["Hidden", "Tagged:", "Delete", "tags-only"] {
        assert!(file.contains(item), "{item}: {file}");
    }
}

fn alt_key(c: char) -> Key {
    Key::alt(KeyCode::Char(c))
}

fn chmod(p: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
}

/// A file with a long name, mode 0640, in a directory of mode 0750.
fn formats() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("docs")).unwrap();
    let name = "docs/a_rather_long_file_name_to_show_in_full_length_please.text";
    write(&t.path().join(name), 1234);
    chmod(&t.path().join(name), 0o640);
    chmod(&t.path().join("docs"), 0o750);
    let mut app = logged_app(t.path());
    press(&mut app, &[key(KeyCode::Down)]);
    (t, app)
}

fn file_line(g: &Grid) -> String {
    g.text_of_row(find_row(g, "a_rather").unwrap())
}

#[test]
fn alt_f_shows_attributes_and_then_only_the_long_name() {
    let (_t, mut app) = formats();
    press(&mut app, &[key(KeyCode::Enter)]);
    let line = file_line(&draw(&mut app, 100, 30));
    assert!(line.contains("1,234"), "{line}");
    assert!(line.contains("2026-01-02 03:04"), "{line}");
    assert!(!line.contains("-rw-r-----  "), "{line}");

    press(&mut app, &[alt_key('f')]);
    let line = file_line(&draw(&mut app, 100, 30));
    let at = |s: &str| line.find(s).unwrap_or_else(|| panic!("{s}: {line}"));
    assert!(at("a_rather") < at("-rw-r-----"), "{line}");
    assert!(at("-rw-r-----") < at("1,234"), "{line}");
    assert!(at("1,234") < at("2026-01-02 03:04"), "{line}");
    // Not enough room: the time of day goes first.
    let line = file_line(&draw(&mut app, 80, 25));
    assert!(line.contains("-rw-r-----"), "{line}");
    assert!(line.contains("2026-01-02"), "{line}");
    assert!(!line.contains("03:04"), "{line}");

    press(&mut app, &[alt_key('f')]);
    let line = file_line(&draw(&mut app, 100, 30));
    assert!(
        line.contains("a_rather_long_file_name_to_show_in_full_length_please.text"),
        "{line}"
    );
    assert!(!line.contains("1,234"), "{line}");
    assert!(!line.contains("2026"), "{line}");

    press(&mut app, &[alt_key('f')]);
    assert!(file_line(&draw(&mut app, 100, 30)).contains("1,234"));
}

#[test]
fn narrow_split_sides_keep_name_and_attributes() {
    let (_t, mut app) = formats();
    press(
        &mut app,
        &[key(KeyCode::Enter), alt_key('f'), key(KeyCode::F(8))],
    );
    // 80 columns: no date either; 100: the date without the time of day;
    // 140: everything.
    for (cols, date, time) in [(80, false, false), (100, true, false), (140, true, true)] {
        let g = draw(&mut app, cols, 30);
        let line = file_line(&g);
        assert_eq!(line.matches("-rw-r-----").count(), 2, "{cols}: {line}");
        assert_eq!(line.matches("a_rather_lon").count(), 2, "{cols}: {line}");
        assert_eq!(line.matches("1,234").count(), 2, "{cols}: {line}");
        assert_eq!(line.contains("2026-01-02"), date, "{cols}: {line}");
        assert_eq!(line.contains("03:04"), time, "{cols}: {line}");
    }
}

#[test]
fn the_statistics_box_shows_the_attributes_of_the_highlighted_entry() {
    let (_t, mut app) = formats();
    // The directory.
    let text = rows_text(&draw(&mut app, 80, 24)).join("\n");
    assert!(text.contains("Current  drwxr-x---"), "{text}");
    press(&mut app, &[key(KeyCode::Enter)]);
    let text = rows_text(&draw(&mut app, 80, 24)).join("\n");
    assert!(text.contains("Current  -rw-r-----"), "{text}");
}

#[test]
fn the_browse_window_has_its_own_colors_and_the_prompts_name_f2() {
    let (_t, mut app) = sample();
    let pal = default_palette();
    press(&mut app, &[key(KeyCode::Down), alt_key('g')]);
    let g = draw(&mut app, 80, 25);
    assert!(
        g.text_of_row(24).contains("F2 browse"),
        "{}",
        g.text_of_row(24)
    );
    press(&mut app, &[key(KeyCode::F(2))]);
    let g = draw(&mut app, 80, 25);
    let text = rows_text(&g).join("\n");
    for item in ["docs", "sub", "src", "zeta", "Browse"] {
        assert!(text.contains(item), "{item}: {text}");
    }
    assert!(!text.contains("a.txt"), "{text}");
    assert!(g.text_of_row(23).starts_with("Graft docs to:"), "{text}");
    for item in ["Enter", "Esc", "F4"] {
        assert!(g.text_of_row(24).contains(item), "{item}: {text}");
    }
    // Window colors differ from the directory window; the bar stands out.
    let row = find_row(&g, "src").unwrap();
    assert_eq!(g.cell(row, 3).bg, pal.highlight.bg);
    let bar = find_row(&g, "├──docs").unwrap();
    let col = g.text_of_row(bar).chars().position(|c| c == 'd').unwrap();
    assert_eq!(g.cell(bar, col).bg, pal.normal.bg);
    assert!(g.cursor.is_none());
    // The path line follows the bar.
    assert!(g.text_of_row(1).contains("docs"), "{}", g.text_of_row(1));

    press(&mut app, &[key(KeyCode::Esc), key(KeyCode::Esc)]);
    press(&mut app, &[key(KeyCode::Char('\\'))]);
    let g = draw(&mut app, 80, 25);
    assert!(
        g.text_of_row(24).contains("F2 browse"),
        "{}",
        g.text_of_row(24)
    );
}

#[test]
fn the_long_name_format_keeps_the_directory_column_across_directories() {
    let t = tempfile::tempdir().unwrap();
    for d in ["one", "two"] {
        fs::create_dir(t.path().join(d)).unwrap();
        write(&t.path().join(d).join("same_name"), 1234);
    }
    let mut app = logged_app(t.path());
    press(
        &mut app,
        &[key(KeyCode::Char('b')), alt_key('f'), alt_key('f')],
    );
    let g = draw(&mut app, 100, 30);
    let lines: Vec<String> = rows_text(&g)
        .into_iter()
        .filter(|l| l.starts_with('│') && l.contains("same_name"))
        .collect();
    for (line, dir) in lines.iter().zip(["one", "two"]) {
        assert!(line.contains(dir), "{lines:?}");
        assert!(!line.contains("1,234"), "{lines:?}");
    }
}

// ---------------------------------------------------------------------------
// Extension column
// ---------------------------------------------------------------------------

/// A file window of files with these names and sizes, extension column as
/// delivered.
fn extension_window(files: &[(&str, usize)]) -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    for (name, size) in files {
        write(&t.path().join(name), *size);
    }
    let mut app = logged_app(t.path());
    app.set_ext_width(EXT_DEFAULT);
    press(&mut app, &[key(KeyCode::Enter)]);
    (t, app)
}

#[test]
fn extensions_start_in_one_column() {
    let (_t, mut app) = extension_window(&[("a.txt", 1), ("b.bin", 2), ("c.txt", 3)]);
    let g = draw(&mut app, 80, 24);
    let a = find_file_row(&g, ".txt").unwrap();
    let cols =
        [(a, ".txt"), (a + 1, ".bin"), (a + 2, ".txt")].map(|(r, ext)| col_of(&g, r, ext).unwrap());
    assert_eq!(cols, [cols[0]; 3]);
    assert!(cols[0] > col_of(&g, a, "a").unwrap() + 1);
    assert!(find_file_row(&g, "a.txt").is_none());

    // The small file window has the column too.
    press(&mut app, &[key(KeyCode::Esc)]);
    let g = draw(&mut app, 80, 24);
    assert!(find_file_row(&g, "a.txt").is_none());
    assert!(find_file_row(&g, ".bin").is_some());
}

#[test]
fn ext_width_zero_shows_names_whole() {
    let (_t, mut app) = extension_window(&[("a.txt", 1), ("b.bin", 2)]);
    app.set_ext_width(0);
    let g = draw(&mut app, 80, 24);
    assert!(find_file_row(&g, "a.txt").is_some());
    assert!(find_file_row(&g, "b.bin").is_some());
}

#[test]
fn long_extension_is_cut() {
    let (_t, mut app) = extension_window(&[("x.gitignore", 1), ("README", 2)]);
    let g = draw(&mut app, 80, 24);
    assert!(find_file_row(&g, ".giti→").is_some());
    assert!(find_file_row(&g, ".gitig").is_none());
    assert!(find_file_row(&g, "README").is_some());
}

#[test]
fn column_survives_wide_characters_and_narrow_split() {
    let (_t, mut app) = extension_window(&[("a.txt", 100), ("日本語.テキストファイル", 2000)]);
    for split in [false, true] {
        if split {
            press(&mut app, &[key(KeyCode::F(8))]);
        }
        let g = draw(&mut app, 80, 24);
        let a = find_file_row(&g, ".txt").unwrap();
        let wide = find_file_row(&g, "日").unwrap();
        let end = |r: usize, n: &str| col_of(&g, r, n).unwrap() + n.len();
        assert_eq!(end(a, "100"), end(wide, "2,000"), "split {split}");
        assert_eq!(
            col_of(&g, a, ".txt"),
            col_of(&g, wide, ".テ"),
            "split {split}"
        );
        assert_rows_full(&g, "extension column");
    }
}

#[test]
fn a_column_wider_than_the_name_field_is_cut() {
    let (_t, mut app) = extension_window(&[("a.txt", 1)]);
    // Wider than the whole name column: cut, five columns stay for the stem.
    app.set_ext_width(EXT_MAX);
    let g = draw(&mut app, 80, 24);
    let r = find_file_row(&g, ".txt").unwrap();
    assert_eq!(col_of(&g, r, ".txt"), col_of(&g, r, "a").map(|c| c + 5));
}

/// The value shown in the Extended Statistics window after `label` in the
/// column starting at `x`.
fn figure(g: &Grid, x: usize, label: &str) -> String {
    let column = |r: usize| -> String { g.text_of_row(r).chars().skip(x).take(38).collect() };
    let r = (2..g.rows)
        .find(|&r| column(r).trim_start().starts_with(label))
        .unwrap_or_else(|| panic!("no {label:?}:\n{}", rows_text(g).join("\n")));
    column(r).trim_start()[label.len()..].trim().to_string()
}

/// The value in the line below `label` (long texts).
fn text_below(g: &Grid, x: usize, label: &str) -> String {
    let column = |r: usize| -> String { g.text_of_row(r).chars().skip(x).take(38).collect() };
    let r = (2..g.rows)
        .find(|&r| column(r).trim() == label)
        .unwrap_or_else(|| panic!("no {label:?}:\n{}", rows_text(g).join("\n")));
    column(r + 1).trim().to_string()
}

#[test]
fn statistics_window_shows_disk_and_file_figures() {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let root = fs::canonicalize(t.path()).unwrap();
    write(&root.join("a.txt"), 10);
    write(&root.join("b.bin"), 20);
    fs::create_dir(root.join("d")).unwrap();
    write(&root.join("d/c.txt"), 3000);
    let mut tree = Tree::with_mounts(root.clone(), Mounts::fixed(Vec::new()));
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
    press(
        &mut app,
        &[key(KeyCode::Enter), Key::char('t'), key(KeyCode::Esc)],
    );
    press(&mut app, &[Key::char('f')]);
    press(&mut app, &[ctrl(KeyCode::Backspace)]);
    typ(&mut app, "*.txt");
    press(&mut app, &[key(KeyCode::Enter), Key::char('/')]);

    let mut c = ctx();
    c.disk_size = Some(1000);
    let g = render_with(&app, 80, 24, &c);
    let all = rows_text(&g).join("\n");
    // Title row: "TZreeWin - path"; on macOS long temp paths push the app
    // name off-screen and the row starts with the truncation indicator '…'.
    assert!(
        g.text_of_row(0).contains("TZreeWin") || g.text_of_row(0).starts_with('…'),
        "{all}"
    );
    assert!(g.text_of_row(1).contains("Statistics"), "{all}");
    assert!(!all.contains("DISK Statistics"), "{all}");
    assert!(
        g.text_of_row(23).contains("Esc/Enter close   <> drive"),
        "{all}"
    );

    // Left: the drive.
    let shown = text_below(&g, 1, "Path");
    assert!(
        root.to_str()
            .unwrap()
            .ends_with(shown.trim_start_matches('…')),
        "{all}"
    );
    assert_eq!(figure(&g, 1, "File system"), "-", "{all}");
    assert_eq!(text_below(&g, 1, "Mount point"), "-", "{all}");
    assert_eq!(figure(&g, 1, "Size"), "1,000", "{all}");
    assert_eq!(figure(&g, 1, "Used"), "-", "{all}");
    assert_eq!(figure(&g, 1, "Free"), "-", "{all}");

    // Right: the files.
    assert_eq!(figure(&g, 40, "Filter"), "*.txt", "{all}");
    assert_eq!(figure(&g, 40, "Total files"), "3", "{all}");
    assert_eq!(figure(&g, 40, "Total bytes"), "3,030", "{all}");
    assert_eq!(figure(&g, 40, "Matching files"), "2", "{all}");
    assert_eq!(figure(&g, 40, "Matching bytes"), "3,010", "{all}");
    assert_eq!(figure(&g, 40, "Tagged files"), "1", "{all}");
    assert_eq!(figure(&g, 40, "Tagged bytes"), "10", "{all}");
    assert_eq!(figure(&g, 40, "Logged directories"), "2", "{all}");
    // The small file window of the root: a.txt alone matches.
    assert_eq!(figure(&g, 40, "Displayed files"), "1", "{all}");
    assert_eq!(figure(&g, 40, "Average size"), "10", "{all}");

    c.disk_used = Some(400);
    c.disk_free = Some(600);
    let g = render_with(&app, 80, 24, &c);
    assert_eq!(figure(&g, 1, "Used"), "400");
    assert_eq!(figure(&g, 1, "Free"), "600");
}

#[test]
fn statistics_window_names_the_mount_and_has_no_average_without_files() {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let root = fs::canonicalize(t.path()).unwrap();
    let point = root.clone();
    let mounts = Mounts::identified(std::sync::Arc::new(move || {
        vec![(point.clone(), "1 8:1 / ext4".to_string())]
    }));
    let mut tree = Tree::with_mounts(root.clone(), mounts);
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
    press(&mut app, &[Key::char('?')]);
    let g = render_with(&app, 80, 24, &ctx());
    let all = rows_text(&g).join("\n");
    assert_eq!(figure(&g, 1, "File system"), "ext4", "{all}");
    let shown = text_below(&g, 1, "Mount point");
    assert!(
        root.to_str()
            .unwrap()
            .ends_with(shown.trim_start_matches('…')),
        "{all}"
    );
    assert_eq!(figure(&g, 40, "Displayed files"), "0", "{all}");
    assert_eq!(figure(&g, 40, "Average size"), "-", "{all}");
}

#[test]
fn branch_tag_keys_and_the_filter_suggestion_are_shown_within_80_columns() {
    let (_t, mut app) = sample();
    let lines = |app: &App, held| {
        let g = render_with(app, 80, 25, &RenderCtx { held, ..ctx() });
        (g.text_of_row(23), g.text_of_row(24))
    };
    // Items that do not fit are left out: the last ones show all did.
    let (first, second) = lines(&app, Some(Held::Ctrl));
    assert!(first.contains("last spec"), "{first}");
    assert!(
        second.contains("F7/F8/F9 tag/untag/invert branch"),
        "{second}"
    );
    assert!(second.contains("Tab/Home/End level"), "{second}");

    // No file to suggest from in the directory window.
    press(&mut app, &[key(KeyCode::Char('f'))]);
    let (_, hint) = lines(&app, None);
    assert!(hint.contains("F4 current"), "{hint}");
    assert!(!hint.contains("Tab"), "{hint}");
    press(
        &mut app,
        &[
            key(KeyCode::Esc),
            key(KeyCode::Enter),
            key(KeyCode::Char('f')),
        ],
    );
    let (_, hint) = lines(&app, None);
    assert!(hint.contains("F4 current  Tab suggest"), "{hint}");
}

#[test]
fn the_question_line_of_a_delete_fits_80_columns_and_keeps_the_end() {
    let t = tempfile::tempdir().unwrap();
    let name = format!("{}-the-end.txt", "long".repeat(25));
    fs::write(t.path().join(&name), "x").unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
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
    press(&mut app, &[key(KeyCode::Enter), key(KeyCode::Char('t'))]);
    press(&mut app, &[ctrl(KeyCode::Char('d'))]);
    // The F4 state stays visible in the confirmation.
    let rows = rows_text(&render(&app, 80, 25));
    assert!(rows[23].contains("F4 ask each: on"), "{}", rows[23]);
    assert!(
        rows[23].contains("(Y/N)") || rows[23].contains("Delete"),
        "{}",
        rows[23]
    );
    typ(&mut app, "y");
    let g = render(&app, 80, 25);
    let rows = rows_text(&g);
    let row = rows[23].trim_end();
    assert!(row.ends_with("Yes  No  All  Esc"), "{row}");
    assert!(row.contains("the-end.txt?"), "{row}");
    assert!(row.chars().count() <= 80, "{row}");
}

#[test]
fn the_rename_hint_shows_f4_and_tab_within_80_columns() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.txt"), "x").unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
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
    press(&mut app, &[key(KeyCode::Enter), key(KeyCode::Char('r'))]);
    press(&mut app, &[key(KeyCode::F(4))]);
    let rows = rows_text(&render(&app, 80, 25));
    assert!(rows[23].contains("Preview"), "{}", rows[23]);
    let hint = rows[24].trim_end();
    assert!(
        hint.contains("F4 preview") && hint.contains("Tab case"),
        "{hint}"
    );
    assert!(hint.chars().count() <= 80, "{hint}");
}

#[test]
fn the_rename_hint_for_tagged_files_has_no_tab_case() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.txt"), "x").unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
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
    press(&mut app, &[key(KeyCode::Enter), Key::char('t')]);
    press(&mut app, &[Key::ctrl(KeyCode::Char('r'))]);
    let rows = rows_text(&render(&app, 80, 25));
    let hint = rows[24].trim_end();
    assert!(hint.contains("F4 preview"), "{hint}");
    assert!(!hint.contains("Tab"), "{hint}");
    assert!(hint.chars().count() <= 80, "{hint}");
}

#[test]
fn the_new_date_label_and_hint_fit_80_columns() {
    let t = tempfile::tempdir().unwrap();
    for n in ["a.txt", "b.txt", "c.txt"] {
        fs::write(t.path().join(n), "x").unwrap();
    }
    let mut tree = Tree::new(t.path().to_path_buf());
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
    let mut ctrl_n = key(KeyCode::Char('n'));
    ctrl_n.mods.ctrl = true;
    let mut ctrl_t = key(KeyCode::Char('t'));
    ctrl_t.mods.ctrl = true;
    press(
        &mut app,
        &[
            key(KeyCode::Enter),
            ctrl_t,
            ctrl_n,
            key(KeyCode::F(9)),
            key(KeyCode::F(9)),
            key(KeyCode::F(7)),
            key(KeyCode::F(7)),
        ],
    );
    let rows = rows_text(&render(&app, 80, 25));
    let label = rows[23].trim_end();
    assert!(
        label.starts_with("New date (increment, all) of 3 tagged files:"),
        "{label}"
    );
    let hint = rows[24].trim_end();
    for k in ["F5", "F6 now", "Tab", "F7", "F8", "F9"] {
        assert!(hint.contains(k), "{k}: {hint}");
    }
    assert!(hint.chars().count() <= 80, "{hint}");
}

#[test]
fn answered_questions_show_in_the_file_list() {
    let t = tempfile::tempdir().unwrap();
    for n in ["a.txt", "b.txt", "c.txt"] {
        fs::write(t.path().join(n), "x").unwrap();
    }
    let mut tree = Tree::new(t.path().to_path_buf());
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
    press(&mut app, &[key(KeyCode::Enter)]);
    for _ in 0..3 {
        press(&mut app, &[key(KeyCode::Char('t'))]);
    }
    press(&mut app, &[Key::ctrl(KeyCode::Char('d'))]);
    press(&mut app, &[key(KeyCode::Char('y'))]);
    // a.txt: yes, b.txt: no, the question for c.txt is open.
    press(
        &mut app,
        &[key(KeyCode::Char('y')), key(KeyCode::Char('n'))],
    );
    let pal = default_palette();
    let g = render(&app, 80, 25);
    let rows = rows_text(&g);
    let row_of = |name: &str| rows.iter().position(|r| r.contains(name)).unwrap();
    let style_at = |name: &str| {
        let r = row_of(name);
        let c = rows[r].find(name).unwrap();
        // The name starts after the diamond.
        let cell = g.cell(r, rows[r][..c].chars().count() + 1);
        (cell.fg, cell.bg, cell.bold)
    };
    let yes = style_at("◆a");
    let no = style_at("◆b");
    assert_eq!(yes.0, pal.error.fg, "approved files take the alert color");
    assert!(yes.2);
    assert_eq!(
        no,
        (pal.list.fg, pal.list.bg, pal.list.bold),
        "declined files look like untagged ones"
    );
}

#[test]
fn the_compare_prompt_and_options_fit_80_columns() {
    let (t, mut app) = sample();
    press(&mut app, &[key(KeyCode::Down)]);
    press(&mut app, &[key(KeyCode::Char('c'))]);
    let rows = rows_text(&render(&app, 80, 25));
    assert!(rows[23].starts_with("Compare docs with:"), "{}", rows[23]);
    assert!(rows[24].contains("F2 browse"), "{}", rows[24]);
    let src = t.path().join("src").display().to_string();
    typ(&mut app, &src);
    press(&mut app, &[key(KeyCode::Enter)]);
    let rows = rows_text(&render(&app, 80, 25));
    assert!(rows[23].starts_with("Nothing to compare"), "{}", rows[23]);
    for k in [
        "Identical",
        "Unique",
        "Newer",
        "Older",
        "Size",
        "Binary",
        "Case:yes",
        "F12",
        "Esc",
    ] {
        assert!(rows[24].contains(k), "{k}: {}", rows[24]);
    }
    // Everything chosen.
    typ(&mut app, "iiiinosssbbc");
    let rows = rows_text(&render(&app, 80, 25));
    let label = rows[23].trim_end();
    assert_eq!(
        label,
        "Identical name+size+date  Newer  Older  Size differs  Binary different"
    );
    assert!(rows[24].contains("Case:no"), "{}", rows[24]);
    typ(&mut app, "u");
    let rows = rows_text(&render(&app, 80, 25));
    assert!(
        rows[23].trim_end().ends_with("Binary different"),
        "{}",
        rows[23]
    );
    assert!(rows[23].trim_end().chars().count() <= 80);
    assert!(rows[24].trim_end().chars().count() <= 80);
}

#[test]
fn the_directory_menus_name_compare() {
    let (_t, mut app) = sample();
    let menu = |app: &mut App, held| {
        app.set_page_rows(page_rows_for(app, 100, 30));
        let g = render_with(app, 100, 30, &RenderCtx { held, ..ctx() });
        format!("{}\n{}", g.text_of_row(28), g.text_of_row(29))
    };
    let plain = menu(&mut app, None);
    assert!(plain.contains("Compare"), "{plain}");
    let alt = menu(&mut app, Some(Held::Alt));
    assert!(alt.contains("Compare branch"), "{alt}");
}

#[test]
fn the_compare_filter_menus_fit_80_columns_and_show_a_number_sign() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    for n in ["a/x.txt", "b/x.txt", "c/y.txt"] {
        fs::create_dir_all(p.join(n).parent().unwrap()).unwrap();
        write(&p.join(n), 3);
    }
    let mut app = logged_app(p);
    let alt_d = Key::new(
        KeyCode::Char('d'),
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    let fits = |g: &Grid| {
        for r in [23, 24] {
            let text = g.text_of_row(r);
            assert!(str_width(text.trim_end()) <= 80, "{text}");
        }
    };
    press(&mut app, &[Key::char('b'), alt_d]);
    let g = draw(&mut app, 80, 25);
    fits(&g);
    let rows = rows_text(&g);
    assert!(rows[23].starts_with("Compare filter"), "{}", rows[23]);
    for k in [
        "Duplicate",
        "siZe",
        "Content",
        "Unique",
        "Identical dates",
        "Newest",
        "Oldest",
        "All",
        "Esc",
    ] {
        assert!(rows[24].contains(k), "{k}: {}", rows[24]);
    }
    // siZe: the 0-byte question, then the tolerance line.
    typ(&mut app, "z");
    let g = draw(&mut app, 80, 25);
    fits(&g);
    assert!(
        g.text_of_row(23).contains("0-byte"),
        "{}",
        g.text_of_row(23)
    );
    typ(&mut app, "n");
    let g = draw(&mut app, 80, 25);
    fits(&g);
    assert!(
        g.text_of_row(23).starts_with("Size tolerance"),
        "{}",
        g.text_of_row(23)
    );
    press(&mut app, &[key(KeyCode::Esc)]);
    assert_eq!(
        draw(&mut app, 80, 25).text_of_row(1).chars().next(),
        Some(' ')
    );
    // Duplicate names: `#` in the filter indicator, the list is reduced.
    press(&mut app, &[alt_d, Key::char('d')]);
    let g = draw(&mut app, 80, 25);
    assert!(g.text_of_row(1).starts_with("# "), "{}", g.text_of_row(1));
    assert!(find_file_row(&g, "y.txt").is_none());
    assert!(find_file_row(&g, "x.txt").is_some());
    // An empty result says so.
    press(&mut app, &[alt_d, Key::char('u')]);
    let g = draw(&mut app, 80, 25);
    assert!(find_file_row(&g, "No files match").is_some());
    // The scope menu of the Global window.
    press(
        &mut app,
        &[key(KeyCode::Esc), Key::char('g'), alt_d, Key::char('d')],
    );
    let g = draw(&mut app, 80, 25);
    fits(&g);
    let rows = rows_text(&g);
    for k in ["All", "Drives", "Paths"] {
        assert!(rows[23].contains(k), "{k}: {}", rows[23]);
    }
}

#[test]
fn the_alt_file_menu_names_the_compare_filter() {
    let (_t, mut app) = sample();
    press(&mut app, &[key(KeyCode::Enter)]);
    app.set_page_rows(page_rows_for(&app, 100, 30));
    let g = render_with(
        &app,
        100,
        30,
        &RenderCtx {
            held: Some(Held::Alt),
            ..ctx()
        },
    );
    let text = format!("{}\n{}", g.text_of_row(28), g.text_of_row(29));
    assert!(text.contains("Duplicates"), "{text}");
}

#[test]
fn the_compare_files_prompt_offers_no_browse() {
    let (_t, mut app) = sample();
    // The File Window of the root, J on a.txt.
    press(&mut app, &[key(KeyCode::Enter), key(KeyCode::Char('j'))]);
    let rows = rows_text(&render(&app, 80, 25));
    assert!(rows[23].starts_with("Compare"), "{}", rows[23]);
    assert!(rows[24].contains("Tab/Shift-Tab files"), "{}", rows[24]);
    assert!(!rows[24].contains("F2"), "{}", rows[24]);
}

// ---------------------------------------------------------------------------
// The `as:` prompt of Copy/Move
// ---------------------------------------------------------------------------

#[test]
fn the_as_prompt_of_a_single_file_shows_its_hints() {
    let (_t, mut app) = sample();
    press(&mut app, &[key(KeyCode::Enter), Key::char('c')]);
    for (cols, rows) in [(80, 24), (100, 30)] {
        let g = draw(&mut app, cols, rows);
        let l = rows - 2;
        assert!(
            g.text_of_row(l).starts_with("Copy a.txt as: a.txt"),
            "{cols}x{rows}\n{}",
            rows_text(&g).join("\n")
        );
        let hint = g.text_of_row(rows - 1);
        let want = "Enter new name   Tab Case   F3 Last";
        assert!(hint.starts_with(&want[..want.len().min(cols)]), "{hint:?}");
        assert!(hint.chars().count() <= cols);
        assert!(!hint.contains("Up/Down"), "{hint}");
    }
    // The name is selected: drawn in the inverse (highlight) colours, the
    // label is not; after the first key the text is drawn normally.
    let g = draw(&mut app, 80, 24);
    let c = "Copy a.txt as: ".len();
    let pal = default_palette();
    for i in 0.."a.txt".len() {
        let cell = &g.cells[22 * g.cols + c + i];
        assert_eq!((cell.fg, cell.bg), (pal.highlight.fg, pal.highlight.bg));
    }
    assert_ne!(pal.highlight.bg, pal.normal.bg);
    let label_cell = &g.cells[22 * g.cols];
    assert_eq!((label_cell.fg, label_cell.bg), (pal.title.fg, pal.title.bg));
    typ(&mut app, "n");
    let g = draw(&mut app, 80, 24);
    assert!(g.text_of_row(22).starts_with("Copy a.txt as: n"));
    let cell = &g.cells[22 * g.cols + c];
    assert_eq!((cell.fg, cell.bg), (pal.normal.fg, pal.normal.bg));
    press(&mut app, &[key(KeyCode::Esc), Key::char('c')]);
    // Move says Move.
    press(&mut app, &[key(KeyCode::Esc), Key::char('m')]);
    let g = draw(&mut app, 80, 24);
    assert!(g.text_of_row(22).starts_with("Move a.txt as:"));
}

#[test]
fn the_as_prompt_of_tagged_files_asks_for_a_mask() {
    let (_t, mut app) = sample();
    press(
        &mut app,
        &[
            key(KeyCode::Enter),
            Key::char('t'),
            ctrl(KeyCode::Char('c')),
        ],
    );
    for (cols, rows) in [(80, 24), (100, 30)] {
        let g = draw(&mut app, cols, rows);
        let l = rows - 2;
        assert!(
            g.text_of_row(l).starts_with("Copy 1 tagged file as: *.*")
                || g.text_of_row(l).contains("as: *.*"),
            "{}",
            g.text_of_row(l)
        );
        let hint = g.text_of_row(rows - 1);
        let want = "Enter filename mask   F3 Last";
        assert!(hint.starts_with(&want[..want.len().min(cols)]), "{hint:?}");
        assert!(!hint.contains("Tab"), "Tab does nothing here: {hint}");
    }
}

#[test]
fn the_rename_and_to_lines_are_drawn_selected_until_the_first_key() {
    let (_t, mut app) = sample();
    press(&mut app, &[key(KeyCode::Enter), Key::char('r')]);
    let pal = default_palette();
    let g = draw(&mut app, 80, 24);
    let c = "Rename a.txt as: ".len();
    let cell = &g.cells[22 * g.cols + c];
    assert_eq!((cell.fg, cell.bg), (pal.highlight.fg, pal.highlight.bg));
    typ(&mut app, "n");
    let g = draw(&mut app, 80, 24);
    let cell = &g.cells[22 * g.cols + c];
    assert_eq!((cell.fg, cell.bg), (pal.normal.fg, pal.normal.bg));
    press(
        &mut app,
        &[key(KeyCode::Esc), Key::char('c'), key(KeyCode::Enter)],
    );
    let g = draw(&mut app, 80, 24);
    let c = "Copy a.txt to: ".len();
    let cell = &g.cells[22 * g.cols + c];
    assert_eq!((cell.fg, cell.bg), (pal.highlight.fg, pal.highlight.bg));
}
