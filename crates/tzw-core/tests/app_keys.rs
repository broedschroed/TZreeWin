// SPDX-License-Identifier: GPL-3.0-or-later

//! The App driven by key sequences only (manual 1.3, 1.7.1, 2.2 to 2.7).

use std::fs;
use std::path::PathBuf;

use tzw_core::app::{App, Effect};
use tzw_core::filter::Date;
use tzw_core::keys::{Key, KeyCode, Mods, Window};
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};
use tzw_core::view::WindowKind;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Parses one key token: `Down`, `Enter`, `F4`, `Space`, `C-t` (Ctrl),
/// `A-t` (Alt), `S-Tab` (Shift), combinations like `C-S-Tab`, or a single
/// character (`t`, `|`, `\`).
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
        "Delete" => KeyCode::Delete,
        "Insert" => KeyCode::Insert,
        "Space" => KeyCode::Char(' '),
        f if f.len() > 1 && f.starts_with('F') => KeyCode::F(f[1..].parse().unwrap()),
        c if c.chars().count() == 1 => KeyCode::Char(c.chars().next().unwrap()),
        other => panic!("unknown key token {other:?}"),
    };
    Key { code, mods }
}

/// Presses the whitespace-separated key tokens; returns all effects.
fn press(app: &mut App, seq: &str) -> Vec<Effect> {
    seq.split_whitespace()
        .flat_map(|t| app.handle_key(key(t)))
        .collect()
}

/// Types literal text (each character a plain key press).
fn typ(app: &mut App, text: &str) -> Vec<Effect> {
    text.chars()
        .flat_map(|c| app.handle_key(Key::char(c)))
        .collect()
}

fn today() -> Date {
    Date {
        y: 2026,
        m: 12,
        d: 12,
    }
}

/// root: a.txt b.txt c.bin
/// root/x: d.txt e.bin
/// root/x/y: f.txt
/// root/z: g.txt
/// Directory rows (DFS): root, x, y, z
fn sample() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir_all(p.join("x/y")).unwrap();
    fs::create_dir(p.join("z")).unwrap();
    for n in [
        "a.txt",
        "b.txt",
        "c.bin",
        "x/d.txt",
        "x/e.bin",
        "x/y/f.txt",
        "z/g.txt",
    ] {
        fs::write(p.join(n), n).unwrap();
    }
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
    let mut app = App::new(tree);
    app.set_today(today());
    (t, app)
}

fn dir_name(app: &App) -> String {
    let d = app.cursor().dir;
    if d == app.tree().root() {
        return "/".into();
    }
    app.tree().dir_name(d).to_string_lossy().into_owned()
}

fn file_name(app: &App) -> Option<String> {
    let r = app.cursor().file?;
    Some(
        app.tree().files(r.dir)[r.idx]
            .name
            .to_string_lossy()
            .into_owned(),
    )
}

