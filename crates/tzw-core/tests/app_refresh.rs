// SPDX-License-Identifier: GPL-3.0-or-later

//! Incremental `App::refresh`: the visible file list is only recomputed when
//! its inputs change. The timing test is ignored by default; run with
//! `cargo test --release -p tzw-core --test app_refresh -- --ignored --nocapture`.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use tzw_core::app::App;
use tzw_core::keys::{Key, KeyCode, Window};
use tzw_core::tree::{FileEntry, Tree};
use tzw_core::view::{collect_files, stats_for, FileRef, WindowKind};

/// `tops` top directories with `subs` subdirectories of `files` files each.
fn mem_tree(tops: usize, subs: usize, files: u64) -> Tree {
    let mut tree = Tree::new(PathBuf::from("/mem-root"));
    let root = tree.root();
    for i in 0..tops {
        let top = tree.add_child(root, &OsString::from(format!("top{i:02}")));
        for j in 0..subs {
            let d = tree.add_child(top, &OsString::from(format!("sub{j:02}")));
            let list = tree.files_mut(d);
            for k in 0..files {
                // Sizes and dates out of name order, so sorts differ.
                let v = (k * 37 + j as u64 * 11) % files.max(1);
                list.push(FileEntry {
                    name: OsString::from(format!("file{k:04}.{}", ["txt", "bin"][k as usize % 2])),
                    size: v,
                    mtime: SystemTime::UNIX_EPOCH + Duration::from_secs(v * 1000),
                    mode: 0o100644,
                    id: (0, 0),
                    tags: u8::from(k % 7 == 0),
                });
            }
        }
    }
    tree
}

fn ctrl(c: char) -> Key {
    Key::ctrl(KeyCode::Char(c))
}

fn alt(c: char) -> Key {
    Key::alt(KeyCode::Char(c))
}

fn plain(code: KeyCode) -> Key {
    Key::plain(code)
}

/// The list a full recomputation would produce for the current inputs.
fn fresh(app: &App) -> Vec<FileRef> {
    let (kind, tags_only) = match *app.window() {
        Window::File(k) => (k, app.pane().tags_only),
        _ => (WindowKind::Normal, false),
    };
    collect_files(
        app.tree(),
        kind,
        app.pane().dir,
        app.filter(),
        tags_only,
        app.pane().sort,
    )
}

/// Presses `k`; asserts the list is up to date and returns the number of
/// list rebuilds the key caused.
fn step(app: &mut App, k: Key) -> u64 {
    let before = app.list_rebuilds();
    app.handle_key(k);
    assert_eq!(app.visible_files(), fresh(app), "after {k:?}");
    assert!(app.pane().file_row < app.visible_files().len().max(1));
    app.list_rebuilds() - before
}

/// Calls `refresh()`; returns the number of rebuilds it caused.
fn refresh(app: &mut App) -> u64 {
    let before = app.list_rebuilds();
    app.refresh();
    app.list_rebuilds() - before
}

/// Scope statistics are current (not a stale cache entry).
fn check_stats(app: &App) {
    let kind = match *app.window() {
        Window::File(k) => k,
        _ => WindowKind::Showall,
    };
    let dir = match kind {
        WindowKind::Normal | WindowKind::Branch => app.pane().dir,
        _ => app.tree().root(),
    };
    assert_eq!(
        app.scope_stats(),
        stats_for(app.tree(), kind, dir, app.filter(), false)
    );
}

fn small_app() -> App {
    let mut app = App::new(mem_tree(2, 2, 30));
    app.set_page_rows(5);
    app
}

#[test]
fn navigation_and_prompt_keys_do_not_rebuild_the_list() {
    let mut app = small_app();
    assert_eq!(step(&mut app, Key::char('s')), 1, "window switch");
    assert_eq!(app.visible_files().len(), 120);
    for k in [
        plain(KeyCode::Down),
        plain(KeyCode::Down),
        plain(KeyCode::Up),
        plain(KeyCode::End),
        plain(KeyCode::Home),
        plain(KeyCode::PgDn),
        plain(KeyCode::PgDn),
        plain(KeyCode::PgUp),
        plain(KeyCode::Right),
        plain(KeyCode::Left),
        Key::char(' '),
        Key::shift(KeyCode::Char('F')),
        Key::char('q'),
        Key::char('n'),
        Key::char('f'),
        Key::char('*'),
        plain(KeyCode::Backspace),
        plain(KeyCode::Esc),
        Key::char('|'),
        Key::char('f'),
        Key::char('i'),
        plain(KeyCode::Esc),
        alt('s'),
        plain(KeyCode::Esc),
    ] {
        assert_eq!(step(&mut app, k), 0, "{k:?} must not rebuild");
    }
    assert_eq!(refresh(&mut app), 0, "explicit refresh, inputs unchanged");
    app.set_page_rows(7);
    assert_eq!(refresh(&mut app), 0);
}

