// SPDX-License-Identifier: GPL-3.0-or-later

//! The internal viewer driven by key sequences (manual 3.8.1 to 3.8.5):
//! V in a File Window, navigation, modes, searching, Offset, bookmarks,
//! Line mode copying, Esc / Q back to the File Window.

use std::fs;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use tzw_core::app::{App, Effect};
use tzw_core::keys::{Key, KeyCode, Mods, Window};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_core::view::WindowKind;
use tzw_core::viewer::{Mode, SEARCH_CHUNK};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// One key token: `Down`, `F4`, `Space`, `C-3` (Ctrl), `A-3` (Alt),
/// `S-5` (Shift), or a single character.
fn key(tok: &str) -> Key {
    let mut mods = Mods::default();
    let mut rest = tok;
    loop {
        if rest.len() > 2 && rest.starts_with("C-") {
            mods.ctrl = true;
        } else if rest.len() > 2 && rest.starts_with("A-") {
            mods.alt = true;
        } else if rest.len() > 2 && rest.starts_with("S-") {
            mods.shift = true;
        } else {
            break;
        }
        rest = &rest[2..];
    }
    let code = match rest {
        "Up" => KeyCode::Up,
        "Down" => KeyCode::Down,
        "Left" => KeyCode::Left,
        "Right" => KeyCode::Right,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "PgUp" => KeyCode::PgUp,
        "PgDn" => KeyCode::PgDn,
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Tab" => KeyCode::Tab,
        "Backspace" => KeyCode::Backspace,
        "Center" => KeyCode::Center,
        "Space" => KeyCode::Char(' '),
        f if f.len() > 1 && f.starts_with('F') => KeyCode::F(f[1..].parse().unwrap()),
        c if c.chars().count() == 1 => KeyCode::Char(c.chars().next().unwrap()),
        other => panic!("unknown key token {other:?}"),
    };
    Key { code, mods }
}

fn press(app: &mut App, seq: &str) -> Vec<Effect> {
    seq.split_whitespace()
        .flat_map(|t| app.handle_key(key(t)))
        .collect()
}

fn typ(app: &mut App, text: &str) -> Vec<Effect> {
    text.chars()
        .flat_map(|c| app.handle_key(Key::char(c)))
        .collect()
}

