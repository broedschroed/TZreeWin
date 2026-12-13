// SPDX-License-Identifier: GPL-3.0-or-later

//! The history window on screen.

use std::fs;

use tzw_core::app::App;
use tzw_core::keys::{Key, KeyCode};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_ui::render::{page_rows_for, render_with, RenderCtx};

#[test]
fn the_history_window_shows_entries_marks_and_keys() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.c"), b"1").unwrap();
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
    for filter in ["*.first", "*.second"] {
        app.handle_key(Key::char('f'));
        filter.chars().for_each(|c| {
            app.handle_key(Key::char(c));
        });
        app.handle_key(Key::plain(KeyCode::Enter));
    }
    for k in [
        Key::char('f'),
        Key::plain(KeyCode::Down),
        Key::ctrl(KeyCode::Char('z')),
        Key::plain(KeyCode::Down),
        Key::plain(KeyCode::Insert),
    ] {
        app.handle_key(k);
    }
    app.set_page_rows(page_rows_for(&app, 100, 30));
    let g = render_with(&app, 100, 30, &RenderCtx::default());
    let screen = (0..g.rows)
        .map(|r| g.text_of_row(r))
        .collect::<Vec<_>>()
        .join("\n");
    for wanted in [
        " History ",
        "z *.first",
        "* *.second",
        "Ins mark",
        "Del remove",
    ] {
        assert!(screen.contains(wanted), "{wanted:?} missing:\n{screen}");
    }
}
