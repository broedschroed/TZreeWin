// SPDX-License-Identifier: GPL-3.0-or-later

//! Input histories survive a restart (manual 3.6).

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tzw_core::app::App;
use tzw_core::keys::{Key, KeyCode};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_ui::history::history_dir;
use tzw_ui::session::Session;

fn session(root: &Path, store: &Path) -> Session {
    let mut tree = Tree::new(root.to_path_buf());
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
    let mut s = Session::new(App::new(tree));
    s.use_history_dir(store.to_path_buf());
    s
}

fn press(s: &mut Session, code: KeyCode) {
    s.handle_key(Key::plain(code));
}

fn typ(s: &mut Session, text: &str) {
    for c in text.chars() {
        s.handle_key(Key::char(c));
    }
}

fn filter(s: &mut Session, pattern: &str) {
    typ(s, "f");
    typ(s, pattern);
    press(s, KeyCode::Enter);
}

#[test]
fn entries_are_recalled_after_a_restart() {
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("cfg/history");
    filter(&mut session(t.path(), &store), "*.rs");

    let mut s = session(t.path(), &store);
    assert_eq!(s.app().histories().filter.entries(), ["*.rs"]);
    typ(&mut s, "f");
    // The history window, then take and perform.
    press(&mut s, KeyCode::Up);
    press(&mut s, KeyCode::Enter);
    press(&mut s, KeyCode::Enter);
    assert_eq!(s.app().pane().filter_text, "*.rs");
}

#[test]
fn ctrl_f_knows_the_filters_of_the_last_run() {
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("h");
    filter(&mut session(t.path(), &store), "*.rs");

    let mut s = session(t.path(), &store);
    s.handle_key(Key::ctrl(KeyCode::Char('f')));
    assert_eq!(s.app().pane().filter_text, "*.rs");
}

#[test]
fn treespec_and_copy_destinations_are_kept_too() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.txt"), "x").unwrap();
    fs::create_dir(t.path().join("d")).unwrap();
    let store = t.path().join("h");
    let mut s = session(t.path(), &store);
    typ(&mut s, "\\");
    press(&mut s, KeyCode::Enter);
    let dest = &mut s.app_mut().histories_mut().dest;
    dest.push("/somewhere");
    press(&mut s, KeyCode::Down); // any key saves what changed

    let s = session(t.path(), &store);
    assert_eq!(s.app().histories().treespec.entries().len(), 1);
    assert_eq!(s.app().histories().dest.entries(), ["/somewhere"]);
}

#[test]
fn files_are_private_and_lossy_texts_are_not_stored() {
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("h");
    let mut s = session(t.path(), &store);
    s.app_mut().histories_mut().dest.push("/tmp/bad\u{fffd}");
    s.app_mut().histories_mut().dest.push("/tmp/good");
    press(&mut s, KeyCode::Down);

    let file = store.join("dest");
    assert_eq!(fs::read_to_string(&file).unwrap(), "/tmp/good\n");
    let mode = fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let left: Vec<_> = fs::read_dir(&store)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, [OsString::from("dest")]);
}

#[test]
fn an_unwritable_store_is_reported_not_fatal() {
    let t = tempfile::tempdir().unwrap();
    let blocker = t.path().join("file");
    fs::write(&blocker, "").unwrap();
    let mut s = session(t.path(), &blocker.join("h"));
    filter(&mut s, "*.rs");
    let msg = s.app().message().unwrap_or("").to_string();
    assert!(msg.starts_with("Cannot save the history"), "{msg}");
    assert_eq!(s.app().pane().filter_text, "*.rs");
}

#[test]
fn directory_follows_the_xdg_rules() {
    let os = |s: &str| Some(OsString::from(s));
    let want = |s: &str| Some(PathBuf::from(s));
    assert_eq!(history_dir(os("/c"), os("/h")), want("/c/tzreewin/history"));
    assert_eq!(
        history_dir(os("relative"), os("/h")),
        want("/h/.config/tzreewin/history")
    );
    assert_eq!(
        history_dir(None, os("/h")),
        want("/h/.config/tzreewin/history")
    );
    assert_eq!(history_dir(None, None), None);
}

#[test]
fn marks_and_bookmarks_survive_a_restart() {
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("h");
    let mut s = session(t.path(), &store);
    filter(&mut s, "*.rs");
    typ(&mut s, "f");
    press(&mut s, KeyCode::Up);
    s.handle_key(Key::ctrl(KeyCode::Char('k')));
    press(&mut s, KeyCode::Esc);
    press(&mut s, KeyCode::Esc);

    let s = session(t.path(), &store);
    assert_eq!(s.app().histories().filter.bookmarked('k'), Some("*.rs"));
    assert_eq!(
        std::fs::read_to_string(store.join("filter")).unwrap(),
        "*.rs\n",
        "the list itself stays plain lines"
    );
}

#[test]
fn new_date_lines_are_kept() {
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("h");
    let mut s = session(t.path(), &store);
    s.app_mut().histories_mut().newdate.push("+1d");
    press(&mut s, KeyCode::Down); // any key saves what changed
    assert_eq!(fs::read_to_string(store.join("newdate")).unwrap(), "+1d\n");

    let s = session(t.path(), &store);
    assert_eq!(s.app().histories().newdate.entries(), ["+1d"]);
}

#[test]
fn compare_destinations_are_kept() {
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("h");
    let mut s = session(t.path(), &store);
    s.app_mut().histories_mut().compare.push("/tmp/other");
    press(&mut s, KeyCode::Down); // any key saves what changed
    assert_eq!(
        fs::read_to_string(store.join("compare")).unwrap(),
        "/tmp/other\n"
    );

    let s = session(t.path(), &store);
    assert_eq!(s.app().histories().compare.entries(), ["/tmp/other"]);
}

#[test]
fn the_as_history_of_copy_and_move_is_kept_in_its_own_file() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.txt"), "x").unwrap();
    let store = t.path().join("cfg/history");
    let mut s = session(t.path(), &store);
    press(&mut s, KeyCode::Enter); // the file window
    typ(&mut s, "c");
    s.handle_key(Key::ctrl(KeyCode::Backspace)); // the prefilled name
    typ(&mut s, "new.txt");
    press(&mut s, KeyCode::Enter);
    press(&mut s, KeyCode::Esc);
    assert_eq!(
        fs::read_to_string(store.join("copyas")).unwrap(),
        "new.txt\n"
    );
    // No other list holds it.
    for other in ["rename", "search", "dest"] {
        let text = fs::read_to_string(store.join(other)).unwrap_or_default();
        assert!(!text.contains("new.txt"), "{other}: {text}");
    }
    let s = session(t.path(), &store);
    assert_eq!(s.app().histories().copy_as.entries(), ["new.txt"]);
    assert!(s.app().histories().rename.entries().is_empty());
    assert!(s.app().histories().view_search.entries().is_empty());
}