fn logged(p: &Path) -> App {
    let mut tree = Tree::new(p.to_path_buf());
    let root = tree.root();
    log_dir(
        &mut tree,
        root,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    App::new(tree)
}

/// Offset of line `n` (0-based) in [`lines`].
fn line_off(n: usize) -> usize {
    (0..n).map(|i| format!("line {i}\n").len()).sum()
}

/// `line 0` .. `line 99`, one per line.
fn lines() -> String {
    (0..100).map(|i| format!("line {i}\n")).collect()
}

/// root: a.txt (100 lines); the File Window is open on it, the viewer
/// open with a 40 x 10 text area.
fn viewing() -> (tempfile::TempDir, App, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("a.txt");
    fs::write(&path, lines()).unwrap();
    let mut app = logged(t.path());
    press(&mut app, "Enter");
    let fx = press(&mut app, "v");
    assert_eq!(fx, vec![Effect::OpenViewer(path.clone())]);
    assert_eq!(app.open_viewer(&path), vec![Effect::Redraw]);
    app.viewer_mut().unwrap().set_size(40, 10);
    (t, app, path)
}

fn top(app: &App) -> usize {
    app.viewer().unwrap().top()
}

fn hit(app: &App) -> Option<(usize, usize)> {
    app.viewer().unwrap().hit()
}

// ---------------------------------------------------------------------------

#[test]
fn v_opens_the_viewer_and_esc_returns_to_the_file_window() {
    let (_t, mut app, path) = viewing();
    assert_eq!(*app.window(), Window::Viewer);
    assert_eq!(app.viewer().unwrap().path(), path.as_path());
    assert_eq!(app.viewer().unwrap().mode(), Mode::Alpha);
    press(&mut app, "Esc");
    assert_eq!(*app.window(), Window::File(WindowKind::Normal));
    assert!(app.viewer().is_none());
    assert!(app.cursor().file.is_some());
}

#[test]
fn q_leaves_the_viewer_without_the_quit_confirmation() {
    let (_t, mut app, _) = viewing();
    let fx = press(&mut app, "q");
    assert!(!fx.contains(&Effect::Quit));
    assert!(app.viewer().is_none());
    assert!(app.prompt().is_none());
    assert_eq!(*app.window(), Window::File(WindowKind::Normal));
}

#[test]
fn navigation_keys_scroll_the_file() {
    let (_t, mut app, _) = viewing();
    press(&mut app, "Down Down");
    assert_eq!(top(&app), line_off(2));
    press(&mut app, "Up");
    assert_eq!(top(&app), line_off(1));
    press(&mut app, "PgDn");
    assert_eq!(top(&app), line_off(11));
    press(&mut app, "PgUp PgUp");
    assert_eq!(top(&app), 0);
    // End shows the last page: 100 lines, 10 rows.
    press(&mut app, "End");
    assert_eq!(top(&app), line_off(90));
    press(&mut app, "Down");
    assert_eq!(top(&app), line_off(90));
    press(&mut app, "Home");
    assert_eq!(top(&app), 0);
    // Shift-Numpad-5 (NumLock off) jumps to 50 %, Numpad-5 too.
    press(&mut app, "S-5");
    let half = app.viewer().unwrap().len() / 2;
    assert!(top(&app) <= half && half - top(&app) < 10, "{}", top(&app));
    press(&mut app, "Home Center");
    assert!(top(&app) > 0);
}

#[test]
fn horizontal_scrolling_is_limited_to_the_page() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("wide.txt");
    fs::write(&path, format!("{}\nshort\n", "x".repeat(100))).unwrap();
    let mut app = logged(t.path());
    app.open_viewer(&path);
    app.viewer_mut().unwrap().set_size(40, 10);
    press(&mut app, "Right Right");
    assert_eq!(app.viewer().unwrap().left(), 4);
    press(&mut app, "C-Right");
    assert_eq!(app.viewer().unwrap().left(), 24);
    press(&mut app, "C-End");
    assert_eq!(app.viewer().unwrap().left(), 60);
    press(&mut app, "Right C-Right");
    assert_eq!(app.viewer().unwrap().left(), 60);
    press(&mut app, "Left");
    assert_eq!(app.viewer().unwrap().left(), 58);
    press(&mut app, "C-Home");
    assert_eq!(app.viewer().unwrap().left(), 0);
}

#[test]
fn mode_keys_switch_and_toggle_back() {
    let (_t, mut app, _) = viewing();
    let mode = |app: &App| app.viewer().unwrap().mode();
    press(&mut app, "h");
    assert_eq!(mode(&app), Mode::Hex);
    press(&mut app, "h");
    assert_eq!(mode(&app), Mode::Alpha);
    press(&mut app, "h d");
    assert_eq!(mode(&app), Mode::Dump);
    press(&mut app, "d");
    assert_eq!(mode(&app), Mode::Hex);
    press(&mut app, "j");
    assert_eq!(mode(&app), Mode::Junk);
    press(&mut app, "w");
    assert_eq!(mode(&app), Mode::Wrap);
    press(&mut app, "a");
    assert_eq!(mode(&app), Mode::Alpha);
    press(&mut app, "a");
    assert_eq!(mode(&app), Mode::Wrap);
}

#[test]
fn display_options_mask_ruler_tab_and_line() {
    let (_t, mut app, _) = viewing();
    press(&mut app, "m r");
    assert!(app.viewer().unwrap().mask());
    assert!(app.viewer().unwrap().ruler());
    press(&mut app, "Tab");
    assert_eq!(app.viewer().unwrap().tab_width(), 2);
    press(&mut app, "Tab Tab Tab Tab");
    assert_eq!(app.viewer().unwrap().tab_width(), 8);
    press(&mut app, "l");
    assert!(app.viewer().unwrap().line_mode());
    // Line mode needs Alpha or Wrap.
    let fx = press(&mut app, "h l");
    assert!(fx.contains(&Effect::Beep));
    assert!(!app.viewer().unwrap().line_mode());
}

