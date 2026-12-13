// SPDX-License-Identifier: GPL-3.0-or-later

//! The L list of volumes and shares, mounting and unmounting through the
//! front end, and network drives. Nothing is mounted: the "GVfs mount" is a
//! temporary directory declared as one in an injected mount list, and the
//! volume service is played by the test (effects in, results out).

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::*;
use tzw_core::app::{App, Effect, LogEntryKind, PromptKind};
use tzw_core::mounts::{with_shares, Mounts};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_core::volumes::{MountRequest, UnmountError, Volume, VolumeKind};

type Shares = Arc<Mutex<Vec<(PathBuf, u64)>>>;

struct World {
    _t: tempfile::TempDir,
    base: PathBuf,
    gvfs: PathBuf,
    share: PathBuf,
    shares: Shares,
    app: App,
}

/// base/a/{x/1, 2}, base/stick/s, base/gvfs/smb-share:server=srv,share=data/{d/1, f};
/// base/gvfs is the GVfs mount, the share is mounted (number 1).
fn world() -> World {
    let t = tempfile::Builder::new().prefix("tzw").tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    let gvfs = base.join("gvfs");
    let share = gvfs.join("smb-share:server=srv,share=data");
    make(&base, &["a/x/1", "a/2", "stick/s"]);
    make(&share, &["d/1", "f"]);
    let shares: Shares = Arc::new(Mutex::new(vec![(share.clone(), 1)]));
    let s2 = shares.clone();
    let g2 = gvfs.clone();
    let mounts = Mounts::identified(Arc::new(move || {
        let base = vec![(g2.clone(), "50 0:60 / fuse.gvfsd-fuse".to_string())];
        with_shares(base, &s2.lock().unwrap())
    }));
    let mut tree = Tree::with_mounts(base.join("a"), mounts);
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
    let app = App::new(tree);
    World {
        _t: t,
        base,
        gvfs,
        share,
        shares,
        app,
    }
}

fn volumes(w: &World) -> Vec<Volume> {
    vec![
        Volume {
            name: "Stick".into(),
            kind: VolumeKind::Device,
            path: Some(w.base.join("stick")),
            address: None,
            id: "v1".into(),
            can_unmount: true,
            removable: true,
        },
        Volume {
            name: "Backup disk".into(),
            kind: VolumeKind::Device,
            path: None,
            address: None,
            id: "v2".into(),
            can_unmount: false,
            removable: true,
        },
        Volume {
            name: "data on srv".into(),
            kind: VolumeKind::Share,
            path: Some(w.share.clone()),
            address: Some("smb://srv/data".into()),
            id: "m3".into(),
            can_unmount: true,
            removable: false,
        },
    ]
}

/// Carries out the one-level logs among `fx` and the queued ones, as the
/// session does in the background.
fn run_logs(app: &mut App, fx: &[Effect]) {
    let mut todo: Vec<_> = fx
        .iter()
        .filter_map(|e| match e {
            Effect::LogDrive(d) => Some(*d),
            _ => None,
        })
        .collect();
    todo.extend(app.take_queued_logs());
    for d in todo {
        let mut sub = Tree::with_mounts(app.tree().path(d), app.tree().mounts().clone());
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
        app.install_level(d, sub);
    }
}

fn kinds_and_labels(app: &App) -> Vec<(LogEntryKind, String)> {
    app.log_list()
        .expect("the list is open")
        .entries
        .iter()
        .map(|e| (e.kind, e.label.clone()))
        .collect()
}

fn here(app: &App) -> PathBuf {
    app.tree().path(app.pane().dir)
}

fn drive_paths(app: &App) -> Vec<PathBuf> {
    let t = app.tree();
    t.drives().iter().map(|&d| t.path(d)).collect()
}

fn open_l(w: &mut World) {
    let fx = press(&mut w.app, "l");
    assert!(fx.contains(&Effect::ListVolumes), "{fx:?}");
    let v = volumes(w);
    w.app.set_volumes(v);
}

