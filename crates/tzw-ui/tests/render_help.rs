// SPDX-License-Identifier: GPL-3.0-or-later

//! The help window on screen.

use tzw_core::app::App;
use tzw_core::keys::{Key, KeyCode};
use tzw_core::tree::Tree;
use tzw_ui::render::{render_with, RenderCtx};

#[test]
fn f1_covers_the_window_with_the_help() {
    let t = tempfile::tempdir().unwrap();
    let mut app = App::new(Tree::new(t.path().to_path_buf()));
    app.handle_key(Key::plain(KeyCode::F(1)));
    // Also in a window too small for the normal view.
    for (cols, rows) in [(100, 30), (40, 10)] {
        let g = render_with(&app, cols, rows, &RenderCtx::default());
        let screen = (0..g.rows)
            .map(|r| g.text_of_row(r))
            .collect::<Vec<_>>()
            .join("\n");
        for wanted in ["TZreeWin help", "Directory window", "Esc"] {
            assert!(screen.contains(wanted), "{wanted:?} missing:\n{screen}");
        }
    }
}