#[test]
fn directory_window_rebuilds_only_when_the_directory_changes() {
    let mut app = small_app();
    assert_eq!(step(&mut app, plain(KeyCode::Up)), 0, "already at the top");
    assert_eq!(step(&mut app, plain(KeyCode::Down)), 1);
    assert_eq!(step(&mut app, plain(KeyCode::Down)), 1);
    assert_eq!(step(&mut app, plain(KeyCode::Up)), 1);
    assert_eq!(refresh(&mut app), 0);
    // Enter shows the same files as the small file window.
    assert_eq!(step(&mut app, plain(KeyCode::Enter)), 0);
    assert_eq!(step(&mut app, plain(KeyCode::Esc)), 0);
    assert_eq!(step(&mut app, Key::char('b')), 1);
    assert_eq!(step(&mut app, plain(KeyCode::Esc)), 1);
}

#[test]
fn tagging_in_a_normal_window_keeps_the_list_but_updates_statistics() {
    let mut app = small_app();
    step(&mut app, Key::char('s'));
    let list = app.visible_files().to_vec();
    for k in [
        Key::char('t'),
        Key::char('t'),
        Key::char('u'),
        ctrl('t'),
        ctrl('u'),
        Key::char('i'),
        Key::char('t'),
        ctrl('i'),
        Key::char('t'),
        alt('t'),
        Key::char('d'),
        alt('u'),
        Key::char('u'),
    ] {
        assert_eq!(step(&mut app, k), 0, "{k:?} must not rebuild");
        assert_eq!(refresh(&mut app), 0, "refresh after {k:?}");
        check_stats(&app);
    }
    assert_eq!(app.visible_files(), list);
    // Directory window tagging: T moves to the next directory (one rebuild
    // for the directory change), C-T none.
    step(&mut app, plain(KeyCode::Esc));
    assert_eq!(step(&mut app, ctrl('t')), 0);
    check_stats(&app);
    assert_eq!(step(&mut app, Key::char('u')), 1);
    check_stats(&app);
}

#[test]
fn tagging_in_a_tags_only_window_changes_the_list_on_refresh() {
    let mut app = small_app();
    step(&mut app, Key::char('s'));
    step(&mut app, ctrl('u'));
    step(&mut app, Key::char('t'));
    step(&mut app, Key::char('t'));
    step(&mut app, Key::char('t'));
    assert_eq!(step(&mut app, ctrl('e')), 0, "unbound key");
    assert_eq!(step(&mut app, plain(KeyCode::Home)), 0);
    let before = app.list_rebuilds();
    app.handle_key(Key::ctrl(KeyCode::Enter));
    assert_eq!(app.list_rebuilds() - before, 1);
    assert!(app.pane().tags_only);
    assert_eq!(app.visible_files().len(), 3);
    // Untagging keeps the file listed until a refresh (manual 1.7.1).
    let before = app.list_rebuilds();
    app.handle_key(Key::char('u'));
    assert_eq!(app.list_rebuilds(), before);
    assert_eq!(app.visible_files().len(), 3);
    check_stats(&app);
    let kept = app.cursor().file;
    assert_eq!(refresh(&mut app), 1, "tags changed in Tags-Only mode");
    assert_eq!(app.visible_files(), fresh(&app));
    assert_eq!(app.visible_files().len(), 2);
    assert_eq!(app.cursor().file, kept, "highlight kept by identity");
    assert_eq!(refresh(&mut app), 0);
}

#[test]
fn filter_sort_and_tags_only_changes_rebuild() {
    let mut app = small_app();
    step(&mut app, Key::char('s'));
    step(&mut app, plain(KeyCode::Down));
    step(&mut app, plain(KeyCode::Down));
    let hl = app.cursor().file;
    // Sort by size: rebuild, highlight kept.
    step(&mut app, alt('s'));
    assert_eq!(step(&mut app, Key::char('s')), 1);
    assert_eq!(app.cursor().file, hl);
    // Same sort again: nothing to do.
    step(&mut app, alt('s'));
    assert_eq!(step(&mut app, plain(KeyCode::Enter)), 0);
    step(&mut app, alt('s'));
    step(&mut app, Key::char('o'));
    assert_eq!(step(&mut app, plain(KeyCode::Enter)), 1, "descending");
    assert_eq!(app.cursor().file, hl);
    // Filter.
    for c in "f*.txt".chars() {
        step(&mut app, Key::char(c));
    }
    assert_eq!(step(&mut app, plain(KeyCode::Enter)), 1);
    assert_eq!(app.visible_files().len(), 60);
    for c in "f*.txt".chars() {
        step(&mut app, Key::char(c));
    }
    assert_eq!(step(&mut app, plain(KeyCode::Enter)), 0, "same filter");
    step(&mut app, Key::char('i'));
    assert_eq!(step(&mut app, Key::char('f')), 1, "inverted filter");
    assert_eq!(app.visible_files().len(), 60);
    // Tags-Only on and off.
    step(&mut app, Key::char('t'));
    assert_eq!(step(&mut app, Key::ctrl(KeyCode::Enter)), 1);
    assert!(app.pane().tags_only);
    assert_eq!(step(&mut app, Key::ctrl(KeyCode::F(4))), 1);
    assert!(!app.pane().tags_only);
}