fn listed(app: &App) -> Vec<String> {
    app.visible_files()
        .iter()
        .map(|r| {
            app.tree().files(r.dir)[r.idx]
                .name
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

fn tagged(app: &App) -> Vec<String> {
    let tree = app.tree();
    let mut v = Vec::new();
    for i in 0..tree.dir_count() as u32 {
        for e in tree.files(DirId(i)) {
            if e.tagged_on(0) {
                v.push(e.name.to_string_lossy().into_owned());
            }
        }
    }
    v.sort();
    v
}

fn root_path(app: &App) -> String {
    app.tree()
        .path(app.tree().root())
        .to_string_lossy()
        .into_owned()
}

// ---------------------------------------------------------------------------
// Directory window navigation (1.3.2)
// ---------------------------------------------------------------------------

#[test]
fn starts_in_directory_window_on_root() {
    let (_t, app) = sample();
    assert_eq!(app.window(), &Window::Dir);
    assert_eq!(dir_name(&app), "/");
    assert_eq!(app.cursor().row, 0);
    assert!(app.filter().is_default());
    assert!(app.input().is_none());
}

#[test]
fn down_up_home_end_move_in_directory_window() {
    let (_t, mut app) = sample();
    assert_eq!(press(&mut app, "Down"), vec![Effect::Redraw]);
    assert_eq!(dir_name(&app), "x");
    press(&mut app, "Down");
    assert_eq!(dir_name(&app), "y");
    assert_eq!(app.cursor().row, 2);
    press(&mut app, "Up");
    assert_eq!(dir_name(&app), "x");
    press(&mut app, "End");
    assert_eq!(dir_name(&app), "z");
    press(&mut app, "Down");
    assert_eq!(dir_name(&app), "z", "stops at the last row");
    press(&mut app, "Home");
    assert_eq!(dir_name(&app), "/");
    press(&mut app, "Up");
    assert_eq!(dir_name(&app), "/", "stops at the first row");
}

#[test]
fn right_goes_one_level_deeper_left_one_level_up() {
    let (_t, mut app) = sample();
    press(&mut app, "Right");
    assert_eq!(dir_name(&app), "x");
    press(&mut app, "Right");
    assert_eq!(dir_name(&app), "y");
    // Right stays within the first-level branch x: z is another branch.
    press(&mut app, "Right");
    assert_eq!(dir_name(&app), "y");
    press(&mut app, "Left");
    assert_eq!(dir_name(&app), "x");
    // Left stops at the first level under the root (manual 2.2).
    press(&mut app, "Left");
    assert_eq!(dir_name(&app), "x");
    press(&mut app, "Home Left");
    assert_eq!(dir_name(&app), "/");
}

#[test]
fn backspace_goes_to_parent_directory() {
    let (_t, mut app) = sample();
    press(&mut app, "Down Down");
    assert_eq!(dir_name(&app), "y");
    press(&mut app, "Backspace");
    assert_eq!(dir_name(&app), "x");
    // Unlike Left, Backspace can move to the root.
    press(&mut app, "Backspace");
    assert_eq!(dir_name(&app), "/");
}

#[test]
fn tab_moves_between_directories_at_same_level() {
    let (_t, mut app) = sample();
    press(&mut app, "Down");
    press(&mut app, "Tab");
    assert_eq!(dir_name(&app), "z");
    press(&mut app, "S-Tab");
    assert_eq!(dir_name(&app), "x");
    press(&mut app, "C-End");
    assert_eq!(dir_name(&app), "z");
    press(&mut app, "C-Home");
    assert_eq!(dir_name(&app), "x");
}

#[test]
fn small_file_window_follows_directory_highlight() {
    let (_t, mut app) = sample();
    assert_eq!(listed(&app), ["a.txt", "b.txt", "c.bin"]);
    press(&mut app, "Down");
    assert_eq!(listed(&app), ["d.txt", "e.bin"]);
    assert_eq!(app.stats().files, 2);
}

// ---------------------------------------------------------------------------
// File windows (1.3.1, 1.2.2)
// ---------------------------------------------------------------------------

#[test]
fn enter_opens_normal_file_window_and_esc_returns() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter");
    assert_eq!(app.window(), &Window::File(WindowKind::Normal));
    assert_eq!(file_name(&app).as_deref(), Some("a.txt"));
    press(&mut app, "Down Down");
    assert_eq!(file_name(&app).as_deref(), Some("c.bin"));
    press(&mut app, "Esc");
    assert_eq!(app.window(), &Window::Dir);
    assert_eq!(dir_name(&app), "/");
    press(&mut app, "Enter");
    press(&mut app, "Enter");
    assert_eq!(app.window(), &Window::Dir, "Enter also exits a file window");
}

#[test]
fn b_s_g_open_branch_showall_global() {
    let (_t, mut app) = sample();
    press(&mut app, "Down b");
    assert_eq!(app.window(), &Window::File(WindowKind::Branch));
    assert_eq!(listed(&app), ["d.txt", "e.bin", "f.txt"]);
    press(&mut app, "Esc s");
    assert_eq!(app.window(), &Window::File(WindowKind::Showall));
    assert_eq!(listed(&app).len(), 7);
    press(&mut app, "Esc g");
    assert_eq!(app.window(), &Window::File(WindowKind::Global));
    assert_eq!(listed(&app).len(), 7);
    press(&mut app, "Esc");
    assert_eq!(dir_name(&app), "x");
}

#[test]
fn file_window_home_end_and_backspace_to_parent() {
    let (_t, mut app) = sample();
    press(&mut app, "Down Down Enter");
    assert_eq!(listed(&app), ["f.txt"]);
    press(&mut app, "Backspace");
    assert_eq!(app.window(), &Window::File(WindowKind::Normal));
    assert_eq!(dir_name(&app), "x");
    assert_eq!(listed(&app), ["d.txt", "e.bin"]);
    press(&mut app, "End");
    assert_eq!(file_name(&app).as_deref(), Some("e.bin"));
    press(&mut app, "Home");
    assert_eq!(file_name(&app).as_deref(), Some("d.txt"));
}

#[test]
fn backspace_is_inactive_in_branch_window() {
    let (_t, mut app) = sample();
    press(&mut app, "Down b Backspace");
    assert_eq!(app.window(), &Window::File(WindowKind::Branch));
    assert_eq!(dir_name(&app), "x");
}

// ---------------------------------------------------------------------------
// Tagging (2.2, 2.3, 2.5, 2.6, 2.7)
// ---------------------------------------------------------------------------

#[test]
fn t_tags_and_advances_u_untags() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter t");
    assert_eq!(tagged(&app), ["a.txt"]);
    assert_eq!(file_name(&app).as_deref(), Some("b.txt"));
    press(&mut app, "t");
    assert_eq!(tagged(&app), ["a.txt", "b.txt"]);
    press(&mut app, "Up u");
    assert_eq!(tagged(&app), ["a.txt"]);
    assert_eq!(file_name(&app).as_deref(), Some("c.bin"));
    assert_eq!(app.stats().tagged, 1);
}

#[test]
fn ctrl_t_tags_all_files_in_file_window_ctrl_u_untags() {
    let (_t, mut app) = sample();
    press(&mut app, "Down b C-t");
    assert_eq!(tagged(&app), ["d.txt", "e.bin", "f.txt"]);
    press(&mut app, "C-u");
    assert!(tagged(&app).is_empty());
}

#[test]
fn directory_t_tags_matching_files_and_moves_to_next_directory() {
    let (_t, mut app) = sample();
    press(&mut app, "f");
    typ(&mut app, "*.txt");
    press(&mut app, "Enter t");
    assert_eq!(tagged(&app), ["a.txt", "b.txt"]);
    assert_eq!(dir_name(&app), "x");
    press(&mut app, "Up u");
    assert!(tagged(&app).is_empty());
}

#[test]
fn directory_ctrl_t_tags_all_matching_files_of_the_tree() {
    let (_t, mut app) = sample();
    press(&mut app, "f");
    typ(&mut app, "*.bin");
    press(&mut app, "Enter C-t");
    assert_eq!(tagged(&app), ["c.bin", "e.bin"]);
    press(&mut app, "C-u");
    assert!(tagged(&app).is_empty());
}

#[test]
fn invert_menu_inverts_tags_or_filter() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter t");
    // File window: I T inverts the highlighted file's tag.
    press(&mut app, "i t");
    assert_eq!(tagged(&app), ["a.txt", "b.txt"]);
    // Ctrl-I I inverts all listed files.
    press(&mut app, "C-i i");
    assert_eq!(tagged(&app), ["c.bin"]);
    // I F inverts the filter.
    press(&mut app, "i f");
    assert!(!app.filter().is_default());
    assert!(listed(&app).is_empty());
    press(&mut app, "i f");
    assert_eq!(listed(&app).len(), 3);
    // Esc cancels the menu.
    press(&mut app, "i Esc");
    assert!(app.prompt().is_none());
    assert_eq!(tagged(&app), ["c.bin"]);
}

