// SPDX-License-Identifier: GPL-3.0-or-later

//! Drives in the App: L (Log), `<` `>`, Alt-R, Global, Treespec, Browse,
//! split screen and mount points. Everything happens in temporary
//! directories; mounts are given as a list.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::*;
use tzw_core::app::{App, Effect, PromptKind};
use tzw_core::keys::Window;
use tzw_core::mounts::Mounts;
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};
use tzw_core::view::WindowKind;

/// base/a/{x/1, 2}, base/b/{y/3}, base/c/4
fn sample() -> (tempfile::TempDir, PathBuf, App) {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    make(&base, &["a/x/1", "a/2", "b/y/3", "c/4", "f"]);
    let mut tree = Tree::with_mounts(base.join("a"), Mounts::fixed(Vec::new()));
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    (t, base, App::new(tree))
}

/// Carries out the drive logs among `fx` as the session does.
fn run_logs(app: &mut App, fx: &[Effect]) {
    for e in fx {
        if let Effect::LogDrive(d) = e {
            let mut sub = Tree::with_mounts(app.tree().path(*d), app.tree().mounts().clone());
            let top = sub.root();
            log_dir(
                &mut sub,
                top,
                false,
                &LogOptions::default(),
                &CancelToken::default(),
                &mut |_| {},
            )
            .unwrap();
            app.install_level(*d, sub);
        }
    }
}

/// L, the path, Enter; runs the log.
fn log_path(app: &mut App, path: &str) -> Vec<Effect> {
    press(app, "l");
    assert!(matches!(
        app.prompt().map(|p| p.kind),
        Some(PromptKind::Log)
    ));
    set_line(app, path);
    let fx = app.handle_key(key("Enter"));
    run_logs(app, &fx);
    fx
}

fn here(app: &App) -> PathBuf {
    app.tree().path(app.pane().dir)
}

fn drive_paths(app: &App) -> Vec<PathBuf> {
    let t = app.tree();
    t.drives().iter().map(|&d| t.path(d)).collect()
}

fn listed(app: &App) -> Vec<String> {
    let t = app.tree();
    app.visible_files()
        .iter()
        .map(|r| t.files(r.dir)[r.idx].name.to_string_lossy().into_owned())
        .collect()
}

fn dir_at(app: &App, path: &Path) -> DirId {
    app.tree().find_dir(path).expect("in the tree")
}

#[test]
fn l_logs_a_new_drive_one_level_and_makes_it_current() {
    let (_t, base, mut app) = sample();
    let fx = log_path(&mut app, base.join("b").to_str().unwrap());
    assert!(fx.iter().any(|e| matches!(e, Effect::LogDrive(_))));
    assert_eq!(drive_paths(&app), vec![base.join("a"), base.join("b")]);
    assert_eq!(here(&app), base.join("b"));
    assert_eq!(app.tree().path(app.tree().root()), base.join("b"));
    let y = dir_at(&app, &base.join("b/y"));
    assert!(!app.tree().is_logged(y), "one level only");
    assert_eq!(
        app.histories().log.entries().last().unwrap(),
        base.join("b").to_str().unwrap()
    );
    // The directory window lists only the current drive.
    let t = app.tree();
    assert!(app
        .dir_rows()
        .iter()
        .all(|&d| t.drive_of(d) == Some(t.root())));
}

#[test]
fn l_works_in_file_windows_and_expands_the_home_directory() {
    let (_t, base, mut app) = sample();
    app.set_home_dir(Some(base.clone()));
    press(&mut app, "Enter");
    assert!(matches!(app.window(), Window::File(_)));
    log_path(&mut app, "~/c");
    assert_eq!(here(&app), base.join("c"));
    assert_eq!(listed(&app), vec!["4"]);
}

#[test]
fn l_on_a_file_or_a_missing_path_changes_nothing() {
    let (_t, base, mut app) = sample();
    let before = app.pane().dir;
    let fx = log_path(&mut app, base.join("f").to_str().unwrap());
    assert!(fx.contains(&Effect::Beep));
    assert!(app.message().unwrap().contains("not a directory"));
    log_path(&mut app, base.join("nothing").to_str().unwrap());
    assert_eq!(drive_paths(&app), vec![base.join("a")]);
    assert_eq!(app.pane().dir, before);
    assert!(app.prompt().is_none());
}

