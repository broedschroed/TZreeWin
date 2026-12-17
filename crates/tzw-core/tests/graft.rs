// SPDX-License-Identifier: GPL-3.0-or-later

//! `Tree::graft` and `App::install_log`: installing a tree that a background
//! thread logged on its own into the App's tree.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tzw_core::app::App;
use tzw_core::keys::{Key, KeyCode};
use tzw_core::tree::{log_dir, CancelToken, DirId, FileEntry, LogOptions, Tree};

fn entry(name: &str) -> FileEntry {
    FileEntry {
        name: OsString::from(name),
        size: 1,
        mtime: SystemTime::UNIX_EPOCH,
        mode: 0o100644,
        id: (0, 0),
        tags: 0,
    }
}

/// Logs `path` recursively into a fresh tree, as the worker thread does.
fn logged(path: &Path) -> Tree {
    let mut t = Tree::new(path.to_path_buf());
    let root = t.root();
    log_dir(
        &mut t,
        root,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    t
}

fn names(t: &Tree, ids: &[DirId]) -> Vec<OsString> {
    ids.iter().map(|d| t.dir_name(*d).to_owned()).collect()
}

fn file_names(t: &Tree, d: DirId) -> Vec<OsString> {
    t.files(d).iter().map(|f| f.name.clone()).collect()
}

#[test]
fn graft_into_empty_root_installs_everything() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("a/deep")).unwrap();
    fs::create_dir(tmp.path().join("b")).unwrap();
    fs::write(tmp.path().join("top.txt"), "x").unwrap();
    fs::write(tmp.path().join("a/deep/f.txt"), "x").unwrap();

    let mut tree = Tree::new(tmp.path().to_path_buf());
    let gen = tree.structure_generation();
    let root = tree.root();
    tree.graft(root, logged(tmp.path()));

    assert!(tree.structure_generation() > gen);
    assert_eq!(file_names(&tree, root), vec![OsString::from("top.txt")]);
    let kids = tree.children(root).to_vec();
    assert_eq!(names(&tree, &kids), vec!["a", "b"]);
    let deep = tree.find_dir(&tmp.path().join("a/deep")).unwrap();
    assert_eq!(file_names(&tree, deep), vec![OsString::from("f.txt")]);
    assert_eq!(tree.path(deep), tmp.path().join("a/deep"));
}

#[test]
fn graft_into_subdirectory_reuses_ids_and_drops_vanished_children() {
    let mut tree = Tree::new(PathBuf::from("/r"));
    let root = tree.root();
    let a = tree.add_child(root, OsStr::new("a"));
    let keep = tree.add_child(a, OsStr::new("keep"));
    let gone = tree.add_child(a, OsStr::new("gone"));
    tree.files_mut(a).push(entry("old.txt"));
    let other = tree.add_child(root, OsStr::new("other"));
    tree.files_mut(other).push(entry("untouched.txt"));

    // The freshly logged /r/a: keep/ (with a file), new/, one file.
    let mut sub = Tree::new(PathBuf::from("/r/a"));
    let sroot = sub.root();
    let skeep = sub.add_child(sroot, OsStr::new("keep"));
    sub.add_child(sroot, OsStr::new("new"));
    sub.files_mut(sroot).push(entry("fresh.txt"));
    sub.files_mut(skeep).push(entry("inner.txt"));

    tree.graft(a, sub);

    assert_eq!(file_names(&tree, a), vec![OsString::from("fresh.txt")]);
    let kids = tree.children(a).to_vec();
    assert_eq!(names(&tree, &kids), vec!["keep", "new"]);
    assert_eq!(kids[0], keep, "known child keeps its id");
    assert_eq!(file_names(&tree, keep), vec![OsString::from("inner.txt")]);
    assert_eq!(tree.parent(kids[1]), Some(a));
    assert!(!tree.is_attached(gone));
    assert!(tree.is_attached(keep));
    assert!(tree.is_attached(root));
    assert_eq!(
        file_names(&tree, other),
        vec![OsString::from("untouched.txt")]
    );
}

#[test]
fn graft_appends_log_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("missing");
    let mut tree = Tree::new(missing.clone());
    let root = tree.root();
    tree.graft(root, logged(&missing));
    assert_eq!(tree.errors().len(), 1);
    assert_eq!(tree.errors()[0].0, missing);
}

#[test]
fn install_log_on_initial_app_lists_the_files() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("one.txt"), "x").unwrap();
    fs::create_dir(tmp.path().join("sub")).unwrap();
    let mut app = App::new(Tree::new(tmp.path().to_path_buf()));
    assert!(app.visible_files().is_empty());
    let root = app.tree().root();
    app.install_log(root, logged(tmp.path()));
    assert_eq!(app.visible_files().len(), 1);
    assert_eq!(app.dir_rows().len(), 2);
}

#[test]
fn install_log_moves_highlight_out_of_a_vanished_directory() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("doomed")).unwrap();
    fs::write(tmp.path().join("doomed/f.txt"), "x").unwrap();
    let mut app = App::new(logged(tmp.path()));
    app.handle_key(Key::plain(KeyCode::Down));
    let doomed = app.pane().dir;
    assert_eq!(app.tree().dir_name(doomed), "doomed");

    fs::remove_dir_all(tmp.path().join("doomed")).unwrap();
    fs::write(tmp.path().join("new.txt"), "x").unwrap();
    let root = app.tree().root();
    app.install_log(root, logged(tmp.path()));

    assert_eq!(app.pane().dir, root);
    assert_eq!(app.cursor().row, 0);
    assert_eq!(app.visible_files().len(), 1);
}

// ---- Final review I1: vanished directories must not stay visible ----------

use tzw_core::view::{collect_files, stats_for, FileRef, Sort, SortKey, WindowKind};