#[test]
fn l_lists_drives_volumes_shares_and_recent_entries() {
    let mut w = world();
    w.app.histories_mut().log.push("smb://old/thing");
    w.app
        .histories_mut()
        .log
        .push(w.base.join("a").to_str().unwrap());
    open_l(&mut w);
    let a = w.base.join("a").display().to_string();
    assert_eq!(
        kinds_and_labels(&w.app),
        vec![
            (LogEntryKind::Drive, a.clone()),
            (LogEntryKind::Volume, "Stick".into()),
            (LogEntryKind::Mountable, "Backup disk".into()),
            (LogEntryKind::Share, "smb://srv/data".into()),
            // The path of the logged drive is not offered twice.
            (LogEntryKind::Recent, "smb://old/thing".into()),
        ]
    );
    assert_eq!(w.app.log_list().unwrap().selected, None);
}

#[test]
fn up_and_down_select_and_enter_logs_the_selection() {
    let mut w = world();
    open_l(&mut w);
    // Up from the line goes to the entry next to it, the last one.
    press(&mut w.app, "Up Up Up");
    let sel = w.app.log_list().unwrap().selected;
    assert_eq!(sel, Some(1), "Stick");
    assert_eq!(
        w.app.input().unwrap().1.text,
        w.base.join("stick").display().to_string()
    );
    let fx = press(&mut w.app, "Enter");
    run_logs(&mut w.app, &fx);
    assert!(w.app.prompt().is_none());
    assert_eq!(here(&w.app), w.base.join("stick"));
    assert_eq!(drive_paths(&w.app).len(), 2);
}

#[test]
fn typing_leaves_the_list_and_down_returns_to_the_line() {
    let mut w = world();
    open_l(&mut w);
    press(&mut w.app, "Up");
    assert!(w.app.log_list().unwrap().selected.is_some());
    press(&mut w.app, "Down");
    assert_eq!(w.app.log_list().unwrap().selected, None);
    press(&mut w.app, "Up x");
    assert_eq!(w.app.log_list().unwrap().selected, None);
}

#[test]
fn a_volume_that_is_not_mounted_is_mounted_then_logged() {
    let mut w = world();
    open_l(&mut w);
    press(&mut w.app, "Up Up Up Up Up");
    assert_eq!(
        w.app.log_list().unwrap().selected,
        Some(0),
        "stops at the top"
    );
    press(&mut w.app, "Down Down");
    assert_eq!(w.app.log_list().unwrap().selected, Some(2));
    let fx = press(&mut w.app, "Enter");
    assert!(
        fx.contains(&Effect::Mount(MountRequest::Volume {
            id: "v2".into(),
            name: "Backup disk".into()
        })),
        "{fx:?}"
    );
    assert_eq!(w.app.mount_pending(), Some("Backup disk"));
    // Where the system mounted it.
    let fx = w.app.mount_finished(Ok(w.base.join("stick")));
    run_logs(&mut w.app, &fx);
    assert_eq!(w.app.mount_pending(), None);
    assert_eq!(here(&w.app), w.base.join("stick"));
}

#[test]
fn an_address_is_mounted_and_its_password_is_kept_nowhere() {
    let mut w = world();
    open_l(&mut w);
    set_line(&mut w.app, "smb://bob:secret@srv2/data/sub");
    let fx = press(&mut w.app, "Enter");
    let req = fx
        .iter()
        .find_map(|e| match e {
            Effect::Mount(MountRequest::Address(a)) => Some(a.clone()),
            _ => None,
        })
        .expect("a mount");
    assert_eq!(req.password(), Some("secret"));
    assert_eq!(req.shown(), "smb://bob@srv2/data/sub");
    let hist = w.app.histories().log.entries().to_vec();
    assert_eq!(hist.last().unwrap(), "smb://bob@srv2/data/sub");
    assert!(hist.iter().all(|h| !h.contains("secret")));
    let msg = w.app.message().unwrap_or_default().to_string();
    assert!(msg.contains("smb://bob@srv2/data/sub") && !msg.contains("secret"));
    assert!(!format!("{fx:?}").contains("secret"));
    // A second mount waits for the first.
    press(&mut w.app, "l");
    set_line(&mut w.app, "sftp://h/x");
    let fx = press(&mut w.app, "Enter");
    assert!(!fx.iter().any(|e| matches!(e, Effect::Mount(_))));
    w.app.mount_finished(Err("Permission denied".into()));
    let msg = w.app.message().unwrap().to_string();
    assert!(msg.contains("Permission denied") && msg.contains("smb://bob@srv2/data/sub"));
    assert!(!msg.contains("secret"));
    assert_eq!(drive_paths(&w.app).len(), 1);
}