#[test]
fn l_inside_a_drive_goes_there_and_l_on_a_drive_switches_to_it() {
    let (_t, base, mut app) = sample();
    fs::create_dir_all(base.join("a/x/deep/er")).unwrap();
    let fx = log_path(&mut app, base.join("a/x/deep/er").to_str().unwrap());
    assert!(!fx.iter().any(|e| matches!(e, Effect::LogDrive(_))));
    assert_eq!(drive_paths(&app), vec![base.join("a")]);
    assert_eq!(here(&app), base.join("a/x/deep/er"));
    log_path(&mut app, base.join("b").to_str().unwrap());
    log_path(&mut app, &format!("{}/", base.join("a").display()));
    assert_eq!(drive_paths(&app).len(), 2);
    assert_eq!(here(&app), base.join("a"));
}

#[test]
fn a_symlinked_path_is_no_second_copy() {
    let (_t, base, mut app) = sample();
    std::os::unix::fs::symlink(base.join("a/x"), base.join("link")).unwrap();
    log_path(&mut app, base.join("link").to_str().unwrap());
    assert_eq!(drive_paths(&app), vec![base.join("a")]);
    assert_eq!(here(&app), base.join("a/x"));
}

#[test]
fn l_around_drives_makes_one_drive_keeping_tags() {
    let (_t, base, mut app) = sample();
    log_path(&mut app, base.join("b").to_str().unwrap());
    press(&mut app, "Down Enter t Esc");
    let y = dir_at(&app, &base.join("b/y"));
    assert!(app.tree().is_logged(y));
    log_path(&mut app, base.to_str().unwrap());
    assert_eq!(drive_paths(&app), vec![base.clone()]);
    let t = app.tree();
    assert_eq!(t.find_dir(&base.join("b/y")), Some(y));
    assert!(t.is_tagged(&t.files(y)[0]));
    assert!(t.is_logged(dir_at(&app, &base.join("a/x"))));
}

#[test]
fn angle_keys_cycle_through_the_drives_and_each_keeps_its_place() {
    let (_t, base, mut app) = sample();
    // One drive: nothing happens.
    assert!(press(&mut app, ">").is_empty());
    press(&mut app, "Down");
    assert_eq!(here(&app), base.join("a/x"));
    log_path(&mut app, base.join("b").to_str().unwrap());
    log_path(&mut app, base.join("c").to_str().unwrap());
    press(&mut app, "<");
    assert_eq!(here(&app), base.join("b"));
    press(&mut app, "<");
    assert_eq!(here(&app), base.join("a/x"), "back where it was");
    press(&mut app, "<");
    assert_eq!(here(&app), base.join("c"), "wraps around");
    press(&mut app, ".");
    assert_eq!(here(&app), base.join("a/x"));
    press(&mut app, ",");
    assert_eq!(here(&app), base.join("c"));
    press(&mut app, ">");
    assert_eq!(app.tree().path(app.tree().root()), base.join("a"));
}

#[test]
fn showall_covers_the_current_drive_and_global_all_of_them() {
    let (_t, base, mut app) = sample();
    log_path(&mut app, base.join("b").to_str().unwrap());
    press(&mut app, "*");
    let y = dir_at(&app, &base.join("b/y"));
    app.install_log(y, {
        let mut s = Tree::with_mounts(base.join("b/y"), Mounts::fixed(Vec::new()));
        let r = s.root();
        log_dir(
            &mut s,
            r,
            true,
            &LogOptions::default(),
            &CancelToken::default(),
            &mut |_| {},
        )
        .unwrap();
        s
    });
    press(&mut app, "s");
    assert_eq!(listed(&app), vec!["3"]);
    press(&mut app, "Esc g");
    assert_eq!(listed(&app), vec!["1", "2", "3"]);
    // In a file window the other drive's list comes with < >.
    press(&mut app, "Esc s >");
    assert_eq!(app.window(), &Window::File(WindowKind::Showall));
    assert_eq!(listed(&app), vec!["1", "2"]);
}