#[test]
fn line_mode_moves_the_highlight_first() {
    let (_t, mut app, _) = viewing();
    press(&mut app, "l Down Down");
    let v = app.viewer().unwrap();
    assert_eq!((v.top(), v.cursor_row()), (0, 2));
    assert_eq!(v.line_number_at(v.cursor_offset()), Some(3));
    press(&mut app, "PgDn");
    assert_eq!(app.viewer().unwrap().cursor_row(), 9);
    assert_eq!(top(&app), 0);
    press(&mut app, "PgDn");
    assert_eq!(top(&app), line_off(10));
    press(&mut app, "C-Down");
    let v = app.viewer().unwrap();
    assert_eq!((v.top(), v.cursor_row()), (line_off(11), 8));
    press(&mut app, "C-PgDn");
    let v = app.viewer().unwrap();
    assert_eq!((v.top(), v.cursor_row()), (line_off(19), 0));
    press(&mut app, "Center");
    let v = app.viewer().unwrap();
    assert_eq!((v.top(), v.cursor_row()), (line_off(14), 5));
}

#[test]
fn f4_and_f5_copy_and_append_the_current_line_in_line_mode() {
    let (_t, mut app, _) = viewing();
    let fx = press(&mut app, "F4");
    assert!(fx.contains(&Effect::Beep), "Gather is deferred");
    let fx = press(&mut app, "l Down F4");
    assert!(fx.contains(&Effect::Clipboard("line 1\n".into())));
    let fx = press(&mut app, "Down F5");
    assert!(fx.contains(&Effect::Clipboard("line 1\nline 2\n".into())));
}

#[test]
fn find_and_continue_searching() {
    let (_t, mut app, _) = viewing();
    press(&mut app, "f");
    assert!(app.viewer().unwrap().prompt().is_some());
    typ(&mut app, "line 4");
    press(&mut app, "Enter");
    assert!(app.viewer().unwrap().prompt().is_none());
    assert_eq!(hit(&app), Some((line_off(4), line_off(4) + 6)));
    press(&mut app, "+");
    assert_eq!(hit(&app).unwrap().0, line_off(40));
    press(&mut app, "Space");
    assert_eq!(hit(&app).unwrap().0, line_off(41));
    press(&mut app, "-");
    assert_eq!(hit(&app).unwrap().0, line_off(40));
    // Space continues in the current (now backward) direction.
    press(&mut app, "Space");
    assert_eq!(hit(&app).unwrap().0, line_off(4));
    assert!(!app.viewer().unwrap().search_state().forward);
    // The hit row is on the page.
    let v = app.viewer().unwrap();
    assert!(v.top() <= line_off(4) && line_off(4) < v.page_end());
}

#[test]
fn backward_search_starts_at_the_end_and_slash_at_the_page_top() {
    let (_t, mut app, _) = viewing();
    press(&mut app, "b");
    typ(&mut app, "line 9");
    press(&mut app, "Enter");
    assert_eq!(hit(&app).unwrap().0, line_off(99));
    press(&mut app, "Home /");
    typ(&mut app, "line 1");
    press(&mut app, "Enter");
    assert_eq!(hit(&app).unwrap().0, line_off(1));
    press(&mut app, "PgDn PgDn \\");
    typ(&mut app, "line 2");
    press(&mut app, "Enter");
    // Backward from the bottom of the page (rows 20..29).
    assert_eq!(hit(&app).unwrap().0, line_off(29));
}