#[test]
fn an_address_inside_a_mounted_share_needs_no_mount() {
    let mut w = world();
    open_l(&mut w);
    set_line(&mut w.app, "smb://SRV/data/d");
    let fx = press(&mut w.app, "Enter");
    assert!(!fx.iter().any(|e| matches!(e, Effect::Mount(_))), "{fx:?}");
    run_logs(&mut w.app, &fx);
    assert_eq!(here(&w.app), w.share.join("d"));
    let t = w.app.tree();
    let names: Vec<String> = (w.app.visible_files().iter())
        .map(|r| t.files(r.dir)[r.idx].name.to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["1".to_string()]);
}

#[test]
fn a_mounted_address_is_logged_where_the_system_put_it() {
    let mut w = world();
    press(&mut w.app, "l");
    set_line(&mut w.app, "smb://srv/data");
    // No volume list yet: the address is mounted (GIO says where).
    let fx = press(&mut w.app, "Enter");
    assert!(fx.iter().any(|e| matches!(e, Effect::Mount(_))));
    let fx = w.app.mount_finished(Ok(w.share.clone()));
    run_logs(&mut w.app, &fx);
    assert_eq!(here(&w.app), w.share);
    assert!(w.app.tree().is_logged(w.app.pane().dir));
}

#[test]
fn a_share_is_read_one_level_and_plus_reads_in_the_background() {
    let mut w = world();
    let share = w.share.clone();
    open_l(&mut w);
    set_line(&mut w.app, share.to_str().unwrap());
    let fx = press(&mut w.app, "Enter");
    run_logs(&mut w.app, &fx);
    assert_eq!(here(&w.app), share);
    let d = w.app.tree().find_dir(&share.join("d")).unwrap();
    assert!(!w.app.tree().is_logged(d), "one level");
    press(&mut w.app, "Down");
    assert_eq!(w.app.pane().dir, d);
    press(&mut w.app, "+");
    assert!(!w.app.tree().is_logged(d), "not read on the spot");
    let queued = w.app.take_queued_logs();
    assert_eq!(queued, vec![d]);
}

#[test]
fn alt_r_on_a_share_asks_whether_to_unmount() {
    let mut w = world();
    open_l(&mut w);
    set_line(&mut w.app, w.share.to_str().unwrap());
    let fx = press(&mut w.app, "Enter");
    run_logs(&mut w.app, &fx);
    // N releases only.
    press(&mut w.app, "A-r");
    let p = w.app.prompt().expect("asks");
    assert_eq!(p.kind, PromptKind::ReleaseDrive { unmount: true });
    assert!(p.label().contains("smb://srv/data"), "{}", p.label());
    let fx = press(&mut w.app, "n");
    assert!(!fx.iter().any(|e| matches!(e, Effect::Unmount { .. })));
    assert_eq!(drive_paths(&w.app).len(), 1);

    // Esc does nothing; Y releases and unmounts.
    press(&mut w.app, "l");
    set_line(&mut w.app, w.share.to_str().unwrap());
    let fx = press(&mut w.app, "Enter");
    run_logs(&mut w.app, &fx);
    press(&mut w.app, "A-r Esc");
    assert_eq!(drive_paths(&w.app).len(), 2);
    let fx = press(&mut w.app, "A-r y");
    assert!(
        fx.contains(&Effect::Unmount {
            path: w.share.clone(),
            name: "smb://srv/data".into()
        }),
        "{fx:?}"
    );
    assert_eq!(drive_paths(&w.app), vec![w.base.join("a")]);
    // The system says it is busy.
    w.app
        .unmount_finished("smb://srv/data", Err(UnmountError::Busy));
    assert!(w.app.message().unwrap().contains("busy"));
}

