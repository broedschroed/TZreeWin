// SPDX-License-Identifier: GPL-3.0-or-later

//! The volume service of the GTK build: GIO's volume monitor and GVfs, as
//! file managers like Nemo use them. Everything is asynchronous on the GTK
//! main loop; results are collected as [`VolumeEvent`]s, which
//! [`crate::session::Session::poll`] takes.
//!
//! - The list: GIO's mounts (disks, sticks and GVfs shares, also those
//!   mounted by other programs) and its volumes that are not mounted.
//! - Mounting: `mount_enclosing_volume` for an address, `Volume::mount`
//!   for a volume, with a [`gtk4::MountOperation`]: the system's own
//!   password and question dialog, a window of its own (Tab, Enter, Esc
//!   work there; Esc cancels). Whether a password is remembered is chosen
//!   in that dialog and kept by the system's keyring; this program keeps
//!   none. A password typed into the address answers the first password
//!   question and is never saved.
//! - Unmounting: `unmount_with_operation` without a mount operation, so
//!   the system cannot offer to unmount by force; a busy mount fails with
//!   [`UnmountError::Busy`].
//! - Every GVfs share is reported to [`tzw_core::mounts::set_gvfs_shares`]
//!   with a number of its own (a share mounted again gets a new one), so
//!   the mount list sees a share come, go or be replaced.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use gtk4::{gio, glib};
use tzw_core::volumes::{
    Address, MountRequest, UnmountError, Volume, VolumeEvent, VolumeKind, VolumeService,
};

/// See the module documentation.
pub struct GioVolumes {
    inner: Rc<Inner>,
}

struct Inner {
    monitor: gio::VolumeMonitor,
    /// The parent of the password dialogs.
    window: glib::WeakRef<gtk4::Window>,
    events: RefCell<Vec<VolumeEvent>>,
    /// A number for each mount seen, by its object.
    serials: RefCell<Vec<(glib::WeakRef<gio::Mount>, u64)>>,
    next_serial: Cell<u64>,
    /// The volumes that are not mounted, by the id given in the last list.
    unmounted: RefCell<HashMap<String, gio::Volume>>,
    /// The running mount.
    cancel: RefCell<Option<gio::Cancellable>>,
}

impl GioVolumes {
    pub fn new(window: &impl IsA<gtk4::Window>) -> GioVolumes {
        let inner = Rc::new(Inner {
            monitor: gio::VolumeMonitor::get(),
            window: window.upcast_ref::<gtk4::Window>().downgrade(),
            events: RefCell::new(Vec::new()),
            serials: RefCell::new(Vec::new()),
            next_serial: Cell::new(1),
            unmounted: RefCell::new(HashMap::new()),
            cancel: RefCell::new(None),
        });
        inner.report_shares();
        let changed = |weak: Weak<Inner>| {
            move || {
                if let Some(inner) = weak.upgrade() {
                    inner.report_shares();
                    inner.events.borrow_mut().push(VolumeEvent::Changed);
                }
            }
        };
        let m = &inner.monitor;
        let f = changed(Rc::downgrade(&inner));
        m.connect_mount_added(move |_, _| f());
        let f = changed(Rc::downgrade(&inner));
        m.connect_mount_removed(move |_, _| f());
        let f = changed(Rc::downgrade(&inner));
        m.connect_mount_changed(move |_, _| f());
        let f = changed(Rc::downgrade(&inner));
        m.connect_volume_added(move |_, _| f());
        let f = changed(Rc::downgrade(&inner));
        m.connect_volume_removed(move |_, _| f());
        GioVolumes { inner }
    }
}

impl Inner {
    fn push(&self, ev: VolumeEvent) {
        self.events.borrow_mut().push(ev);
    }

    /// The number of `mount` (a new one for a mount not seen before).
    fn serial_of(&self, mount: &gio::Mount) -> u64 {
        let mut serials = self.serials.borrow_mut();
        serials.retain(|(w, _)| w.upgrade().is_some());
        if let Some((_, n)) = serials
            .iter()
            .find(|(w, _)| w.upgrade().as_ref() == Some(mount))
        {
            return *n;
        }
        let n = self.next_serial.get();
        self.next_serial.set(n + 1);
        serials.push((mount.downgrade(), n));
        n
    }