#[test]
fn alt_tag_up_and_alt_untag_down() {
    let (_t, mut app) = sample();
    press(&mut app, "s Down Down Down");
    // Showall lists: a.txt b.txt c.bin d.txt e.bin f.txt g.txt
    press(&mut app, "A-t Up");
    assert_eq!(tagged(&app), ["a.txt", "b.txt", "c.bin", "d.txt"]);
    press(&mut app, "Up A-u d");
    assert_eq!(tagged(&app), ["a.txt", "b.txt"]);
}

// ---------------------------------------------------------------------------
// Filter prompt (1.4, 2.2, 2.5)
// ---------------------------------------------------------------------------

#[test]
fn f_sets_filter_and_f_enter_resets() {
    let (_t, mut app) = sample();
    press(&mut app, "f");
    let (label, line) = app.input().expect("filter prompt open");
    assert!(!label.is_empty());
    assert_eq!(line.text, "");
    typ(&mut app, "*.txt");
    assert_eq!(app.input().unwrap().1.text, "*.txt");
    press(&mut app, "Enter");
    assert!(app.input().is_none());
    assert!(!app.filter().is_default());
    assert_eq!(listed(&app), ["a.txt", "b.txt"]);
    press(&mut app, "f Enter");
    assert!(app.filter().is_default());
    assert_eq!(listed(&app).len(), 3);
}