#[test]
fn alt_r_on_a_removable_disk_asks_and_on_a_plain_one_does_not() {
    let mut w = world();
    w.app.set_volumes(volumes(&w));
    press(&mut w.app, "l");
    set_line(&mut w.app, w.base.join("stick").to_str().unwrap());
    let fx = press(&mut w.app, "Enter");
    run_logs(&mut w.app, &fx);
    press(&mut w.app, "A-r");
    assert_eq!(
        w.app.prompt().map(|p| p.kind),
        Some(PromptKind::ReleaseDrive { unmount: true })
    );
    let fx = press(&mut w.app, "y");
    assert!(fx.contains(&Effect::Unmount {
        path: w.base.join("stick"),
        name: "Stick".into()
    }));
    // A plain directory: released at once (no tags).
    fs::create_dir(w.base.join("plain")).unwrap();
    press(&mut w.app, "l");
    set_line(&mut w.app, w.base.join("plain").to_str().unwrap());
    let fx = press(&mut w.app, "Enter");
    run_logs(&mut w.app, &fx);
    let fx = press(&mut w.app, "A-r");
    assert!(w.app.prompt().is_none());
    assert!(!fx.iter().any(|e| matches!(e, Effect::Unmount { .. })));
}

#[test]
fn a_share_that_goes_or_comes_back_drops_what_was_read() {
    let mut w = world();
    press(&mut w.app, "l");
    set_line(&mut w.app, w.share.to_str().unwrap());
    let fx = press(&mut w.app, "Enter");
    run_logs(&mut w.app, &fx);
    assert_eq!(drive_paths(&w.app).len(), 2);
    // Mounted again by another program: another mount, same directory.
    w.shares.lock().unwrap()[0].1 = 2;
    w.app.mounts_changed_elsewhere();
    assert_eq!(drive_paths(&w.app), vec![w.base.join("a")]);
    assert!(w.app.message().unwrap().contains(w.share.to_str().unwrap()));
    // Unmounted: a door in the GVfs directory is no longer known by name,
    // but stays a boundary.
    w.shares.lock().unwrap().clear();
    w.app.mounts_changed_elsewhere();
    assert!(w.app.tree().mounts().is_mount(&w.share));
    let _ = &w.gvfs;
}

#[test]
fn the_address_of_a_share_drive() {
    let w = world();
    let m = w.app.tree().mounts();
    assert_eq!(
        m.address_of(&w.share.join("d")),
        Some("smb://srv/data/d".to_string())
    );
    assert!(m.address_of(Path::new("/")).is_none());
}

#[test]
fn a_password_with_a_slash_is_kept_nowhere_and_a_mistyped_one_hidden() {
    let mut w = world();
    press(&mut w.app, "l");
    set_line(&mut w.app, "smb://bob:pa/ss@srv2/data");
    let fx = press(&mut w.app, "Enter");
    assert!(fx.iter().any(|e| matches!(e, Effect::Mount(_))));
    assert!(!format!("{fx:?}").contains("pa/ss"));
    let msg = w.app.message().unwrap_or_default().to_string();
    assert!(
        !msg.contains("pa/ss") && msg.contains("smb://bob@srv2/data"),
        "{msg}"
    );
    w.app.mount_finished(Err("no".into()));
    // One slash only: no address, a path that does not exist.
    press(&mut w.app, "l");
    set_line(&mut w.app, "smb:/bob:pa/ss@srv/x");
    press(&mut w.app, "Enter");
    let msg = w.app.message().unwrap_or_default().to_string();
    assert!(!msg.contains("pa/ss") && !msg.contains("bob:"), "{msg}");
    let hist = w.app.histories().log.entries().to_vec();
    assert!(hist.iter().all(|h| !h.contains("pa/ss")), "{hist:?}");
}

