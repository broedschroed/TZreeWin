// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs;
use std::time::{Duration, SystemTime};
use tzw_core::app::App;
use tzw_core::filter::{Date, Filter};
use tzw_core::keys::{Key, KeyCode};
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};
use tzw_core::view::{
    collect_files, split_extension, stats, FileRef, Sort, SortKey, WindowKind, EXT_DEFAULT, EXT_MAX,
};

fn today() -> Date {
    Date {
        y: 2026,
        m: 12,
        d: 12,
    }
}

fn set_mtime(p: &std::path::Path, secs: u64) {
    let f = fs::OpenOptions::new().write(true).open(p).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

/// root: Bb.txt(10,t300) a.TXT(100,t200) c.bin(1,t100)
/// root/x: d.txt(1000,t50) E.bin(5,t400)
/// root/x/y: f.txt(7,t10)
/// root/z: g.txt(3,t20)
fn sample() -> (tempfile::TempDir, Tree) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir_all(p.join("x/y")).unwrap();
    fs::create_dir(p.join("z")).unwrap();
    let files: [(&str, usize, u64); 7] = [
        ("Bb.txt", 10, 300),
        ("a.TXT", 100, 200),
        ("c.bin", 1, 100),
        ("x/d.txt", 1000, 50),
        ("x/E.bin", 5, 400),
        ("x/y/f.txt", 7, 10),
        ("z/g.txt", 3, 20),
    ];
    for (n, size, mt) in files {
        fs::write(p.join(n), vec![0; size]).unwrap();
        set_mtime(&p.join(n), mt);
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
    (t, tree)
}

fn dir(tree: &Tree, name: &str) -> DirId {
    (0..tree.dir_count() as u32)
        .map(DirId)
        .find(|d| tree.dir_name(*d) == name)
        .unwrap()
}

fn names(tree: &Tree, refs: &[FileRef]) -> Vec<String> {
    refs.iter()
        .map(|r| tree.files(r.dir)[r.idx].name.to_string_lossy().into_owned())
        .collect()
}

fn by(key: SortKey, ascending: bool) -> Sort {
    Sort { key, ascending }
}

fn all() -> Filter {
    Filter::all()
}

#[test]
fn normal_lists_only_current_dir() {
    let (_t, tree) = sample();
    let x = dir(&tree, "x");
    let r = collect_files(
        &tree,
        WindowKind::Normal,
        x,
        &all(),
        false,
        by(SortKey::Name, true),
    );
    assert_eq!(names(&tree, &r), ["d.txt", "E.bin"]);
}

#[test]
fn branch_lists_current_and_descendants() {
    let (_t, tree) = sample();
    let x = dir(&tree, "x");
    let r = collect_files(
        &tree,
        WindowKind::Branch,
        x,
        &all(),
        false,
        by(SortKey::Name, true),
    );
    assert_eq!(names(&tree, &r), ["d.txt", "E.bin", "f.txt"]);
}

#[test]
fn showall_and_global_list_all_logged_files() {
    let (_t, tree) = sample();
    let x = dir(&tree, "x");
    for kind in [WindowKind::Showall, WindowKind::Global] {
        let r = collect_files(&tree, kind, x, &all(), false, by(SortKey::Name, true));
        assert_eq!(
            names(&tree, &r),
            ["a.TXT", "Bb.txt", "c.bin", "d.txt", "E.bin", "f.txt", "g.txt"]
        );
    }
}

#[test]
fn sort_name_is_case_insensitive_both_directions() {
    let (_t, tree) = sample();
    let root = tree.root();
    let asc = collect_files(
        &tree,
        WindowKind::Normal,
        root,
        &all(),
        false,
        by(SortKey::Name, true),
    );
    assert_eq!(names(&tree, &asc), ["a.TXT", "Bb.txt", "c.bin"]);
    let desc = collect_files(
        &tree,
        WindowKind::Normal,
        root,
        &all(),
        false,
        by(SortKey::Name, false),
    );
    assert_eq!(names(&tree, &desc), ["c.bin", "Bb.txt", "a.TXT"]);
}

#[test]
fn sort_extension_then_name() {
    let (_t, tree) = sample();
    let root = tree.root();
    let asc = collect_files(
        &tree,
        WindowKind::Branch,
        root,
        &all(),
        false,
        by(SortKey::Extension, true),
    );
    assert_eq!(
        names(&tree, &asc),
        ["c.bin", "E.bin", "a.TXT", "Bb.txt", "d.txt", "f.txt", "g.txt"]
    );
    let desc = collect_files(
        &tree,
        WindowKind::Branch,
        root,
        &all(),
        false,
        by(SortKey::Extension, false),
    );
    assert_eq!(
        names(&tree, &desc),
        ["g.txt", "f.txt", "d.txt", "Bb.txt", "a.TXT", "E.bin", "c.bin"]
    );
}

#[test]
fn sort_size_and_date() {
    let (_t, tree) = sample();
    let root = tree.root();
    let k = |key, asc| {
        names(
            &tree,
            &collect_files(&tree, WindowKind::Global, root, &all(), false, by(key, asc)),
        )
    };
    assert_eq!(
        k(SortKey::Size, true),
        ["c.bin", "g.txt", "E.bin", "f.txt", "Bb.txt", "a.TXT", "d.txt"]
    );
    assert_eq!(
        k(SortKey::Size, false),
        ["d.txt", "a.TXT", "Bb.txt", "f.txt", "E.bin", "g.txt", "c.bin"]
    );
    assert_eq!(
        k(SortKey::Date, true),
        ["f.txt", "g.txt", "d.txt", "c.bin", "a.TXT", "Bb.txt", "E.bin"]
    );
    assert_eq!(
        k(SortKey::Date, false),
        ["E.bin", "Bb.txt", "a.TXT", "c.bin", "d.txt", "g.txt", "f.txt"]
    );
}

#[test]
fn sort_dir_orders_by_path_then_name() {
    let (_t, tree) = sample();
    let root = tree.root();
    let r = collect_files(
        &tree,
        WindowKind::Global,
        root,
        &all(),
        false,
        by(SortKey::Dir, true),
    );
    assert_eq!(
        names(&tree, &r),
        ["a.TXT", "Bb.txt", "c.bin", "d.txt", "E.bin", "f.txt", "g.txt"]
    );
}

#[test]
fn filter_and_tags_only_combine() {
    let (_t, mut tree) = sample();
    let x = dir(&tree, "x");
    // Tag only d.txt (matches *.txt) and E.bin (does not match *.txt).
    for e in tree.files_mut(x) {
        e.set_tagged_on(0, true);
    }
    let root = tree.root();
    for e in tree.files_mut(root) {
        e.set_tagged_on(0, e.name == "c.bin"); // tagged, no match
    }
    let txt = Filter::parse("*.txt", today()).unwrap();
    let run = |f: &Filter, tags_only| {
        names(
            &tree,
            &collect_files(
                &tree,
                WindowKind::Global,
                x,
                f,
                tags_only,
                by(SortKey::Name, true),
            ),
        )
    };
    // Filter only: untagged matches are listed too.
    assert_eq!(
        run(&txt, false),
        ["a.TXT", "Bb.txt", "d.txt", "f.txt", "g.txt"]
    );
    // Filter + tags-only: only the tagged match remains.
    assert_eq!(run(&txt, true), ["d.txt"]);
    // Tags-only without a filter: all tagged files, matching or not.
    assert_eq!(run(&all(), true), ["c.bin", "d.txt", "E.bin"]);
}

#[test]
fn sort_attr_by_mode_both_directions() {
    let (_t, mut tree) = sample();
    let root = tree.root();
    for e in tree.files_mut(root) {
        e.mode = match e.name.to_str().unwrap() {
            "a.TXT" => 0o644,
            "Bb.txt" => 0o444,
            _ => 0o755,
        };
    }
    let k = |asc| {
        names(
            &tree,
            &collect_files(
                &tree,
                WindowKind::Normal,
                root,
                &all(),
                false,
                by(SortKey::Attr, asc),
            ),
        )
    };
    assert_eq!(k(true), ["Bb.txt", "a.TXT", "c.bin"]);
    assert_eq!(k(false), ["c.bin", "a.TXT", "Bb.txt"]);
}

#[test]
fn sort_dir_descending() {
    let (_t, tree) = sample();
    let r = collect_files(
        &tree,
        WindowKind::Global,
        tree.root(),
        &all(),
        false,
        by(SortKey::Dir, false),
    );
    assert_eq!(
        names(&tree, &r),
        ["g.txt", "f.txt", "E.bin", "d.txt", "c.bin", "Bb.txt", "a.TXT"]
    );
}

#[test]
fn stats_counts_files_bytes_tags_and_dirs() {
    let (_t, mut tree) = sample();
    let x = dir(&tree, "x");
    for e in tree.files_mut(x) {
        e.set_tagged_on(0, e.name == "d.txt"); // 1000 bytes
    }
    let r = collect_files(
        &tree,
        WindowKind::Branch,
        x,
        &all(),
        false,
        by(SortKey::Name, true),
    );
    let s = stats(&tree, &r);
    assert_eq!(s.files, 3);
    assert_eq!(s.bytes, 1000 + 5 + 7);
    assert_eq!(s.tagged, 1);
    assert_eq!(s.tagged_bytes, 1000);
    assert_eq!(s.dirs, 2);
    let empty = stats(&tree, &[]);
    assert_eq!((empty.files, empty.bytes, empty.dirs), (0, 0, 0));
}

#[test]
fn filter_sees_real_path_lengths() {
    let (t, tree) = sample();
    let root = tree.root();
    // R = relative path length including name: "x/y/f.txt" is 9 chars.
    let rel = Filter::parse("=R9", today());
    let full = t.path().to_string_lossy().chars().count() + 1 + "x/y/f.txt".len();
    let fl = Filter::parse(&format!("=F{full}"), today());
    for f in [rel, fl] {
        let f = f.unwrap();
        let r = collect_files(
            &tree,
            WindowKind::Global,
            root,
            &f,
            false,
            by(SortKey::Name, true),
        );
        assert_eq!(names(&tree, &r), ["f.txt"]);
    }
}

#[cfg(unix)]
#[test]
fn non_utf8_names_do_not_panic() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let (_t, mut tree) = sample();
    let root = tree.root();
    let mut e = tree.files(root)[0].clone();
    e.name = OsString::from_vec(vec![b'f', 0xff, 0xfe, b'.', b'x']);
    tree.files_mut(root).push(e);
    for key in [SortKey::Name, SortKey::Extension, SortKey::Dir] {
        let r = collect_files(
            &tree,
            WindowKind::Global,
            root,
            &all(),
            false,
            by(key, true),
        );
        assert_eq!(r.len(), 8);
    }
}