    /// Tells the mount list which GVfs shares are mounted now.
    fn report_shares(&self) {
        let shares: Vec<(PathBuf, u64)> = (self.monitor.mounts().iter())
            .filter(|m| !m.root().has_uri_scheme("file"))
            .filter_map(|m| Some((m.root().path()?, self.serial_of(m))))
            .collect();
        tzw_core::mounts::set_gvfs_shares(shares);
    }

    fn list(&self) -> Vec<Volume> {
        let mut out = Vec::new();
        for m in self.monitor.mounts() {
            if m.is_shadowed() {
                continue;
            }
            let root = m.root();
            let Some(path) = root.path() else {
                continue;
            };
            let share = !root.has_uri_scheme("file");
            let removable = m
                .drive()
                .is_some_and(|d| d.is_removable() || d.is_media_removable());
            out.push(Volume {
                name: m.name().to_string(),
                kind: if share {
                    VolumeKind::Share
                } else {
                    VolumeKind::Device
                },
                path: Some(path),
                address: share.then(|| without_password(&root.uri())),
                id: String::new(),
                can_unmount: m.can_unmount() && (share || removable),
                removable,
            });
        }
        let mut unmounted = self.unmounted.borrow_mut();
        unmounted.clear();
        for (i, v) in self.monitor.volumes().into_iter().enumerate() {
            if v.get_mount().is_some() || !v.can_mount() {
                continue;
            }
            let id = format!("v{i}");
            out.push(Volume {
                name: v.name().to_string(),
                kind: VolumeKind::Device,
                path: None,
                address: None,
                id: id.clone(),
                can_unmount: false,
                removable: v
                    .drive()
                    .is_some_and(|d| d.is_removable() || d.is_media_removable()),
            });
            unmounted.insert(id, v);
        }
        out
    }

    /// The system's password and question dialog over the main window.
    fn operation(&self) -> gtk4::MountOperation {
        gtk4::MountOperation::new(self.window.upgrade().as_ref())
    }
}

impl VolumeService for GioVolumes {
    fn list(&mut self) {
        let list = self.inner.list();
        self.inner.push(VolumeEvent::Listed(list));
    }

    fn mount(&mut self, req: MountRequest) {
        let inner = &self.inner;
        if inner.cancel.borrow().is_some() {
            inner.push(VolumeEvent::Mounted(Err("another mount is running".into())));
            return;
        }
        let cancel = gio::Cancellable::new();
        *inner.cancel.borrow_mut() = Some(cancel.clone());
        let op = inner.operation();
        let weak = Rc::downgrade(inner);
        match req {
            MountRequest::Address(a) => {
                prefill(&op, &a);
                let file = gio::File::for_uri(&a.shown());
                let f2 = file.clone();
                file.mount_enclosing_volume(
                    gio::MountMountFlags::NONE,
                    Some(&op),
                    Some(&cancel),
                    move |res| {
                        let Some(inner) = weak.upgrade() else {
                            return;
                        };
                        *inner.cancel.borrow_mut() = None;
                        let res = match res {
                            Err(e) if e.matches(gio::IOErrorEnum::AlreadyMounted) => Ok(()),
                            other => other,
                        };
                        let ev = match res {
                            Ok(()) => {
                                inner.report_shares();
                                f2.path().ok_or_else(no_local_path)
                            }
                            Err(e) => Err(mount_error(&e)),
                        };
                        inner.push(VolumeEvent::Mounted(ev));
                    },
                );
            }
            MountRequest::Volume { id, name } => {
                let Some(v) = inner.unmounted.borrow().get(&id).cloned() else {
                    *inner.cancel.borrow_mut() = None;
                    inner.push(VolumeEvent::Mounted(Err(format!(
                        "{name} is no longer there"
                    ))));
                    return;
                };
                let v2 = v.clone();
                v.mount(
                    gio::MountMountFlags::NONE,
                    Some(&op),
                    Some(&cancel),
                    move |res| {
                        let Some(inner) = weak.upgrade() else {
                            return;
                        };
                        *inner.cancel.borrow_mut() = None;
                        let ev = match res {
                            Ok(()) => (v2.get_mount())
                                .and_then(|m| m.root().path())
                                .ok_or_else(no_local_path),
                            Err(e) => Err(mount_error(&e)),
                        };
                        inner.push(VolumeEvent::Mounted(ev));
                    },
                );
            }
        }
    }