#[test]
fn filter_prompt_esc_keeps_filter_and_f4_recalls_it() {
    let (_t, mut app) = sample();
    press(&mut app, "f");
    typ(&mut app, "*.bin");
    press(&mut app, "Enter f");
    typ(&mut app, "zzz");
    press(&mut app, "Esc");
    assert_eq!(listed(&app), ["c.bin"]);
    press(&mut app, "f F4");
    assert_eq!(app.input().unwrap().1.text, "*.bin");
    press(&mut app, "Esc");
}

#[test]
fn filter_prompt_history_and_invalid_filter_beeps() {
    let (_t, mut app) = sample();
    press(&mut app, "f");
    typ(&mut app, "*.bin");
    press(&mut app, "Enter f Up Enter");
    assert_eq!(app.input().unwrap().1.text, "*.bin");
    press(&mut app, "C-Backspace");
    typ(&mut app, "*?");
    let fx = press(&mut app, "Enter");
    assert!(fx.contains(&Effect::Beep));
    assert!(app.input().is_some(), "prompt stays open on a bad filter");
    press(&mut app, "Esc");
}

#[test]
fn ctrl_f_toggles_between_two_recent_filters() {
    let (_t, mut app) = sample();
    press(&mut app, "f");
    typ(&mut app, "*.bin");
    press(&mut app, "Enter f");
    typ(&mut app, "a*.*");
    press(&mut app, "Enter");
    assert_eq!(listed(&app), ["a.txt"]);
    press(&mut app, "C-f");
    assert_eq!(listed(&app), ["c.bin"]);
    press(&mut app, "C-f");
    assert_eq!(listed(&app), ["a.txt"]);
}

// ---------------------------------------------------------------------------
// Tags-Only (1.7.1)
// ---------------------------------------------------------------------------

#[test]
fn ctrl_enter_in_file_window_follows_rule_1_7_1() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter");
    // None tagged: no action.
    press(&mut app, "C-Enter");
    assert!(!app.pane().tags_only);
    // Some tagged: enter Tags-Only.
    press(&mut app, "t");
    press(&mut app, "C-Enter");
    assert!(app.pane().tags_only);
    assert_eq!(listed(&app), ["a.txt"]);
    // All displayed tagged: exit.
    press(&mut app, "C-Enter");
    assert!(!app.pane().tags_only);
    assert_eq!(listed(&app).len(), 3);
    // Reduce: two tagged, enter, untag one (stays listed), reduce.
    press(&mut app, "Home t t C-Enter");
    assert_eq!(listed(&app), ["a.txt", "b.txt"]);
    press(&mut app, "Home u");
    assert_eq!(
        listed(&app),
        ["a.txt", "b.txt"],
        "untagged stays until refresh"
    );
    press(&mut app, "C-F4");
    assert!(app.pane().tags_only);
    assert_eq!(listed(&app), ["b.txt"]);
}

#[test]
fn ctrl_enter_and_ctrl_b_in_directory_window_open_tags_only() {
    let (_t, mut app) = sample();
    press(&mut app, "C-Enter");
    assert_eq!(app.window(), &Window::Dir, "no matching tagged files");
    press(&mut app, "Enter t Esc C-Enter");
    assert_eq!(app.window(), &Window::File(WindowKind::Normal));
    assert!(app.pane().tags_only);
    assert_eq!(listed(&app), ["a.txt"]);
    press(&mut app, "Esc");
    assert!(
        !app.pane().tags_only,
        "leaving the file window ends Tags-Only"
    );
    press(&mut app, "C-g");
    assert_eq!(app.window(), &Window::File(WindowKind::Global));
    assert_eq!(listed(&app), ["a.txt"]);
}

