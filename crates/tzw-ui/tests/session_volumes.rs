// SPDX-License-Identifier: GPL-3.0-or-later

//! `Session` with a volume service: the L list, mounting, unmounting and
//! reading network directories in the background. The service is a fake;
//! the "GVfs mount" is a temporary directory declared as one.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tzw_core::app::{App, LogEntryKind};
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::mounts::{with_shares, Mounts};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_core::volumes::{
    MountRequest, UnmountError, Volume, VolumeEvent, VolumeKind, VolumeService,
};
use tzw_ui::session::{Logger, Session};

#[derive(Default)]
struct Calls {
    lists: usize,
    mounts: Vec<MountRequest>,
    cancelled: usize,
    unmounts: Vec<(PathBuf, String)>,
    /// What the service has to say at the next poll.
    events: Vec<VolumeEvent>,
    volumes: Vec<Volume>,
}

struct Fake(Rc<RefCell<Calls>>);

impl VolumeService for Fake {
    fn list(&mut self) {
        let mut c = self.0.borrow_mut();
        c.lists += 1;
        let v = c.volumes.clone();
        c.events.push(VolumeEvent::Listed(v));
    }
    fn mount(&mut self, req: MountRequest) {
        self.0.borrow_mut().mounts.push(req);
    }
    fn cancel_mount(&mut self) {
        self.0.borrow_mut().cancelled += 1;
    }
    fn unmount(&mut self, path: PathBuf, name: String) {
        self.0.borrow_mut().unmounts.push((path, name));
    }
    fn take_events(&mut self) -> Vec<VolumeEvent> {
        std::mem::take(&mut self.0.borrow_mut().events)
    }
}

struct World {
    _t: tempfile::TempDir,
    share: PathBuf,
    shares: Arc<Mutex<Vec<(PathBuf, u64)>>>,
    calls: Rc<RefCell<Calls>>,
    s: Session,
}