#[test]
fn alt_r_releases_the_current_drive_and_asks_if_files_are_tagged() {
    let (_t, base, mut app) = sample();
    assert_eq!(
        press(&mut app, "A-r"),
        vec![Effect::Beep],
        "the last drive stays"
    );
    log_path(&mut app, base.join("b").to_str().unwrap());
    log_path(&mut app, base.join("c").to_str().unwrap());
    press(&mut app, "<");
    // b, untagged: released at once; the next drive becomes current.
    press(&mut app, "A-r");
    assert_eq!(drive_paths(&app), vec![base.join("a"), base.join("c")]);
    assert_eq!(here(&app), base.join("c"));
    press(&mut app, "Enter t Esc");
    press(&mut app, "A-r");
    assert!(matches!(
        app.prompt().map(|p| p.kind),
        Some(PromptKind::ReleaseDrive { unmount: false })
    ));
    press(&mut app, "n");
    assert_eq!(drive_paths(&app).len(), 2);
    press(&mut app, "A-r y");
    assert_eq!(drive_paths(&app), vec![base.join("a")]);
    assert_eq!(here(&app), base.join("a"));
}

#[test]
fn split_sides_show_different_drives_and_survive_a_release() {
    let (_t, base, mut app) = sample();
    log_path(&mut app, base.join("b").to_str().unwrap());
    press(&mut app, "F8 Tab <");
    assert_eq!(here(&app), base.join("a"));
    let other = app.inactive_pane().unwrap().dir;
    assert_eq!(app.tree().path(other), base.join("b"));
    // Tab makes the other side's drive current.
    press(&mut app, "Tab");
    assert_eq!(app.tree().path(app.tree().root()), base.join("b"));
    press(&mut app, "Tab");
    assert_eq!(app.tree().path(app.tree().root()), base.join("a"));
    // The left side shows b; release b from the right side.
    press(&mut app, "> A-r");
    assert_eq!(drive_paths(&app), vec![base.join("a")]);
    let t = app.tree();
    let other = app.inactive_pane().unwrap().dir;
    assert!(t.is_attached(other));
    assert_eq!(t.drive_of(other), Some(t.root()));
    press(&mut app, "Tab");
    assert_eq!(here(&app), base.join("a"));
}

#[test]
fn treespec_into_another_drive_switches_to_it() {
    let (_t, base, mut app) = sample();
    log_path(&mut app, base.join("b").to_str().unwrap());
    press(&mut app, "<");
    press(&mut app, "\\");
    // Back to the common parent: that would take in the other drive, so
    // the highlight stays on this one.
    press(&mut app, "Backspace Backspace");
    assert_eq!(drive_paths(&app).len(), 2);
    assert_eq!(here(&app), base.join("a"));
    press(&mut app, "b / y Enter");
    assert_eq!(here(&app), base.join("b/y"));
    assert_eq!(app.tree().path(app.tree().root()), base.join("b"));
    assert_eq!(drive_paths(&app).len(), 2);
    // A directory above both: the root is raised over the other drive,
    // which becomes part of it.
    let y = app.pane().dir;
    press(
        &mut app,
        "\\ Backspace Backspace Backspace Backspace c Enter",
    );
    assert_eq!(here(&app), base.join("c"));
    assert_eq!(drive_paths(&app), vec![base.clone()]);
    assert_eq!(app.tree().find_dir(&base.join("b/y")), Some(y));
}

#[test]
fn browse_switches_drives_with_the_angle_keys() {
    let (_t, base, mut app) = sample();
    log_path(&mut app, base.join("b").to_str().unwrap());
    press(&mut app, "<");
    press(&mut app, "\\ F2");
    let b = app.browse().expect("browse");
    assert_eq!(app.tree().path(b.dir), base.join("a"));
    press(&mut app, ">");
    assert_eq!(app.tree().path(app.browse().unwrap().dir), base.join("b"));
    assert!(app.browse_rows().contains(&dir_at(&app, &base.join("b/y"))));
    press(&mut app, "<");
    assert_eq!(app.tree().path(app.browse().unwrap().dir), base.join("a"));
}

