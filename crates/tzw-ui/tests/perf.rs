// SPDX-License-Identifier: GPL-3.0-or-later

//! Timing sanity check of the renderer on a large in-memory tree. Ignored by
//! default (timing depends on the machine); run with
//! `cargo test --release -p tzw-ui --no-default-features --test perf -- --ignored --nocapture`.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use tzw_core::app::App;
use tzw_core::keys::{Key, KeyCode};
use tzw_core::tree::{FileEntry, Tree};
use tzw_ui::render::{page_rows_for, render};

/// 200 directories (two levels) with 1000 files each: 200,000 files.
fn big_tree() -> Tree {
    let mut tree = Tree::new(PathBuf::from("/perf-root"));
    let root = tree.root();
    for i in 0..20 {
        let top = tree.add_child(root, &OsString::from(format!("top{i:02}")));
        for j in 0..10 {
            let d = tree.add_child(top, &OsString::from(format!("sub{j:02}")));
            let files = tree.files_mut(d);
            for k in 0..1000 {
                files.push(FileEntry {
                    name: OsString::from(format!("file{k:04}.txt")),
                    size: k,
                    mtime: SystemTime::UNIX_EPOCH + Duration::from_secs(k * 1000),
                    mode: 0o100644,
                    id: (0, 0),
                    tags: u8::from(k % 7 == 0),
                });
            }
        }
    }
    tree
}

fn time_frames(app: &App, label: &str) -> Duration {
    const N: u32 = 20;
    // The first frame after a change recomputes the cached statistics.
    let start = Instant::now();
    std::hint::black_box(render(app, 120, 40));
    let first = start.elapsed();
    let start = Instant::now();
    for _ in 0..N {
        std::hint::black_box(render(app, 120, 40));
    }
    let per = start.elapsed() / N;
    println!("{label}: first frame {first:?}, then {per:?} per frame");
    first.max(per)
}

/// The copy a file operation shows its list from.
#[test]
fn clone_200k_files() {
    let tree = big_tree();
    let start = Instant::now();
    let copy = std::hint::black_box(tree.clone());
    let took = start.elapsed();
    println!("clone of 200k files: {took:?}");
    assert_eq!(copy.dir_count(), tree.dir_count());
    assert!(took < Duration::from_millis(250), "{took:?}");
}

#[test]
#[ignore]
fn render_200k_files() {
    let mut app = App::new(big_tree());
    app.set_page_rows(page_rows_for(&app, 120, 40));
    let dir = time_frames(&app, "directory window (DISK statistics)");
    app.handle_key(Key::char('s'));
    app.set_page_rows(page_rows_for(&app, 120, 40));
    let showall = time_frames(&app, "Showall file window, 200k files");
    app.handle_key(Key::plain(KeyCode::End));
    time_frames(&app, "Showall file window, highlight at the end");
    app.handle_key(Key::char('f'));
    for c in "*1.txt".chars() {
        app.handle_key(Key::char(c));
    }
    app.handle_key(Key::plain(KeyCode::Enter));
    let filtered = time_frames(&app, "Showall file window, filter *1.txt");
    app.handle_key(Key::plain(KeyCode::Esc));
    time_frames(&app, "directory window, filter *1.txt");
    assert!(filtered < Duration::from_millis(200));
    assert!(dir < Duration::from_millis(200) && showall < Duration::from_millis(200));
}