#[test]
fn opening_a_tags_only_window_builds_the_list_once() {
    let mut app = small_app();
    step(&mut app, ctrl('t'));
    assert_eq!(step(&mut app, ctrl('s')), 1);
    assert!(app.pane().tags_only);
    assert_eq!(step(&mut app, plain(KeyCode::Esc)), 1);
    step(&mut app, ctrl('u'));
    assert_eq!(step(&mut app, ctrl('s')), 0, "no tagged files: no window");
    assert_eq!(*app.window(), Window::Dir);
}

#[test]
fn external_tree_changes_rebuild_on_refresh() {
    let mut app = small_app();
    step(&mut app, Key::char('s'));
    step(&mut app, plain(KeyCode::End));
    let d = app.cursor().file.unwrap().dir;
    // A pure tag flip: no rebuild outside Tags-Only mode.
    app.tree_mut().set_tag(d, 0, true);
    assert_eq!(refresh(&mut app), 0);
    check_stats(&app);
    // A new file (as after a relog or a copy): rebuild.
    app.tree_mut().files_mut(d).insert(
        0,
        FileEntry {
            name: OsString::from("aaa.new"),
            size: 1,
            mtime: SystemTime::UNIX_EPOCH,
            mode: 0o100644,
            id: (0, 0),
            tags: 0,
        },
    );
    assert_eq!(refresh(&mut app), 1);
    assert_eq!(app.visible_files(), fresh(&app));
    assert_eq!(app.visible_files().len(), 121);
    check_stats(&app);
    // Any `files_mut` access counts as structural, even if only a tag
    // changed through it.
    app.tree_mut().files_mut(d)[0].set_tagged_on(0, false);
    assert_eq!(refresh(&mut app), 1);
    assert_eq!(app.visible_files(), fresh(&app));
}

fn per_key(app: &mut App, n: u32, label: &str, mut f: impl FnMut(&mut App)) -> Duration {
    let start = Instant::now();
    for _ in 0..n {
        f(app);
    }
    let per = start.elapsed() / n;
    println!("{label}: {:.3} ms per key", per.as_secs_f64() * 1000.0);
    per
}

fn filter(app: &mut App, text: &str) {
    app.handle_key(Key::char('f'));
    for c in text.chars() {
        app.handle_key(Key::char(c));
    }
    app.handle_key(Key::plain(KeyCode::Enter));
}

#[test]
#[ignore]
fn refresh_cost_200k_files() {
    let mut app = App::new(mem_tree(20, 10, 1000));
    app.set_page_rows(30);
    per_key(&mut app, 50, "directory window Down/Up", |a| {
        a.handle_key(Key::plain(KeyCode::Down));
        a.handle_key(Key::plain(KeyCode::Up));
    });
    app.handle_key(Key::char('s'));
    assert_eq!(app.visible_files().len(), 200_000);
    per_key(&mut app, 50, "Showall Down", |a| {
        a.handle_key(Key::plain(KeyCode::Down));
    });
    per_key(&mut app, 50, "Showall T (tag, next)", |a| {
        a.handle_key(Key::char('t'));
    });
    per_key(
        &mut app,
        20,
        "Showall explicit refresh(), inputs unchanged",
        |a| {
            a.refresh();
        },
    );
    per_key(&mut app, 20, "Showall T + refresh()", |a| {
        a.handle_key(Key::char('t'));
        a.refresh();
    });
    per_key(
        &mut app,
        4,
        "Showall filter change pair (set, reset)",
        |a| {
            filter(a, "*1.txt");
            filter(a, "");
        },
    );
    app.handle_key(Key::plain(KeyCode::Home));
    app.handle_key(Key::ctrl(KeyCode::Enter));
    assert!(app.pane().tags_only);
    per_key(&mut app, 50, "Showall Tags-Only Down", |a| {
        a.handle_key(Key::plain(KeyCode::Down));
    });
    app.handle_key(Key::plain(KeyCode::Esc));
    per_key(
        &mut app,
        4,
        "directory window Ctrl-S (Tags-Only Showall) + Esc",
        |a| {
            a.handle_key(Key::ctrl(KeyCode::Char('s')));
            a.handle_key(Key::plain(KeyCode::Esc));
        },
    );
}