/// A tree of base/r with base/r/m listed as mounted.
fn mounted() -> (tempfile::TempDir, PathBuf, App) {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    make(&base, &["r/m/in/1", "r/m/2", "r/k/3", "r/k/sub/4"]);
    let mounts = Mounts::fixed(vec![base.join("r/m")]);
    let mut tree = Tree::with_mounts(base.join("r"), mounts);
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    (t, base, App::new(tree))
}

#[test]
fn plus_or_enter_on_a_mount_point_logs_it_as_a_drive() {
    for k in ["+", "Enter", "*"] {
        let (_t, base, mut app) = mounted();
        press(&mut app, "End");
        assert_eq!(here(&app), base.join("r/m"));
        assert!(app.tree().is_door(app.pane().dir));
        let fx = press(&mut app, k);
        run_logs(&mut app, &fx);
        assert_eq!(
            drive_paths(&app),
            vec![base.join("r"), base.join("r/m")],
            "{k}"
        );
        assert_eq!(here(&app), base.join("r/m"));
        assert_eq!(app.window(), &Window::Dir);
        assert!(app.tree().is_logged(app.pane().dir));
        // Again from the other drive: it only switches.
        press(&mut app, "<");
        assert_eq!(here(&app), base.join("r/m"), "where it was");
        press(&mut app, k);
        assert_eq!(drive_paths(&app).len(), 2);
        assert_eq!(app.tree().path(app.tree().root()), base.join("r/m"));
    }
}

#[test]
fn l_inside_a_mounted_area_uses_its_own_drive() {
    let (_t, base, mut app) = mounted();
    log_path(&mut app, base.join("r/m/in").to_str().unwrap());
    assert_eq!(drive_paths(&app), vec![base.join("r"), base.join("r/m/in")]);
    log_path(&mut app, base.join("r/m").to_str().unwrap());
    assert_eq!(drive_paths(&app), vec![base.join("r"), base.join("r/m")]);
    // Global does not list the mounted files twice.
    press(&mut app, "g");
    assert_eq!(listed(&app), vec!["1", "2", "3", "4"]);
}

#[test]
fn mount_points_are_never_renamed_deleted_pruned_or_grafted() {
    let (_t, base, mut app) = mounted();
    press(&mut app, "End");
    assert_eq!(here(&app), base.join("r/m"));
    for k in ["r", "d", "A-p", "A-g"] {
        assert_eq!(press(&mut app, k), vec![Effect::Beep], "{k}");
        assert!(app.prompt().is_none());
        assert!(app.message().unwrap().contains("mount point"), "{k}");
    }
    assert!(base.join("r/m/2").exists());
}

#[test]
fn a_branch_holding_a_mount_point_is_not_pruned_or_grafted() {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    make(&base, &["r/p/m/1", "r/p/2", "r/q/"]);
    let mounts = Mounts::fixed(vec![base.join("r/p/m")]);
    let mut tree = Tree::with_mounts(base.join("r"), mounts);
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    let mut app = App::new(tree);
    press(&mut app, "Down");
    assert_eq!(here(&app), base.join("r/p"));
    assert_eq!(press(&mut app, "A-p"), vec![Effect::Beep]);
    assert!(app.message().unwrap().contains("mount point"));
    assert_eq!(press(&mut app, "A-g"), vec![Effect::Beep]);
    assert!(base.join("r/p/2").exists() && base.join("r/p/m/1").exists());
}

