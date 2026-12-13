// SPDX-License-Identifier: GPL-3.0-or-later

//! F1 help and Alt-F1 about.

mod common;

use common::*;
use tzw_core::app::App;
use tzw_core::keys::{Key, KeyCode, Mods};

fn f1(app: &mut App) {
    app.handle_key(Key::plain(KeyCode::F(1)));
}

/// The first line the help window shows.
fn top(app: &App) -> &'static str {
    let (lines, top) = app.help().expect("help");
    lines[top]
}

fn sample(t: &tempfile::TempDir) -> App {
    make(t.path(), &["a"]);
    app_on(t.path())
}

#[test]
fn f1_opens_the_section_that_fits_the_place() {
    let t = tempfile::tempdir().unwrap();
    let mut app = sample(&t);
    for (keys, title) in [
        ("", "Directory window"),
        ("Enter", "File windows"),
        ("f", "Filter"),
        ("Esc r", "Rename"),
        ("Esc c", "Copy and move"),
        ("Esc l", "Drives, sticks and network shares"),
    ] {
        press(&mut app, keys);
        f1(&mut app);
        assert_eq!(top(&app), title, "{keys}");
        press(&mut app, "Esc");
        assert!(app.help().is_none(), "Esc closes the help only");
    }
}

#[test]
fn the_help_scrolls_and_keeps_what_was_open() {
    let t = tempfile::tempdir().unwrap();
    let mut app = sample(&t);
    app.set_page_rows(10);
    press(&mut app, "f");
    set_line(&mut app, "*.x");
    f1(&mut app);
    press(&mut app, "Home");
    assert_eq!(top(&app), "General keys");
    press(&mut app, "Down Up PgDn PgUp Right");
    assert_eq!(top(&app), "Directory window");
    press(&mut app, "Left");
    assert_eq!(top(&app), "General keys");
    // Other keys do nothing behind the help.
    press(&mut app, "q");
    assert!(app.help().is_some());
    f1(&mut app);
    assert!(app.help().is_none());
    assert_eq!(app.input().unwrap().1.text, "*.x");
}

#[test]
fn alt_f1_shows_about_with_the_version() {
    let t = tempfile::tempdir().unwrap();
    let mut app = sample(&t);
    app.set_page_rows(10);
    app.handle_key(Key {
        code: KeyCode::F(1),
        mods: Mods {
            alt: true,
            ..Mods::default()
        },
    });
    let (lines, top) = app.help().unwrap();
    let shown = lines[top..].join("\n");
    assert!(shown.contains("GNU General Public License"), "{shown}");
    assert!(shown.contains(env!("CARGO_PKG_VERSION")), "{shown}");
}