// ---------------------------------------------------------------------------
// Quit, view, log, sort
// ---------------------------------------------------------------------------

#[test]
fn q_quits_after_confirmation() {
    let (_t, mut app) = sample();
    let fx = press(&mut app, "q");
    assert!(!fx.contains(&Effect::Quit));
    assert!(app.prompt().is_some());
    press(&mut app, "n");
    assert!(app.prompt().is_none());
    assert!(press(&mut app, "q y").contains(&Effect::Quit));
    assert!(press(&mut app, "Enter q q").contains(&Effect::Quit));
}

#[test]
fn v_in_file_window_opens_viewer_for_highlighted_file() {
    let (_t, mut app) = sample();
    press(&mut app, "Down Enter Down");
    let fx = press(&mut app, "v");
    let expect: PathBuf = app.tree().path(app.cursor().dir).join("e.bin");
    assert_eq!(fx, vec![Effect::OpenViewer(expect)]);
}

#[test]
fn star_starts_logging_the_branch() {
    let (_t, mut app) = sample();
    press(&mut app, "Down");
    let d = app.cursor().dir;
    assert_eq!(press(&mut app, "*"), vec![Effect::StartLog(d)]);
}

#[test]
fn alt_s_sorts_file_window() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter A-s e");
    assert_eq!(listed(&app), ["c.bin", "a.txt", "b.txt"]);
    // Order only modifies; a sort key (or Enter) then sorts.
    press(&mut app, "A-s o");
    assert_eq!(listed(&app), ["c.bin", "a.txt", "b.txt"]);
    assert!(app.prompt().is_some());
    press(&mut app, "e");
    assert_eq!(listed(&app), ["b.txt", "a.txt", "c.bin"]);
    press(&mut app, "A-s Up Enter");
    assert_eq!(listed(&app), ["c.bin", "a.txt", "b.txt"]);
    press(&mut app, "A-s n");
    assert_eq!(listed(&app), ["a.txt", "b.txt", "c.bin"]);
}

#[test]
fn unknown_key_does_nothing() {
    let (_t, mut app) = sample();
    assert!(press(&mut app, "F12").is_empty());
    assert_eq!(dir_name(&app), "/");
}

// ---------------------------------------------------------------------------
// Spell search (1.3.4)
// ---------------------------------------------------------------------------

#[test]
fn shift_letter_and_digit_jump_to_next_matching_entry() {
    let (_t, mut app) = sample();
    press(&mut app, "S-z");
    assert_eq!(dir_name(&app), "z");
    press(&mut app, "S-x");
    assert_eq!(dir_name(&app), "x", "search wraps around");
    // Shift-y as the GUI delivers it: upper-case character plus Shift.
    press(&mut app, "S-Y");
    assert_eq!(dir_name(&app), "y");
    assert!(press(&mut app, "S-q").contains(&Effect::Beep));
    press(&mut app, "Home Enter S-c");
    assert_eq!(file_name(&app).as_deref(), Some("c.bin"));
    assert!(press(&mut app, "7").contains(&Effect::Beep));
}

#[test]
fn prompted_spell_search_with_wildcard_and_next() {
    let (_t, mut app) = sample();
    press(&mut app, "s |");
    assert!(app.input().is_some());
    typ(&mut app, "*.b");
    assert_eq!(file_name(&app).as_deref(), Some("c.bin"));
    press(&mut app, "\"");
    assert_eq!(file_name(&app).as_deref(), Some("e.bin"));
    press(&mut app, "PgUp");
    assert_eq!(file_name(&app).as_deref(), Some("c.bin"));
    // An edit that matches nothing is rejected.
    let fx = typ(&mut app, "q");
    assert!(fx.contains(&Effect::Beep));
    assert_eq!(app.input().unwrap().1.text, "*.b");
    press(&mut app, "Enter");
    assert!(app.input().is_none());
    assert_eq!(file_name(&app).as_deref(), Some("c.bin"));
}

