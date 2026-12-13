// SPDX-License-Identifier: GPL-3.0-or-later

//! Volumes and network shares: what the L list offers besides the logged
//! drives, and the small interface through which the front end mounts and
//! unmounts (GIO/GVfs in the GTK build, a fake in tests).
//!
//! Everything here is asynchronous: the App asks with an [`crate::app::Effect`]
//! (`ListVolumes`, `Mount`, `Unmount`), the front end hands the request to
//! its [`VolumeService`] and later gives the [`VolumeEvent`]s back to the
//! App. Nothing waits for a server.
//!
//! Passwords: an address typed with a password (`smb://user:pw@server/x`)
//! keeps it only in the [`Address`] on its way to the service. Its
//! [`Address::shown`] form, its `Debug` output and every message leave it
//! out, so it never reaches the history, the settings or the screen.
//! Whether a password is remembered is up to the system's keyring (the
//! password dialog of the system offers it).

use std::fmt;
use std::path::PathBuf;

/// A network address typed into L: `smb://…` or `sftp://…`.
#[derive(Clone, PartialEq, Eq)]
pub struct Address {
    scheme: String,
    domain: Option<String>,
    user: Option<String>,
    password: Option<String>,
    host: String,
    port: Option<String>,
    path: String,
}

/// The schemes that can be mounted.
pub const SCHEMES: [&str; 2] = ["smb", "sftp"];

impl Address {
    /// The address in `text`, if it is one (`scheme://…`): `None` for a
    /// plain path, an error for an address that cannot be mounted.
    pub fn parse(text: &str) -> Option<Result<Address, String>> {
        let text = text.trim();
        let (scheme, rest) = text.split_once("://")?;
        let valid = |c: char| c.is_ascii_alphanumeric() || "+.-".contains(c);
        if scheme.is_empty() || !scheme.chars().all(valid) {
            return None;
        }
        let scheme = scheme.to_ascii_lowercase();
        if !SCHEMES.contains(&scheme.as_str()) {
            return Some(Err(format!(
                "{scheme}:// cannot be mounted (only smb:// and sftp://)"
            )));
        }
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        let (userinfo, hostport) = match authority.rfind('@') {
            Some(i) => (Some(&authority[..i]), &authority[i + 1..]),
            None => (None, authority),
        };
        let (mut domain, mut user, mut password) = (None, None, None);
        if let Some(info) = userinfo {
            let (name, pw) = match info.split_once(':') {
                Some((n, p)) => (n, Some(p.to_owned())),
                None => (info, None),
            };
            password = pw;
            let (d, u) = match name.split_once(';') {
                Some((d, u)) => (Some(d.to_owned()), u),
                None => (None, name),
            };
            domain = d.filter(|d| !d.is_empty());
            user = Some(u.to_owned()).filter(|u| !u.is_empty());
        }
        let (host, port) = split_port(hostport);
        if host.is_empty() {
            return Some(Err(format!("{scheme}:// needs a server name")));
        }
        let path = path.trim_end_matches('/');
        Some(Ok(Address {
            scheme,
            domain,
            user,
            password: password.filter(|p| !p.is_empty()),
            host: host.to_owned(),
            port: port.map(str::to_owned),
            path: path.to_owned(),
        }))
    }

    /// The address without its password: for the history, the screen and
    /// for GIO (the password is given to the password question instead).
    pub fn shown(&self) -> String {
        let mut out = format!("{}://", self.scheme);
        if let Some(u) = &self.user {
            if let Some(d) = &self.domain {
                out.push_str(d);
                out.push(';');
            }
            out.push_str(u);
            out.push('@');
        }
        out.push_str(&self.host);
        if let Some(p) = &self.port {
            out.push(':');
            out.push_str(p);
        }
        out.push_str(&self.path);
        out
    }

    /// The password typed into the address, if any.
    pub fn password(&self) -> Option<&str> {
        self.password.as_deref()
    }