#[test]
fn a_mount_appearing_later_is_honoured_before_a_prune() {
    use std::sync::{Arc, Mutex};
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    make(&base, &["r/p/m/1", "r/p/2"]);
    let list = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let l2 = list.clone();
    let mounts = Mounts::from_source(Arc::new(move || l2.lock().unwrap().clone()));
    let mut tree = Tree::with_mounts(base.join("r"), mounts);
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    let mut app = App::new(tree);
    press(&mut app, "Down");
    list.lock().unwrap().push(base.join("r/p/m"));
    assert_eq!(press(&mut app, "A-p"), vec![Effect::Beep]);
    // Also when it appears after the question.
    list.lock().unwrap().clear();
    press(&mut app, "A-p");
    assert!(matches!(
        app.prompt().map(|p| p.kind),
        Some(PromptKind::Prune { .. })
    ));
    set_line(&mut app, "prune");
    list.lock().unwrap().push(base.join("r/p/m"));
    let report = act(&mut app, "Enter");
    assert!(base.join("r/p/2").exists() && base.join("r/p/m/1").exists());
    assert!(report.is_none_or(|r| r.done == 0));
}

// -- another filesystem mounted at the same place ------------------------------

type Ids = std::sync::Arc<std::sync::Mutex<Vec<(PathBuf, String)>>>;

/// base/r/{k/1, m/IMG_0001.JPG} with a mount (id "50 0:60") at r/m; the
/// App shows the drive `start` (r or r/m), logged whole.
fn swap_sample(start: &str) -> (tempfile::TempDir, PathBuf, Ids, App) {
    use std::sync::{Arc, Mutex};
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    make(&base, &["r/k/1", "r/m/IMG_0001.JPG"]);
    let ids: Ids = Arc::new(Mutex::new(vec![
        (PathBuf::from("/"), "1 8:1".to_string()),
        (base.join("r/m"), "50 0:60".to_string()),
    ]));
    let l2 = ids.clone();
    let mounts = Mounts::identified(Arc::new(move || l2.lock().unwrap().clone()));
    let mut tree = Tree::with_mounts(base.join(start), mounts);
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    (t, base, ids, App::new(tree))
}

fn tagged(app: &App) -> usize {
    let t = app.tree();
    t.drives().iter().map(|&d| t.drive_tagged(d)).sum()
}

fn swap(ids: &Ids, at: usize) {
    ids.lock().unwrap()[at].1 = "51 0:61".into();
}

#[test]
fn delete_confirmed_after_another_filesystem_was_mounted_deletes_nothing() {
    let (_t, base, ids, mut app) = swap_sample("r/m");
    press(&mut app, "Enter t");
    assert_eq!(tagged(&app), 1);
    press(&mut app, "C-d F4");
    assert!(matches!(
        app.prompt().map(|p| p.kind),
        Some(PromptKind::DeleteConfirm)
    ));
    // Something else is mounted at r/m now, with a file of the same name.
    swap(&ids, 1);
    let report = act(&mut app, "y").expect("the request runs");
    assert_eq!(report.done, 0);
    assert!(report.failed[0].1.to_string().contains("mount"));
    assert!(base.join("r/m/IMG_0001.JPG").exists());
    // What was read there is gone with its tag.
    assert_eq!(tagged(&app), 0);
}

#[test]
fn a_mount_swapped_between_the_question_and_the_work_stops_the_work() {
    let (_t, base, ids, mut app) = swap_sample("r/m");
    press(&mut app, "Enter t C-d F4");
    let fx = press(&mut app, "y");
    assert!(fx.iter().any(|e| matches!(e, Effect::StartOp(_))));
    swap(&ids, 1);
    let report = run_effects(&mut app, fx).expect("the request runs");
    assert_eq!(report.done, 0);
    assert!(base.join("r/m/IMG_0001.JPG").exists());
}

#[test]
fn a_swapped_mount_releases_the_drive_shown_and_says_so() {
    let (_t, base, ids, mut app) = swap_sample("r");
    // r/m as a drive of its own, with a tagged file, and current.
    let fx = log_path(&mut app, base.join("r/m").to_str().unwrap());
    run_logs(&mut app, &fx);
    press(&mut app, "Enter t");
    press(&mut app, "Esc");
    assert_eq!(drive_paths(&app), vec![base.join("r"), base.join("r/m")]);
    swap(&ids, 1);
    press(&mut app, "F3");
    assert_eq!(drive_paths(&app), vec![base.join("r")]);
    assert_eq!(here(&app), base.join("r"));
    let msg = app.message().unwrap();
    assert!(
        msg.contains("r/m") && msg.contains("1 tagged file"),
        "{msg}"
    );
}