#[test]
fn search_prompt_options_case_hex_history_and_clear() {
    let (_t, mut app, _) = viewing();
    press(&mut app, "f");
    typ(&mut app, "LINE 7");
    press(&mut app, "Enter");
    assert_eq!(
        hit(&app).unwrap().0,
        line_off(7),
        "case-insensitive by default"
    );
    press(&mut app, "f F2");
    typ(&mut app, "LINE 7");
    let fx = press(&mut app, "Enter");
    assert!(fx.contains(&Effect::Redraw));
    assert_eq!(app.viewer().unwrap().message(), Some("Not found: LINE 7"));
    assert!(!app.viewer().unwrap().search_state().case_insensitive);
    // F4: hex string.
    press(&mut app, "f F4");
    typ(&mut app, "6C 69 6E 65 20 35");
    press(&mut app, "Enter");
    assert_eq!(hit(&app).unwrap().0, line_off(5));
    // Invalid hex beeps and keeps the prompt.
    press(&mut app, "f");
    typ(&mut app, "6");
    let fx = press(&mut app, "Enter");
    assert!(fx.contains(&Effect::Beep));
    assert!(app.viewer().unwrap().prompt().is_some());
    press(&mut app, "Esc");
    // F3 recalls the last string; Up browses the history.
    press(&mut app, "f F3");
    assert_eq!(
        app.viewer().unwrap().prompt().unwrap().line.text,
        "6C 69 6E 65 20 35"
    );
    press(&mut app, "Esc");
    // Ctrl-S toggles the two most recent strings.
    press(&mut app, "C-s");
    assert_eq!(
        app.viewer()
            .unwrap()
            .search_state()
            .spec
            .as_ref()
            .unwrap()
            .text,
        "LINE 7"
    );
    // Enter on an empty line clears the search.
    press(&mut app, "f Enter");
    assert!(app.viewer().unwrap().search_state().spec.is_none());
    let fx = press(&mut app, "+");
    assert!(fx.contains(&Effect::Beep));
}

#[test]
fn search_strings_survive_closing_the_viewer() {
    let (_t, mut app, path) = viewing();
    press(&mut app, "f");
    typ(&mut app, "line 3");
    press(&mut app, "Enter Esc");
    app.open_viewer(&path);
    app.viewer_mut().unwrap().set_size(40, 10);
    assert!(hit(&app).is_none());
    press(&mut app, "+");
    assert_eq!(hit(&app).unwrap().0, line_off(3));
    assert_eq!(app.histories().view_search.entries(), ["line 3"]);
}

#[test]
fn offset_prompt_goes_to_a_line_or_offset() {
    let (_t, mut app, _) = viewing();
    press(&mut app, "4 2");
    assert_eq!(app.viewer().unwrap().prompt().unwrap().line.text, "42");
    press(&mut app, "Enter");
    assert_eq!(top(&app), line_off(41));
    press(&mut app, "o");
    typ(&mut app, "0x10");
    press(&mut app, "Enter");
    assert_eq!(top(&app), line_off(2), "offset 16 is in line 3");
    press(&mut app, "h o");
    typ(&mut app, "30");
    press(&mut app, "Enter");
    assert_eq!(top(&app), 0x30);
    press(&mut app, "o");
    typ(&mut app, "xyz");
    let fx = press(&mut app, "Enter");
    assert!(fx.contains(&Effect::Beep));
    press(&mut app, "Esc");
    assert!(app.viewer().unwrap().prompt().is_none());
    assert_eq!(*app.window(), Window::Viewer);
}

#[test]
fn ctrl_digit_sets_and_alt_digit_goes_to_a_bookmark() {
    let (_t, mut app, _) = viewing();
    press(&mut app, "Down Down Down C-3 Home");
    assert_eq!(top(&app), 0);
    press(&mut app, "A-3");
    assert_eq!(top(&app), line_off(3));
    let fx = press(&mut app, "A-4");
    assert!(fx.contains(&Effect::Beep));
    assert_eq!(top(&app), line_off(3));
}

#[test]
fn long_searches_run_in_steps_and_esc_stops_them() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("big.bin");
    let mut f = fs::File::create(&path).unwrap();
    let at = 64 * SEARCH_CHUNK as u64;
    f.seek(SeekFrom::Start(at)).unwrap();
    f.write_all(b"NEEDLE").unwrap();
    drop(f);
    let mut app = logged(t.path());
    app.open_viewer(&path);
    press(&mut app, "f");
    typ(&mut app, "needle");
    press(&mut app, "Enter");
    assert!(app.viewer().unwrap().is_pending());
    assert!(app
        .viewer()
        .unwrap()
        .pending_status()
        .unwrap()
        .starts_with("Searching"));
    // Esc stops the search but stays in the viewer.
    press(&mut app, "Esc");
    assert!(!app.viewer().unwrap().is_pending());
    assert_eq!(*app.window(), Window::Viewer);
    // Again, this time to the end.
    press(&mut app, "f");
    typ(&mut app, "needle");
    press(&mut app, "Enter");
    let mut ticks = 0;
    while app.viewer().unwrap().is_pending() {
        assert!(app.viewer_tick());
        ticks += 1;
        assert!(ticks < 10_000);
    }
    assert_eq!(hit(&app), Some((at as usize, at as usize + 6)));
}