    /// The user name, if given.
    pub fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }

    /// The domain (`smb://DOMAIN;user@…`), if given.
    pub fn domain(&self) -> Option<&str> {
        self.domain.as_deref()
    }

    /// The scheme (`smb`, `sftp`).
    pub fn scheme(&self) -> &str {
        &self.scheme
    }
}

impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pw = if self.password.is_some() {
            " (with password)"
        } else {
            ""
        };
        write!(f, "Address({}{pw})", self.shown())
    }
}

/// `host:port` (also `[v6]:port`) split; the port only if it is a number.
fn split_port(hostport: &str) -> (&str, Option<&str>) {
    if let Some(rest) = hostport.strip_prefix('[') {
        if let Some(i) = rest.find(']') {
            let host = &hostport[..i + 2];
            let port = rest[i + 1..].strip_prefix(':');
            return (host, port.filter(|p| is_port(p)));
        }
    }
    match hostport.rsplit_once(':') {
        Some((h, p)) if is_port(p) => (h, Some(p)),
        _ => (hostport, None),
    }
}

fn is_port(p: &str) -> bool {
    !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())
}

/// True if `a` (an address without password) means the place `b` (an
/// address such as a share's root) or a place inside it; compared without
/// case in the scheme and server and without trailing slashes.
pub fn address_within(a: &str, b: &str) -> Option<String> {
    let norm = |s: &str| -> (String, String) {
        let s = s.trim().trim_end_matches('/');
        match s.split_once("://") {
            Some((scheme, rest)) => {
                let (auth, path) = match rest.find('/') {
                    Some(i) => (&rest[..i], &rest[i..]),
                    None => (rest, ""),
                };
                (
                    format!("{}://{}", scheme.to_lowercase(), auth.to_lowercase()),
                    path.to_owned(),
                )
            }
            None => (String::new(), s.to_owned()),
        }
    };
    let (ah, ap) = norm(a);
    let (bh, bp) = norm(b);
    if ah.is_empty() || ah != bh {
        return None;
    }
    if ap == bp {
        return Some(String::new());
    }
    let rest = ap.strip_prefix(&bp)?.strip_prefix('/')?;
    Some(rest.to_owned())
}

/// What kind of thing a [`Volume`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeKind {
    /// A disk, partition or stick of this machine.
    Device,
    /// A network share (GVfs: SMB, sftp, …).
    Share,
}

/// A volume or share as the front end knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// What it is called (label of the disk, share name).
    pub name: String,
    pub kind: VolumeKind,
    /// Where it is mounted; `None` if it is not mounted.
    pub path: Option<PathBuf>,
    /// Its address (`smb://server/share`), for shares, without password.
    pub address: Option<String>,
    /// Names it for [`VolumeService::mount`] (not mounted ones).
    pub id: String,
    /// It can be unmounted by the user (a stick, a share), not a system
    /// disk.
    pub can_unmount: bool,
    /// A removable disk or stick.
    pub removable: bool,
}

/// What to mount.
#[derive(Clone, PartialEq, Eq)]
pub enum MountRequest {
    /// A network address.
    Address(Address),
    /// A volume of the list that is not mounted ([`Volume::id`]).
    Volume { id: String, name: String },
}

impl MountRequest {
    /// What is mounted, for messages (never with a password).
    pub fn shown(&self) -> String {
        match self {
            MountRequest::Address(a) => a.shown(),
            MountRequest::Volume { name, .. } => name.clone(),
        }
    }
}

impl fmt::Debug for MountRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MountRequest::Address(a) => write!(f, "Mount({a:?})"),
            MountRequest::Volume { id, name } => write!(f, "Mount(volume {id} {name})"),
        }
    }
}

/// Why an unmount failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnmountError {
    /// Something still uses it (open files, a shell in it).
    Busy,
    /// Any other reason, as the system words it.
    Other(String),
}

/// What the service reports back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VolumeEvent {
    /// The volumes and shares now ([`VolumeService::list`]).
    Listed(Vec<Volume>),
    /// Something was mounted or unmounted (by this program or another):
    /// the list is out of date and the mount list should be read again.
    Changed,
    /// The end of a [`VolumeService::mount`]: the local directory of what
    /// was asked for (for an address with a path, that path inside the
    /// share), or why not.
    Mounted(Result<PathBuf, String>),
    /// The end of a [`VolumeService::unmount`].
    Unmounted {
        name: String,
        result: Result<(), UnmountError>,
    },
}