#[test]
fn a_swapped_mount_under_the_last_drive_reads_it_again_untagged() {
    let (_t, base, ids, mut app) = swap_sample("r/m");
    press(&mut app, "Enter t Esc");
    swap(&ids, 1);
    press(&mut app, "F3");
    assert_eq!(drive_paths(&app), vec![base.join("r/m")]);
    let t = app.tree();
    let top = t.root();
    assert!(t.is_logged(top));
    assert_eq!(t.files(top).len(), 1);
    assert_eq!(tagged(&app), 0);
    assert!(app.message().unwrap().contains("untagged"));
}

#[test]
fn treespec_leaves_a_mounted_area_for_the_drive_of_the_other_area() {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    make(&base, &["home/u/1", "etc/x/2"]);
    // base/home is mounted: the root cannot be raised over it.
    let mounts = Mounts::fixed(vec![base.join("home")]);
    let mut tree = Tree::with_mounts(base.join("home"), mounts);
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    let mut app = App::new(tree);
    press(&mut app, "\\");
    press(
        &mut app,
        "Backspace Backspace Backspace Backspace Backspace e t c / x Enter",
    );
    assert_eq!(here(&app), base.join("etc/x"));
    assert_eq!(drive_paths(&app), vec![base.join("home"), base.clone()]);
    assert_eq!(app.tree().path(app.tree().root()), base);
    // The other area's drive shows the mount point as a door.
    let home = dir_at(&app, &base.join("home"));
    assert!(app.tree().is_door(home));
    // And back: Treespec into the first area switches to its drive.
    press(
        &mut app,
        "\\ Backspace Backspace Backspace Backspace Backspace Backspace h o m e / u Enter",
    );
    assert_eq!(here(&app), base.join("home/u"));
    assert_eq!(app.tree().path(app.tree().root()), base.join("home"));
}

#[test]
fn the_common_listing_shows_other_drives_with_their_full_path() {
    let (_t, base, mut app) = sample();
    log_path(&mut app, base.join("b").to_str().unwrap());
    press(&mut app, "<");
    let all = common::listed(&app);
    assert!(all.contains(&"x/".to_string()), "{all:?}");
    let b = base.join("b");
    assert!(all.contains(&format!("{}/", b.display())), "{all:?}");
    assert!(all.contains(&format!("{}/y+/", b.display())), "{all:?}");
}

// -- second review: logs across mount changes, unrelated changes -------------