#[test]
fn opening_a_directory_shows_an_error_and_keeps_the_window() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.txt"), "a").unwrap();
    let mut app = logged(t.path());
    press(&mut app, "Enter");
    let fx = app.open_viewer(t.path());
    assert!(fx.contains(&Effect::Beep));
    assert!(app.viewer().is_none());
    assert!(app.message().unwrap().starts_with("Cannot view"));
    assert_eq!(*app.window(), Window::File(WindowKind::Normal));
}

#[test]
fn deferred_commands_beep_with_a_message() {
    let (_t, mut app, _) = viewing();
    for k in ["e", "g", "x"] {
        let fx = press(&mut app, k);
        assert!(fx.contains(&Effect::Beep), "{k}");
        assert!(app
            .viewer()
            .unwrap()
            .message()
            .unwrap()
            .contains("not available"));
    }
    assert_eq!(*app.window(), Window::Viewer);
}

#[test]
fn the_hex_editor_keeps_the_viewer_open_and_f1_works() {
    let (_t, mut app, path) = viewing();
    press(&mut app, "h e");
    assert!(app.viewer().unwrap().is_editing());
    // F1 opens the manual and changes nothing that is open.
    let fx = press(&mut app, "F1");
    assert!(matches!(fx.as_slice(), [Effect::OpenManual(_)]), "{fx:?}");
    assert!(app.viewer().unwrap().is_editing());
    // Q is no hex digit, Esc leaves only the editor.
    press(&mut app, "q 4 1 Esc");
    assert_eq!(*app.window(), Window::Viewer);
    assert!(!app.viewer().unwrap().is_editing());
    assert_eq!(app.viewer().unwrap().message(), Some("Changes discarded"));
    // Enter saves; the tree lists the file as it is now.
    let listed = |app: &App| {
        let t = app.tree();
        let d = t.find_dir(path.parent().unwrap()).unwrap();
        let e = t.files(d).iter().find(|f| f.name == "a.txt").unwrap();
        e.mtime
    };
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old)
        .unwrap();
    app.viewer_mut().unwrap().reload().unwrap();
    press(&mut app, "e 4 C Enter");
    assert_eq!(app.viewer().unwrap().message(), Some("1 byte written"));
    assert_eq!(fs::read(&path).unwrap()[0], 0x4C);
    let now = fs::metadata(&path).unwrap().modified().unwrap();
    assert_ne!(now, old);
    assert_eq!(listed(&app), now);
    press(&mut app, "Esc");
    assert!(app.viewer().is_none());
}

/// Writes one byte, then fails.
fn write_one_then_fail(f: &fs::File, buf: &[u8], off: u64) -> std::io::Result<usize> {
    use std::os::unix::fs::FileExt;
    if off > 0 {
        return Err(std::io::Error::from_raw_os_error(libc::ENOSPC));
    }
    f.write_at(&buf[..1], off)
}

#[test]
fn a_partial_hex_save_still_updates_the_tree() {
    let (_t, mut app, path) = viewing();
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old)
        .unwrap();
    app.refresh_paths(std::slice::from_ref(&path));
    let v = app.viewer_mut().unwrap();
    v.reload().unwrap();
    v.set_save_hooks(tzw_core::viewer::SaveHooks {
        write_at: write_one_then_fail,
        ..Default::default()
    });
    let fx = press(&mut app, "h e 4 1 4 2 Enter");
    assert!(fx.contains(&Effect::Beep));
    let v = app.viewer().unwrap();
    assert!(v.is_editing());
    assert!(v.message().unwrap().contains("1 of 2 bytes written"));
    let now = fs::metadata(&path).unwrap().modified().unwrap();
    assert_ne!(now, old);
    let t = app.tree();
    let d = t.find_dir(path.parent().unwrap()).unwrap();
    let e = t.files(d).iter().find(|f| f.name == "a.txt").unwrap();
    assert_eq!(e.mtime, now, "the tree lists the file as it is now");
}