fn world() -> World {
    let t = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(t.path()).unwrap();
    let gvfs = base.join("gvfs");
    let share = gvfs.join("smb-share:server=srv,share=data");
    for p in ["a/x", "gvfs", "gvfs/smb-share:server=srv,share=data/d/e"] {
        fs::create_dir_all(base.join(p)).unwrap();
    }
    fs::write(share.join("f"), b"f").unwrap();
    fs::write(share.join("d/g"), b"g").unwrap();
    let shares = Arc::new(Mutex::new(vec![(share.clone(), 1)]));
    let s2 = shares.clone();
    let mounts = Mounts::identified(Arc::new(move || {
        let base = vec![(gvfs.clone(), "50 0:60 / fuse.gvfsd-fuse".to_string())];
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
    let calls = Rc::new(RefCell::new(Calls {
        volumes: vec![Volume {
            name: "data on srv".into(),
            kind: VolumeKind::Share,
            path: Some(share.clone()),
            address: Some("smb://srv/data".into()),
            id: "m1".into(),
            can_unmount: true,
            removable: false,
        }],
        ..Calls::default()
    }));
    let mut s = Session::new(App::new(tree));
    s.set_volume_service(Box::new(Fake(calls.clone())));
    World {
        _t: t,
        share,
        shares,
        calls,
        s,
    }
}

fn wait_idle(s: &mut Session) {
    let start = Instant::now();
    s.poll();
    while s.busy() {
        s.poll();
        assert!(start.elapsed() < Duration::from_secs(10), "job did not end");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn type_line(s: &mut Session, text: &str) {
    for c in text.chars() {
        s.handle_key(Key::char(c));
    }
}

fn enter(s: &mut Session) {
    s.handle_key(Key::plain(KeyCode::Enter));
}

fn here(s: &Session) -> PathBuf {
    s.app().tree().path(s.app().pane().dir)
}

fn message(s: &Session) -> String {
    s.app().message().unwrap_or_default().to_string()
}

#[test]
fn l_shows_what_the_service_lists() {
    let mut w = world();
    assert_eq!(w.calls.borrow().lists, 1, "listed at the start");
    w.s.poll();
    w.s.handle_key(Key::char('l'));
    assert_eq!(w.calls.borrow().lists, 2, "and again at L");
    w.s.poll();
    let list = w.s.app().log_list().expect("open");
    assert!(list
        .entries
        .iter()
        .any(|e| e.kind == LogEntryKind::Share && e.label == "smb://srv/data"));
}

#[test]
fn an_address_is_mounted_then_logged_in_the_background() {
    let mut w = world();
    w.s.handle_key(Key::char('l'));
    type_line(&mut w.s, "smb://bob:pw@srv/other");
    enter(&mut w.s);
    let req = w
        .calls
        .borrow()
        .mounts
        .last()
        .cloned()
        .expect("asked to mount");
    match &req {
        MountRequest::Address(a) => assert_eq!(a.password(), Some("pw")),
        other => panic!("{other:?}"),
    }
    assert!(!message(&w.s).contains("pw@"));
    assert!(!w.s.busy(), "the window is not blocked");
    // The service is done: it gives the local directory.
    let other = w.share.clone();
    w.calls
        .borrow_mut()
        .events
        .push(VolumeEvent::Mounted(Ok(other.clone())));
    w.s.poll();
    wait_idle(&mut w.s);
    assert_eq!(here(&w.s), other);
    let tree = w.s.app().tree();
    assert!(tree.is_logged(w.s.app().pane().dir));
    assert_eq!(tree.files(w.s.app().pane().dir).len(), 1);
}

#[test]
fn esc_cancels_a_running_mount_and_its_failure_is_reported() {
    let mut w = world();
    w.s.handle_key(Key::char('l'));
    type_line(&mut w.s, "sftp://h/x");
    enter(&mut w.s);
    w.s.handle_key(Key::plain(KeyCode::Esc));
    assert_eq!(w.calls.borrow().cancelled, 1);
    assert!(message(&w.s).contains("Cancelling"));
    w.calls
        .borrow_mut()
        .events
        .push(VolumeEvent::Mounted(Err("Operation was cancelled".into())));
    w.s.poll();
    assert!(message(&w.s).contains("cancelled"));
    assert_eq!(w.s.app().mount_pending(), None);
}

#[test]
fn a_network_directory_is_read_in_the_background() {
    let mut w = world();
    w.s.poll();
    w.s.handle_key(Key::char('l'));
    type_line(&mut w.s, "smb://srv/data");
    enter(&mut w.s);
    assert!(w.calls.borrow().mounts.is_empty(), "mounted already");
    wait_idle(&mut w.s);
    assert_eq!(here(&w.s), w.share);
    w.s.handle_key(Key::plain(KeyCode::Down));
    let d = w.s.app().pane().dir;
    assert_eq!(here(&w.s), w.share.join("d"));
    w.s.handle_key(Key::char('+'));
    assert!(w.s.busy(), "read by a job");
    wait_idle(&mut w.s);
    let tree = w.s.app().tree();
    assert!(tree.is_logged(d));
    assert_eq!(tree.files(d).len(), 1);
}

#[test]
fn alt_r_unmounts_through_the_service_and_reports_busy() {
    let mut w = world();
    w.s.poll();
    w.s.handle_key(Key::char('l'));
    type_line(&mut w.s, w.share.to_str().unwrap());
    enter(&mut w.s);
    wait_idle(&mut w.s);
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    w.s.handle_key(Key {
        code: KeyCode::Char('r'),
        mods: alt,
    });
    w.s.handle_key(Key::char('y'));
    assert_eq!(
        w.calls.borrow().unmounts,
        vec![(w.share.clone(), "smb://srv/data".to_string())]
    );
    w.calls.borrow_mut().events.push(VolumeEvent::Unmounted {
        name: "smb://srv/data".into(),
        result: Err(UnmountError::Busy),
    });
    w.s.poll();
    assert!(message(&w.s).contains("busy"), "{}", message(&w.s));
}

#[test]
fn a_change_the_service_reports_drops_a_vanished_share() {
    let mut w = world();
    w.s.handle_key(Key::char('l'));
    type_line(&mut w.s, w.share.to_str().unwrap());
    enter(&mut w.s);
    wait_idle(&mut w.s);
    assert_eq!(w.s.app().tree().drives().len(), 2);
    // Unmounted by another program.
    w.shares.lock().unwrap().clear();
    w.calls.borrow_mut().events.push(VolumeEvent::Changed);
    let lists = w.calls.borrow().lists;
    w.s.poll();
    assert_eq!(w.s.app().tree().drives().len(), 1);
    assert!(w.calls.borrow().lists > lists, "listed again");
}

#[test]
fn esc_abandons_a_read_hung_on_a_dead_share() {
    let mut w = world();
    w.s.poll();
    w.s.handle_key(Key::char('l'));
    type_line(&mut w.s, "smb://srv/data");
    enter(&mut w.s);
    wait_idle(&mut w.s);
    w.s.handle_key(Key::plain(KeyCode::Down));
    let d = w.s.app().pane().dir;
    // A read that never looks at the cancel token, like one in the kernel.
    let release = Arc::new(AtomicBool::new(false));
    let r2 = release.clone();
    let hung: Logger = Box::new(move |path, _, _| {
        while !r2.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Tree::new(path.to_path_buf())
    });
    assert!(w.s.start_drive_log_with(d, hung));
    w.s.handle_key(Key::plain(KeyCode::Esc));
    // Without waiting for the hung read; what was queued behind it runs.
    wait_idle(&mut w.s);
    w.s.handle_key(Key::char('+'));
    wait_idle(&mut w.s);
    assert!(w.s.app().tree().is_logged(d));
    release.store(true, Ordering::SeqCst);
}

#[test]
fn a_failed_mount_beeps() {
    let mut w = world();
    w.s.handle_key(Key::char('l'));
    type_line(&mut w.s, "sftp://h/x");
    enter(&mut w.s);
    assert!(!w.s.take_beep());
    w.calls
        .borrow_mut()
        .events
        .push(VolumeEvent::Mounted(Err("no route".into())));
    w.s.poll();
    assert!(w.s.take_beep());
    assert!(!w.s.take_beep(), "once");
}