/// Mounting and unmounting, asynchronous: each call returns at once, the
/// result comes later through [`VolumeService::take_events`]. At most one
/// mount runs at a time (the App asks for no second one).
pub trait VolumeService {
    /// Lists the volumes and shares ([`VolumeEvent::Listed`]).
    fn list(&mut self);
    /// Mounts `req` ([`VolumeEvent::Mounted`]); a password the system asks
    /// for is asked in its own dialog, which can be cancelled.
    fn mount(&mut self, req: MountRequest);
    /// Cancels the running mount (it ends with an error).
    fn cancel_mount(&mut self);
    /// Unmounts what is mounted at `path` ([`VolumeEvent::Unmounted`]),
    /// never by force.
    fn unmount(&mut self, path: PathBuf, name: String);
    /// The events since the last call.
    fn take_events(&mut self) -> Vec<VolumeEvent>;
}

/// The service when there is none (no GTK): no volumes, nothing can be
/// mounted.
#[derive(Debug, Default)]
pub struct NoVolumes {
    events: Vec<VolumeEvent>,
}

impl VolumeService for NoVolumes {
    fn list(&mut self) {
        self.events.push(VolumeEvent::Listed(Vec::new()));
    }

    fn mount(&mut self, _req: MountRequest) {
        self.events.push(VolumeEvent::Mounted(Err(
            "mounting is not available in this build".into(),
        )));
    }

    fn cancel_mount(&mut self) {}

    fn unmount(&mut self, _path: PathBuf, name: String) {
        self.events.push(VolumeEvent::Unmounted {
            name,
            result: Err(UnmountError::Other(
                "unmounting is not available in this build".into(),
            )),
        });
    }

    fn take_events(&mut self) -> Vec<VolumeEvent> {
        std::mem::take(&mut self.events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(text: &str) -> Address {
        Address::parse(text).unwrap().unwrap()
    }

    #[test]
    fn addresses_are_parsed_and_shown_without_password() {
        let a = ok("smb://bob:secret@Server/data/dir/");
        assert_eq!(a.shown(), "smb://bob@Server/data/dir");
        assert_eq!(a.password(), Some("secret"));
        assert_eq!(a.user(), Some("bob"));
        assert!(!format!("{a:?}").contains("secret"));
        let r = MountRequest::Address(a);
        assert!(!format!("{r:?}").contains("secret"));
        assert!(!r.shown().contains("secret"));

        let a = ok("SFTP://u@h:2222/home/u");
        assert_eq!(a.shown(), "sftp://u@h:2222/home/u");
        assert_eq!(a.password(), None);
        let a = ok("smb://WG;bob:p@w@srv/s");
        assert_eq!(a.shown(), "smb://WG;bob@srv/s");
        assert_eq!(a.password(), Some("p@w"));
        assert_eq!(ok("sftp://[::1]:22/x").shown(), "sftp://[::1]:22/x");
        assert_eq!(ok("smb://srv").shown(), "smb://srv");
    }

    #[test]
    fn what_is_no_address_or_cannot_be_mounted() {
        assert!(Address::parse("/home/x").is_none());
        assert!(Address::parse("/a/b://c").is_none());
        assert!(Address::parse("ftp://h/x").unwrap().is_err());
        assert!(Address::parse("smb:///share").unwrap().is_err());
    }

    #[test]
    fn an_address_within_a_share() {
        assert_eq!(
            address_within("smb://SRV/data/a/b", "smb://srv/data/"),
            Some("a/b".into())
        );
        assert_eq!(
            address_within("smb://srv/data", "smb://srv/data"),
            Some(String::new())
        );
        assert_eq!(address_within("smb://srv/database", "smb://srv/data"), None);
        assert_eq!(address_within("sftp://srv/data", "smb://srv/data"), None);
    }
}