/// The swap sample on drive r, and a log of r/m (the door's content is
/// read here as if the log had started before the mount at r/m was known).
fn log_of(app: &App, path: &Path) -> Tree {
    let mut sub = Tree::with_mounts(path.to_path_buf(), app.tree().mounts().clone());
    let top = sub.root();
    log_dir(
        &mut sub,
        top,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    sub
}

#[test]
fn a_log_that_ran_while_its_mount_changed_is_discarded() {
    for reload_before in [true, false] {
        let (_t, base, ids, mut app) = swap_sample("r/m");
        fs::write(base.join("r/m/a_only"), b"a").unwrap();
        let top = app.tree().root();
        // The log reads A.
        let sub = log_of(&app, &base.join("r/m"));
        // B is mounted there now (other files on disk).
        fs::remove_file(base.join("r/m/a_only")).unwrap();
        fs::write(base.join("r/m/b_only"), b"b").unwrap();
        swap(&ids, 1);
        if reload_before {
            press(&mut app, "F3");
        }
        app.install_log(top, sub);
        let t = app.tree();
        let names: Vec<_> = t.files(top).iter().map(|f| f.name.clone()).collect();
        assert!(
            !names.iter().any(|n| n == "a_only"),
            "A's listing must not come back: {names:?}"
        );
        assert!(app.message().unwrap().contains("discarded"));
    }
}

#[test]
fn a_one_level_log_of_a_new_drive_is_discarded_after_a_mount_change_too() {
    let (_t, base, ids, mut app) = swap_sample("r");
    fs::write(base.join("r/m/a_only"), b"a").unwrap();
    let fx = log_path(&mut app, base.join("r/m").to_str().unwrap());
    let _ = fx;
    let m = app.tree().root();
    let sub = log_of(&app, &base.join("r/m"));
    fs::remove_file(base.join("r/m/a_only")).unwrap();
    swap(&ids, 1);
    press(&mut app, "F3");
    app.install_level(m, sub);
    let t = app.tree();
    assert!(t
        .drives()
        .iter()
        .all(|&d| t.files(d).iter().all(|f| f.name != "a_only")));
}

#[test]
fn an_unrelated_mount_change_keeps_a_make_directory_prompt() {
    let (_t, base, ids, mut app) = swap_sample("r");
    press(&mut app, "m");
    set_line(&mut app, "new");
    ids.lock()
        .unwrap()
        .push((PathBuf::from("/elsewhere"), "90 0:99".into()));
    act(&mut app, "Enter");
    assert!(base.join("r/new").is_dir(), "{:?}", app.message());
}

#[test]
fn an_unrelated_mount_change_keeps_a_delete_question() {
    let (_t, base, ids, mut app) = swap_sample("r");
    go(&mut app, "k");
    press(&mut app, "Enter t C-d F4");
    // Seen only when the job runs: it does not concern r/k.
    ids.lock()
        .unwrap()
        .push((PathBuf::from("/elsewhere"), "90 0:99".into()));
    let report = act(&mut app, "y").expect("the request runs");
    assert_eq!(report.done, 1, "{:?}", app.message());
    assert!(!base.join("r/k/1").exists());
}

#[test]
fn a_mount_change_while_treespec_is_open_keeps_the_prompt() {
    use std::sync::{Arc, Mutex};
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    make(&base, &["home/u/1", "etc/x/2"]);
    let ids: Ids = Arc::new(Mutex::new(vec![(base.join("home"), "60 0:70".into())]));
    let l2 = ids.clone();
    let mounts = Mounts::identified(Arc::new(move || l2.lock().unwrap().clone()));
    let mut tree = Tree::with_mounts(base.join("home"), mounts);
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    let mut app = App::new(tree);
    press(&mut app, "\\");
    ids.lock()
        .unwrap()
        .push((PathBuf::from("/elsewhere"), "90 0:99".into()));
    press(
        &mut app,
        "Backspace Backspace Backspace Backspace Backspace e t c / x",
    );
    assert!(app.prompt().is_some(), "Treespec is still open");
    press(&mut app, "Enter");
    assert_eq!(here(&app), base.join("etc/x"));
    assert_eq!(tagged(&app), 0, "no keystroke ran as a command");
}

/// L in the Browse Window on a mount point: its own drive, browsed at
/// once; elsewhere it says what it does.
#[test]
fn l_in_browse_enters_a_mount_point_as_a_drive() {
    let (_t, base, mut app) = mounted();
    press(&mut app, "l F2");
    assert!(app.browse().is_some());
    press(&mut app, "End");
    let b = app.browse().unwrap().dir;
    assert_eq!(app.tree().path(b), base.join("r/m"));
    let fx = press(&mut app, "l");
    run_logs(&mut app, &fx);
    assert_eq!(drive_paths(&app), vec![base.join("r"), base.join("r/m")]);
    let b = app.browse().expect("still open").dir;
    assert_eq!(app.tree().path(b), base.join("r/m"));
    assert!(app.tree().is_logged(b));
    let rows = app.browse_rows();
    assert!(rows
        .iter()
        .any(|&d| app.tree().path(d) == base.join("r/m/in")));
    // On a plain directory: a message, nothing logged.
    press(&mut app, "<");
    press(&mut app, "Home");
    press(&mut app, "l");
    assert!(app.message().unwrap().contains("mount point"));
    assert_eq!(drive_paths(&app).len(), 2);
}