#[test]
fn prompted_spell_search_in_directory_window() {
    let (_t, mut app) = sample();
    press(&mut app, "|");
    typ(&mut app, "Z");
    assert_eq!(dir_name(&app), "z", "prompted mode is case-insensitive");
    press(&mut app, "Enter");
    assert_eq!(app.window(), &Window::Dir);
}

// ---------------------------------------------------------------------------
// Treespec (1.3.3)
// ---------------------------------------------------------------------------

#[test]
fn treespec_starts_with_current_path_and_navigates_while_typing() {
    let (_t, mut app) = sample();
    let root = root_path(&app);
    press(&mut app, "\\");
    assert_eq!(app.input().unwrap().1.text, format!("{root}/"));
    typ(&mut app, "x");
    assert_eq!(dir_name(&app), "x");
    press(&mut app, "\\");
    assert_eq!(app.input().unwrap().1.text, format!("{root}/x/"));
    typ(&mut app, "y");
    assert_eq!(dir_name(&app), "y");
    press(&mut app, "Backspace Backspace Backspace");
    assert_eq!(dir_name(&app), "/");
    let fx = typ(&mut app, "q");
    assert!(fx.contains(&Effect::Beep), "no directory starts with q");
    assert_eq!(app.input().unwrap().1.text, format!("{root}/"));
    typ(&mut app, "z");
    press(&mut app, "Enter");
    assert!(app.input().is_none());
    assert_eq!(dir_name(&app), "z");
}

#[test]
fn treespec_tab_completes_then_cycles_and_esc_cancels() {
    let (_t, mut app) = sample();
    let root = root_path(&app);
    press(&mut app, "Down Down");
    press(&mut app, "; Backspace Backspace");
    assert_eq!(dir_name(&app), "x");
    press(&mut app, "Backspace Backspace");
    assert_eq!(dir_name(&app), "/");
    typ(&mut app, "x");
    press(&mut app, "Tab");
    assert_eq!(app.input().unwrap().1.text, format!("{root}/x"));
    press(&mut app, "Tab");
    assert_eq!(dir_name(&app), "z");
    assert_eq!(app.input().unwrap().1.text, format!("{root}/z"));
    press(&mut app, "S-Tab");
    assert_eq!(dir_name(&app), "x");
    press(&mut app, "Esc");
    assert!(app.input().is_none());
    assert_eq!(dir_name(&app), "y", "Esc returns to the previous directory");
}

#[test]
fn treespec_history_and_ctrl_backslash() {
    let (_t, mut app) = sample();
    press(&mut app, "\\");
    typ(&mut app, "z");
    press(&mut app, "Enter Home");
    assert_eq!(dir_name(&app), "/");
    press(&mut app, "C-\\");
    assert_eq!(dir_name(&app), "z");
    press(&mut app, "Home \\ Up Enter");
    assert_eq!(dir_name(&app), "z");
    press(&mut app, "Esc");
    assert_eq!(dir_name(&app), "/");
}

#[test]
fn ctrl_backslash_toggles_between_two_recent_treespecs() {
    let (_t, mut app) = sample();
    press(&mut app, "\\");
    typ(&mut app, "x");
    press(&mut app, "Enter \\");
    typ(&mut app, "y");
    press(&mut app, "Enter");
    assert_eq!(dir_name(&app), "y");
    press(&mut app, "C-\\");
    assert_eq!(dir_name(&app), "x");
    press(&mut app, "C-;");
    assert_eq!(dir_name(&app), "y");
    press(&mut app, "C-\\");
    assert_eq!(dir_name(&app), "x");
}

#[test]
fn treespec_in_normal_file_window_switches_to_directory_window() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter \\");
    assert_eq!(app.window(), &Window::Dir);
    typ(&mut app, "z");
    press(&mut app, "Enter");
    assert_eq!(app.window(), &Window::Dir);
    assert_eq!(dir_name(&app), "z");
    press(&mut app, "Home Enter \\ Esc");
    assert_eq!(app.window(), &Window::File(WindowKind::Normal));
}