// ---------------------------------------------------------------------------
// stats_for: totals and matching totals in one pass (renderer, Task 10)
// ---------------------------------------------------------------------------

#[test]
fn stats_for_equals_stats_over_collected_files() {
    use tzw_core::view::stats_for;
    let (_t, mut tree) = sample();
    // Tag a few files in different directories.
    let x = dir(&tree, "x");
    let y = dir(&tree, "y");
    let root = tree.root();
    tree.files_mut(root)[0].set_tagged_on(0, true);
    tree.files_mut(x)[1].set_tagged_on(0, true);
    tree.files_mut(y)[0].set_tagged_on(0, true);
    let filters = [
        all(),
        Filter::parse("*.txt", today()).unwrap(),
        Filter::parse("*.txt", today()).unwrap().inverted(),
        Filter::parse(">s5", today()).unwrap(),
        // Path length specs need the prefix lengths.
        Filter::parse(">r6", today()).unwrap(),
        Filter::parse("<f1000 *.bin", today()).unwrap(),
    ];
    let sort = by(SortKey::Name, true);
    for kind in [
        WindowKind::Normal,
        WindowKind::Branch,
        WindowKind::Showall,
        WindowKind::Global,
    ] {
        for cur in [root, x, y] {
            for f in &filters {
                for tags_only in [false, true] {
                    let want_total = stats(
                        &tree,
                        &collect_files(&tree, kind, cur, &all(), tags_only, sort),
                    );
                    let want_match =
                        stats(&tree, &collect_files(&tree, kind, cur, f, tags_only, sort));
                    assert_eq!(
                        stats_for(&tree, kind, cur, f, tags_only),
                        (want_total, want_match),
                        "{kind:?} {cur:?} tags_only={tags_only}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_extension_is_split_off_with_its_dot() {
    assert_eq!(split_extension("main.rs"), ("main", ".rs"));
    assert_eq!(split_extension("a.tar.gz"), ("a.tar", ".gz"));
    assert_eq!(split_extension(".bashrc"), (".bashrc", ""));
    assert_eq!(split_extension("README"), ("README", ""));
    assert_eq!(split_extension("a."), ("a", "."));
}

#[test]
fn shift_left_and_right_move_the_extension_column() {
    let (_t, tree) = sample();
    let mut app = App::new(tree);
    let left = Key::shift(KeyCode::Left);
    let right = Key::shift(KeyCode::Right);
    assert_eq!(app.ext_width(), EXT_DEFAULT);
    app.handle_key(left);
    assert_eq!(app.ext_width(), EXT_DEFAULT + 1);
    app.handle_key(right);
    app.handle_key(right);
    assert_eq!(app.ext_width(), EXT_DEFAULT - 1);

    // Narrowest column, then none; further Shift-Right keeps none.
    app.set_ext_width(2);
    app.handle_key(right);
    assert_eq!(app.ext_width(), 0);
    app.handle_key(right);
    assert_eq!(app.ext_width(), 0);
    app.handle_key(left);
    assert_eq!(app.ext_width(), 2);

    app.set_ext_width(1);
    assert_eq!(app.ext_width(), 2);
    app.set_ext_width(1000);
    assert_eq!(app.ext_width(), EXT_MAX);
    app.handle_key(left);
    assert_eq!(app.ext_width(), EXT_MAX);

    // The file window has the same keys.
    app.handle_key(Key::plain(KeyCode::Enter));
    app.handle_key(right);
    assert_eq!(app.ext_width(), EXT_MAX - 1);
}