/// No directory anywhere in the tree is called `..`, `.` or `name`.
fn assert_no_dir_called(app: &App, name: &str) {
    let t = app.tree();
    for d in t.attached_dirs() {
        let n = t.dir_name(d);
        assert!(n != ".." && n != "." && n != name, "{:?}", t.path(d));
    }
}

fn log(w: &mut World, text: &str) {
    // The share is known, so its address needs no mount.
    let v = volumes(w);
    w.app.set_volumes(v);
    press(&mut w.app, "l");
    set_line(&mut w.app, text);
    let fx = press(&mut w.app, "Enter");
    run_logs(&mut w.app, &fx);
}

#[test]
fn dot_dot_on_a_share_makes_no_directory_called_dot_dot() {
    let mut w = world();
    log(&mut w, "smb://srv/data");
    let share = w.share.display().to_string();
    log(&mut w, &format!("{share}/d/../d"));
    assert_eq!(here(&w.app), w.share.join("d"));
    log(&mut w, "smb://srv/data/d/../d");
    assert_eq!(here(&w.app), w.share.join("d"));
    // The Treespec route, from one share into another.
    let other = w.gvfs.join("smb-share:server=srv,share=other");
    make(&other, &["x/1"]);
    w.shares.lock().unwrap().push((other.clone(), 2));
    press(&mut w.app, "\\");
    set_line(&mut w.app, &format!("{}/x/../x/", other.display()));
    let fx = press(&mut w.app, "Enter");
    run_logs(&mut w.app, &fx);
    assert_no_dir_called(&w.app, "..");
}

#[test]
fn a_link_on_a_share_does_not_become_a_second_directory() {
    let mut w = world();
    std::os::unix::fs::symlink("d", w.share.join("ln")).unwrap();
    log(&mut w, "smb://srv/data");
    log(&mut w, "smb://srv/data/ln");
    assert_no_dir_called(&w.app, "ln");
}

#[test]
fn alt_r_does_not_unmount_what_another_drive_lies_on() {
    let mut w = world();
    make(&w.share, &["e/2"]);
    let share = w.share.display().to_string();
    log(&mut w, &format!("{share}/d"));
    log(&mut w, &format!("{share}/e"));
    assert_eq!(drive_paths(&w.app).len(), 3);
    let v = volumes(&w);
    w.app.set_volumes(v);
    let fx = press(&mut w.app, "A-r");
    assert!(w.app.prompt().is_none(), "nothing to ask");
    assert!(!fx.iter().any(|e| matches!(e, Effect::Unmount { .. })));
    assert_eq!(drive_paths(&w.app).len(), 2);
    let msg = w.app.message().unwrap().to_string();
    assert!(msg.contains("stays mounted"), "{msg}");
}

#[test]
fn a_disk_entry_puts_its_path_into_the_history_not_its_name() {
    let mut w = world();
    open_l(&mut w);
    press(&mut w.app, "Up Up Up");
    let fx = press(&mut w.app, "Enter");
    run_logs(&mut w.app, &fx);
    let hist = w.app.histories().log.entries().to_vec();
    assert_eq!(
        hist.last().unwrap(),
        &w.base.join("stick").display().to_string()
    );
}

#[test]
fn what_was_typed_comes_back_after_looking_at_the_list() {
    let mut w = world();
    open_l(&mut w);
    set_line(&mut w.app, "smb://ty");
    press(&mut w.app, "Up Up Down Down");
    assert_eq!(w.app.log_list().unwrap().selected, None);
    assert_eq!(w.app.input().unwrap().1.text, "smb://ty");
}

/// The front end learns who the shares are after the tree was made: that
/// is no change.
#[test]
fn identities_learnt_at_startup_drop_nothing() {
    let mut w = world();
    let share = w.share.display().to_string();
    log(&mut w, &share);
    w.shares.lock().unwrap()[0].1 = 7;
    w.app.accept_mounts();
    w.app.mounts_changed_elsewhere();
    assert_eq!(drive_paths(&w.app).len(), 2);
}