#[test]
fn backslash_in_showall_goes_to_directory_of_highlighted_file() {
    let (_t, mut app) = sample();
    press(&mut app, "s End");
    assert_eq!(file_name(&app).as_deref(), Some("g.txt"));
    press(&mut app, "\\");
    assert_eq!(app.window(), &Window::File(WindowKind::Normal));
    assert_eq!(dir_name(&app), "z");
    assert_eq!(file_name(&app).as_deref(), Some("g.txt"));
}

// ---------------------------------------------------------------------------
// Robustness
// ---------------------------------------------------------------------------

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn non_utf8_names_do_not_panic() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let t = tempfile::tempdir().unwrap();
    let bad = OsStr::from_bytes(b"\xff\xfebad");
    fs::create_dir(t.path().join(bad)).unwrap();
    fs::write(t.path().join(bad).join(OsStr::from_bytes(b"\xffx.txt")), "").unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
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
    let mut app = App::new(tree);
    press(&mut app, "Down Enter t S-x |");
    typ(&mut app, "\u{fffd}");
    press(&mut app, "Enter Esc \\ Backspace");
    typ(&mut app, "\u{fffd}");
    press(&mut app, "\\ Tab Enter");
    assert_eq!(tagged(&app).len(), 1);
}

#[test]
fn file_window_paging_scrolls_highlight_to_top_then_pages() {
    // Manual 2.5 PgDn/PgUp (default): the highlighted file scrolls to the
    // top (PgDn) / bottom (PgUp) of the window, the highlight moves to the
    // bottom / top.
    let (_t, mut app) = sample();
    app.set_page_rows(3);
    press(&mut app, "s PgDn");
    assert_eq!((app.cursor().row, app.pane().scroll), (2, 0));
    press(&mut app, "PgDn");
    assert_eq!((app.cursor().row, app.pane().scroll), (4, 2));
    press(&mut app, "PgDn");
    assert_eq!((app.cursor().row, app.pane().scroll), (6, 4));
    press(&mut app, "PgUp");
    assert_eq!((app.cursor().row, app.pane().scroll), (4, 4));
    press(&mut app, "PgUp");
    assert_eq!((app.cursor().row, app.pane().scroll), (2, 2));
    press(&mut app, "PgUp PgUp");
    assert_eq!((app.cursor().row, app.pane().scroll), (0, 0));
}

#[test]
fn directory_window_paging_goes_to_window_edge_then_pages() {
    let (_t, mut app) = sample();
    app.set_page_rows(2);
    press(&mut app, "PgDn");
    assert_eq!(dir_name(&app), "x", "first PgDn: bottom of the window");
    press(&mut app, "PgDn");
    assert_eq!(dir_name(&app), "z");
    press(&mut app, "PgUp");
    assert_eq!(dir_name(&app), "y", "first PgUp: top of the window");
    press(&mut app, "PgUp");
    assert_eq!(dir_name(&app), "/");
}

#[test]
fn file_window_left_right_scroll_a_page() {
    let (_t, mut app) = sample();
    app.set_page_rows(2);
    press(&mut app, "s Down");
    press(&mut app, "Right");
    assert_eq!((app.cursor().row, app.pane().scroll), (3, 2));
    press(&mut app, "Right");
    assert_eq!(app.cursor().row, 5);
    press(&mut app, "Left Left Left");
    assert_eq!(app.cursor().row, 0);
    assert_eq!(app.pane().scroll, 0);
}

#[test]
fn spell_search_after_relog_with_vanished_directory_does_not_panic() {
    // A relog drops vanished children from the tree, but their ids stay in
    // the arena: the directory list is shorter than dir_count().
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("a")).unwrap();
    fs::create_dir(t.path().join("b")).unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
    let root = tree.root();
    let relog = |tree: &mut Tree| {
        log_dir(
            tree,
            root,
            true,
            &LogOptions::default(),
            &CancelToken::default(),
            &mut |_| {},
        )
        .unwrap()
    };
    relog(&mut tree);
    fs::remove_dir(t.path().join("b")).unwrap();
    relog(&mut tree);
    assert!(tree.dir_count() > tree.children(root).len() + 1);
    let mut app = App::new(tree);
    app.set_page_rows(1);
    assert!(press(&mut app, "S-q").contains(&Effect::Beep));
    press(&mut app, "End");
    assert_eq!(dir_name(&app), "a");
    assert_eq!(app.pane().scroll, 1);
    press(&mut app, "|");
    let fx = typ(&mut app, "q");
    assert!(fx.contains(&Effect::Beep));
    press(&mut app, "Enter PgDn Down");
    assert_eq!(dir_name(&app), "a");
}