fn all_paths(t: &Tree, refs: &[FileRef]) -> Vec<PathBuf> {
    refs.iter()
        .map(|r| t.path(r.dir).join(&t.files(r.dir)[r.idx].name))
        .collect()
}

/// A tree of `root` with doomed/f.txt and keep.txt, then doomed deleted on
/// disk and the root relogged (graft, as the worker does).
fn relogged_without_doomed(root: &Path) -> Tree {
    fs::create_dir(root.join("doomed")).unwrap();
    fs::create_dir(root.join("doomed/inner")).unwrap();
    fs::write(root.join("doomed/f.txt"), "x").unwrap();
    fs::write(root.join("doomed/inner/g.txt"), "x").unwrap();
    fs::write(root.join("keep.txt"), "x").unwrap();
    let mut tree = logged(root);
    let r = tree.root();
    tree.tag_matching_all(&tzw_core::filter::Filter::all(), true);
    fs::remove_dir_all(root.join("doomed")).unwrap();
    tree.graft(r, logged(root));
    tree
}

#[test]
fn showall_global_and_stats_skip_vanished_directories_after_graft() {
    let tmp = tempfile::tempdir().unwrap();
    let mut tree = relogged_without_doomed(tmp.path());
    let root = tree.root();
    let f = tzw_core::filter::Filter::all();
    let sort = Sort {
        key: SortKey::Name,
        ascending: true,
    };
    for kind in [WindowKind::Showall, WindowKind::Global] {
        let refs = collect_files(&tree, kind, root, &f, false, sort);
        assert_eq!(
            all_paths(&tree, &refs),
            vec![tmp.path().join("keep.txt")],
            "{kind:?}"
        );
        let (total, matching) = stats_for(&tree, kind, root, &f, false);
        assert_eq!((total.files, total.dirs), (1, 1), "{kind:?}");
        assert_eq!(matching.files, 1, "{kind:?}");
    }
    // Ctrl-T over everything and the tag counts see only real files.
    assert_eq!(tree.tag_matching_all(&f, false), 0);
    assert_eq!(tree.tag_matching_all(&f, true), 1);
    assert_eq!(tree.tagged_count(&f).0, 1);
    assert_eq!(tree.invert_tags_all(&f), 1);
}

#[test]
fn relog_with_log_dir_also_drops_files_of_vanished_directories() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("doomed")).unwrap();
    fs::write(tmp.path().join("doomed/f.txt"), "x").unwrap();
    let mut tree = logged(tmp.path());
    let doomed = tree.children(tree.root())[0];
    fs::remove_dir_all(tmp.path().join("doomed")).unwrap();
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
    assert!(!tree.is_attached(doomed));
    assert!(tree.files(doomed).is_empty());
    let refs = collect_files(
        &tree,
        WindowKind::Showall,
        root,
        &tzw_core::filter::Filter::all(),
        false,
        Sort {
            key: SortKey::Name,
            ascending: true,
        },
    );
    assert!(refs.is_empty());
}

#[test]
fn recreated_directory_lists_only_the_new_files() {
    let tmp = tempfile::tempdir().unwrap();
    let mut tree = relogged_without_doomed(tmp.path());
    fs::create_dir(tmp.path().join("doomed")).unwrap();
    fs::write(tmp.path().join("doomed/new.txt"), "x").unwrap();
    let root = tree.root();
    tree.graft(root, logged(tmp.path()));
    let refs = collect_files(
        &tree,
        WindowKind::Showall,
        root,
        &tzw_core::filter::Filter::all(),
        false,
        Sort {
            key: SortKey::Name,
            ascending: true,
        },
    );
    let mut got = all_paths(&tree, &refs);
    got.sort();
    assert_eq!(
        got,
        vec![
            tmp.path().join("doomed/new.txt"),
            tmp.path().join("keep.txt")
        ]
    );
    // No stale entry of a detached id resolves to the new directory.
    for i in 0..tree.dir_count() as u32 {
        let d = DirId(i);
        if !tree.is_attached(d) {
            assert!(tree.files(d).is_empty(), "detached {d:?} keeps files");
            assert!(tree.children(d).is_empty(), "detached {d:?} keeps children");
        }
    }
}

#[test]
fn showall_in_the_app_after_relog_lists_no_phantom_files() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("doomed")).unwrap();
    fs::write(tmp.path().join("doomed/f.txt"), "x").unwrap();
    fs::write(tmp.path().join("keep.txt"), "x").unwrap();
    let mut app = App::new(logged(tmp.path()));
    fs::remove_dir_all(tmp.path().join("doomed")).unwrap();
    let root = app.tree().root();
    app.install_log(root, logged(tmp.path()));
    app.handle_key(Key::plain(KeyCode::Char('s')));
    assert_eq!(app.visible_files().len(), 1);
    assert_eq!(app.scope_stats().0.files, 1);
}

#[test]
fn treespec_esc_after_relog_does_not_return_to_a_vanished_directory() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("doomed")).unwrap();
    fs::write(tmp.path().join("doomed/f.txt"), "x").unwrap();
    let mut app = App::new(logged(tmp.path()));
    app.handle_key(Key::plain(KeyCode::Down));
    assert_eq!(app.tree().dir_name(app.pane().dir), "doomed");
    app.handle_key(Key::plain(KeyCode::Char('\\')));
    fs::remove_dir_all(tmp.path().join("doomed")).unwrap();
    let root = app.tree().root();
    app.install_log(root, logged(tmp.path()));
    app.handle_key(Key::plain(KeyCode::Esc));
    assert!(app.tree().is_attached(app.pane().dir));
    assert_eq!(app.pane().dir, root);
    app.handle_key(Key::plain(KeyCode::Enter));
    assert!(app.visible_files().is_empty());
}