    fn cancel_mount(&mut self) {
        if let Some(c) = self.inner.cancel.borrow().as_ref() {
            c.cancel();
        }
    }

    fn unmount(&mut self, path: PathBuf, name: String) {
        let inner = &self.inner;
        let mount = (inner.monitor.mounts().into_iter())
            .filter(|m| m.root().path().is_some_and(|p| same_or_below(&path, &p)))
            .max_by_key(|m| m.root().path().map_or(0, |p| p.as_os_str().len()));
        let Some(mount) = mount else {
            inner.push(VolumeEvent::Unmounted {
                name,
                result: Err(UnmountError::Other("it is not mounted (any more)".into())),
            });
            return;
        };
        let weak = Rc::downgrade(inner);
        // No mount operation: nothing can offer to unmount by force.
        mount.unmount_with_operation(
            gio::MountUnmountFlags::NONE,
            None::<&gio::MountOperation>,
            gio::Cancellable::NONE,
            move |res| {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let result = match res {
                    Ok(()) => {
                        inner.report_shares();
                        Ok(())
                    }
                    Err(e) if e.matches(gio::IOErrorEnum::Busy) => Err(UnmountError::Busy),
                    Err(e) => Err(UnmountError::Other(e.message().to_string())),
                };
                inner.push(VolumeEvent::Unmounted { name, result });
            },
        );
    }

    fn take_events(&mut self) -> Vec<VolumeEvent> {
        std::mem::take(&mut self.inner.events.borrow_mut())
    }
}

/// Fills in what the address says, and answers the first password
/// question with its password, if it has one (asked again, the dialog
/// comes).
fn prefill(op: &gtk4::MountOperation, a: &Address) {
    if let Some(u) = a.user() {
        op.set_username(Some(u));
    }
    if let Some(d) = a.domain() {
        op.set_domain(Some(d));
    }
    let Some(pw) = a.password() else {
        return;
    };
    let pw = RefCell::new(Some(pw.to_owned()));
    let user = a.user().map(str::to_owned);
    op.connect_ask_password(move |op, _, _, _, flags| {
        if !flags.contains(gio::AskPasswordFlags::NEED_PASSWORD) {
            return;
        }
        let Some(p) = pw.borrow_mut().take() else {
            return;
        };
        if let Some(u) = &user {
            op.set_username(Some(u));
        }
        op.set_anonymous(false);
        op.set_password(Some(&p));
        op.set_password_save(gio::PasswordSave::Never);
        op.reply(gio::MountOperationResult::Handled);
        // Answered: the dialog does not open.
        op.stop_signal_emission_by_name("ask-password");
    });
}

fn no_local_path() -> String {
    "mounted, but without a local directory (is gvfsd-fuse running?)".into()
}

/// The message for a failed mount.
fn mount_error(e: &glib::Error) -> String {
    if e.matches(gio::IOErrorEnum::Cancelled) || e.matches(gio::IOErrorEnum::FailedHandled) {
        "cancelled".into()
    } else {
        e.message().to_string()
    }
}

/// `uri` with a password in it left out.
fn without_password(uri: &str) -> String {
    match Address::parse(uri) {
        Some(Ok(a)) => a.shown(),
        _ => uri.trim_end_matches('/').to_owned(),
    }
}

fn same_or_below(path: &Path, point: &Path) -> bool {
    path.starts_with(point)
}