// ---------------------------------------------------------------------------
// Status message line (renderer support, Task 10)
// ---------------------------------------------------------------------------

#[test]
fn status_message_is_shown_until_the_next_key() {
    let (_t, mut app) = sample();
    assert_eq!(app.message(), None);
    app.set_message("No tagged files match the filter");
    assert_eq!(app.message(), Some("No tagged files match the filter"));
    press(&mut app, "Down");
    assert_eq!(app.message(), None);
    app.set_message("x");
    app.clear_message();
    assert_eq!(app.message(), None);
}

#[test]
fn scope_stats_follow_tags_filter_window_and_directory() {
    use tzw_core::view::stats_for;
    let (_t, mut app) = sample();
    let check = |app: &App| {
        let kind = match *app.window() {
            Window::File(k) => k,
            _ => WindowKind::Showall,
        };
        let want = stats_for(app.tree(), kind, app.pane().dir, app.filter(), false);
        assert_eq!(app.scope_stats(), want);
        assert_eq!(app.scope_stats(), want, "cached value");
        want
    };
    let (total, matching) = check(&app);
    assert_eq!((total.files, matching.files, matching.tagged), (7, 7, 0));
    press(&mut app, "Enter t");
    assert_eq!(check(&app).1.tagged, 1);
    assert_eq!(check(&app).0.files, 3, "directory scope in the file window");
    press(&mut app, "Esc f");
    typ(&mut app, "*.txt");
    press(&mut app, "Enter");
    assert_eq!(check(&app).1.files, 5);
    press(&mut app, "i f");
    assert_eq!(check(&app).1.files, 2, "inverted filter");
    press(&mut app, "Down b");
    let (total, _) = check(&app);
    assert_eq!(total.files, 3, "branch of x");
    press(&mut app, "Esc C-t");
    check(&app);
}

// ---------------------------------------------------------------------------
// Shift is authoritative on letter keys (Caps Lock)
// ---------------------------------------------------------------------------

#[test]
fn caps_lock_letter_without_shift_runs_the_plain_command() {
    let (_t, mut app) = sample();
    press(&mut app, "Enter");
    // Caps Lock on: the GUI delivers 'T' without Shift.
    app.handle_key(Key::char('T'));
    assert_eq!(tagged(&app), ["a.txt"]);
    assert_eq!(file_name(&app).as_deref(), Some("b.txt"));
}

#[test]
fn prompt_receives_letters_as_typed() {
    let (_t, mut app) = sample();
    press(&mut app, "f");
    typ(&mut app, "README*");
    app.handle_key(Key::shift(KeyCode::Char('X')));
    app.handle_key(Key::shift(KeyCode::Char('y')));
    assert_eq!(app.input().unwrap().1.text, "README*Xy");
}

#[test]
fn shift_letter_commands_require_shift() {
    let (_t, mut app) = sample();
    // Upper-case without Shift (Caps Lock) is the plain letter: no jump.
    press(&mut app, "Z");
    assert_eq!(dir_name(&app), "/");
    // Caps Lock + Shift delivers the lower-case letter with Shift: a jump.
    press(&mut app, "S-z");
    assert_eq!(dir_name(&app), "z");
}

#[test]
fn normalized_lowercases_letters_and_keeps_shift() {
    assert_eq!(Key::char('T').normalized(), Key::char('t'));
    assert_eq!(
        Key::shift(KeyCode::Char('T')).normalized(),
        Key::shift(KeyCode::Char('t'))
    );
    assert_eq!(
        Key::shift(KeyCode::Char('t')).normalized(),
        Key::shift(KeyCode::Char('t'))
    );
    assert_eq!(Key::shift(KeyCode::Char('*')).normalized(), Key::char('*'));
}
