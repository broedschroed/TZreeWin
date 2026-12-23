// SPDX-License-Identifier: GPL-3.0-or-later

//! Mount points: the boundaries between drives.
//!
//! What counts is what the system lists as mounted
//! (`/proc/self/mountinfo`), not a change of the device number, so a btrfs
//! subvolume is no boundary while a bind mount is. The list is read again
//! with [`Mounts::reload`]; where it comes from can be replaced
//! ([`Mounts::from_source`]), so tests need no real mounts.
//!
//! GVfs (the network shares of GIO file managers) puts every share below
//! one FUSE mount (`/run/user/UID/gvfs`, type `fuse.gvfsd-fuse`); the
//! shares are not listed in mountinfo. Each directory directly below such
//! a mount is therefore a mount point of its own. What is mounted there is
//! known only from the share list the front end keeps up to date
//! ([`set_gvfs_shares`]); a share not (yet) in that list is still a
//! boundary, but without an identity.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where a mount list comes from: the mount points.
pub type MountSource = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

/// Where a mount list comes from: each mount point with what is mounted
/// there (any text that differs for a different mount, such as the mount
/// id and the device).
pub type IdentifiedSource = Arc<dyn Fn() -> Vec<(PathBuf, String)> + Send + Sync>;

/// Like [`IdentifiedSource`], but reading the list may fail (the system's
/// list cannot be read without `/proc`). A failure is not an empty list.
pub type FallibleSource = Arc<dyn Fn() -> std::io::Result<Vec<(PathBuf, String)>> + Send + Sync>;

/// The mount points as last read.
#[derive(Clone)]
pub struct Mounts {
    source: FallibleSource,
    points: Arc<HashMap<PathBuf, String>>,
    /// False if the last read of the list failed: then `points` is what was
    /// read before (empty if nothing ever was), and nothing tells whether a
    /// mount changed.
    readable: bool,
    /// GVfs FUSE mounts: every directory directly below one is a mount
    /// point (a share).
    containers: Arc<Vec<PathBuf>>,
}

/// Filesystem types whose content lies on another machine: reading there
/// may block for a long time.
const REMOTE: [&str; 11] = [
    "nfs",
    "nfs4",
    "cifs",
    "smb3",
    "smbfs",
    "ceph",
    "9p",
    "afs",
    "fuse.sshfs",
    "fuse.gvfsd-fuse",
    SHARE_TYPE,
];

/// The filesystem type given to a GVfs share (see [`with_shares`]).
const SHARE_TYPE: &str = "gvfs-share";

/// The filesystem type of the FUSE mount holding the GVfs shares.
const GVFS_TYPE: &str = "fuse.gvfsd-fuse";

/// The GVfs shares the front end knows: each share's directory with a
/// number given to that mount alone (a share mounted again gets another).
static GVFS_SHARES: std::sync::Mutex<Vec<(PathBuf, u64)>> = std::sync::Mutex::new(Vec::new());

/// Tells every system mount list ([`Mounts::system`]) which GVfs shares are
/// mounted now (the front end calls this whenever GIO reports a change).
pub fn set_gvfs_shares(shares: Vec<(PathBuf, u64)>) {
    if let Ok(mut s) = GVFS_SHARES.lock() {
        *s = shares;
    }
}

/// `entries` (mount points with what is mounted there) plus the `shares`
/// that lie directly below a GVfs mount among them, each identified by its
/// number.
pub fn with_shares(
    mut entries: Vec<(PathBuf, String)>,
    shares: &[(PathBuf, u64)],
) -> Vec<(PathBuf, String)> {
    let containers: Vec<PathBuf> = entries
        .iter()
        .filter(|(_, id)| fstype(id) == GVFS_TYPE)
        .map(|(p, _)| p.clone())
        .collect();
    for (path, serial) in shares {
        if path
            .parent()
            .is_some_and(|p| containers.iter().any(|c| c == p))
        {
            entries.push((path.clone(), format!("g{serial} 0:0 / {SHARE_TYPE}")));
        }
    }
    entries
}

/// The filesystem type in a mount identity (see [`parse_mountinfo_ids`]).
fn fstype(id: &str) -> &str {
    id.split(' ').nth(3).unwrap_or_default()
}

impl fmt::Debug for Mounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mounts")
            .field("points", &self.points)
            .field("readable", &self.readable)
            .finish()
    }
}

impl Default for Mounts {
    fn default() -> Mounts {
        Mounts::system()
    }
}

impl Mounts {
    /// The mounts of this process (`/proc/self/mountinfo`); none, and not
    /// [readable](Mounts::readable), if it cannot be read.
    pub fn system() -> Mounts {
        Mounts::fallible(Arc::new(|| {
            let text = tzw_sys::mounts::read_mountinfo()?;
            let shares = GVFS_SHARES.lock().map(|s| s.clone()).unwrap_or_default();
            let entries = parse_mountinfo_ids(&text)
                .into_iter()
                .map(|(path, mut id)| {
                    // Mount ids are given again once free: the id that is
                    // never reused tells a new mount at the same place.
                    if let Some(u) = unique_mount_id(&path, &id) {
                        id.push_str(&format!(" u{u}"));
                    }
                    (path, id)
                })
                .collect();
            Ok(with_shares(entries, &shares))
        }))
    }

    /// A list that never changes (tests).
    pub fn fixed(points: Vec<PathBuf>) -> Mounts {
        Mounts::from_source(Arc::new(move || points.clone()))
    }

    /// The list `source` returns, read now and at every
    /// [`Mounts::reload`].
    pub fn from_source(source: MountSource) -> Mounts {
        Mounts::identified(Arc::new(move || {
            source().into_iter().map(|p| (p, String::new())).collect()
        }))
    }

    /// The list `source` returns, with what is mounted at each point; read
    /// now and at every [`Mounts::reload`].
    pub fn identified(source: IdentifiedSource) -> Mounts {
        Mounts::fallible(Arc::new(move || Ok(source())))
    }

    /// The list `source` returns, read now and at every [`Mounts::reload`];
    /// while reading it fails, the list is not [readable](Mounts::readable).
    pub fn fallible(source: FallibleSource) -> Mounts {
        let read = source();
        let readable = read.is_ok();
        let points: HashMap<PathBuf, String> = read.unwrap_or_default().into_iter().collect();
        let containers = containers_of(&points);
        Mounts {
            source,
            points: Arc::new(points),
            readable,
            containers,
        }
    }

    /// False if the list could not be read the last time it was read: then
    /// nobody can tell whether a mount came, went or changed, and nothing
    /// may be written (see [`crate::tree::Tree::reload_mounts_for`]).
    pub fn readable(&self) -> bool {
        self.readable
    }

    /// Reads the list again. Returns the mount points that changed: those
    /// that came, went, or have something else mounted now (sorted).
    pub fn reload(&mut self) -> Vec<PathBuf> {
        let Ok(now) = (self.source)() else {
            // Not an empty list: keep what was read before, and tell.
            self.readable = false;
            return Vec::new();
        };
        self.readable = true;
        let now: HashMap<PathBuf, String> = now.into_iter().collect();
        if now == *self.points {
            return Vec::new();
        }
        let older = self.clone();
        self.containers = containers_of(&now);
        self.points = Arc::new(now);
        self.changed_since(&older)
    }

    /// The mount points that differ between `older` and this list: came,
    /// went, or have something else mounted (sorted).
    pub fn changed_since(&self, older: &Mounts) -> Vec<PathBuf> {
        let (now, old) = (&*self.points, &*older.points);
        let mut changed: Vec<PathBuf> = now
            .iter()
            .filter(|(p, id)| old.get(*p) != Some(*id))
            .map(|(p, _)| p.clone())
            .chain(old.keys().filter(|p| !now.contains_key(*p)).cloned())
            .collect();
        changed.sort();
        changed
    }

    /// True if something is mounted at `path` (compared as given: real
    /// paths, as the system lists them).
    pub fn is_mount(&self, path: &Path) -> bool {
        self.points.contains_key(path)
            || path
                .parent()
                .is_some_and(|p| self.containers.iter().any(|c| c == p))
    }

    /// The innermost mount point at or above `path`.
    pub fn innermost<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        path.ancestors().find(|a| self.is_mount(a))
    }

    /// The filesystem type of the innermost mount at or above `path`, if
    /// the list says it; for a GVfs share the protocol, as far as its
    /// directory name tells it. Reads nothing.
    pub fn fstype_of(&self, path: &Path) -> Option<&str> {
        let point = self.innermost(path)?;
        let t = fstype(self.points.get(point)?);
        if t == SHARE_TYPE {
            return Some(share_type(point));
        }
        Some(t).filter(|t| !t.is_empty())
    }

    /// True if `path` lies on a filesystem of another machine (NFS, CIFS,
    /// sshfs, a GVfs share): reading there may block for long, so it is
    /// read in the background, and its paths are taken as they are instead
    /// of being resolved on the disk.
    pub fn is_remote(&self, path: &Path) -> bool {
        let Some(m) = self.innermost(path) else {
            return false;
        };
        match self.points.get(m) {
            Some(id) => REMOTE.contains(&fstype(id)),
            // A share below a GVfs mount not known by name.
            None => true,
        }
    }

    /// The address of a path on a GVfs share (`smb://server/share/dir`,
    /// `sftp://user@host/dir`), as people know it, instead of the GVfs
    /// directory; `None` elsewhere.
    pub fn address_of(&self, path: &Path) -> Option<String> {
        let share = path.ancestors().find(|a| {
            a.parent()
                .is_some_and(|p| self.containers.iter().any(|c| c == p))
        })?;
        let mut out = share_address(&share.file_name()?.to_string_lossy())?;
        let rest = path.strip_prefix(share).ok()?;
        for c in rest.iter() {
            out.push('/');
            out.push_str(&c.to_string_lossy());
        }
        Some(out)
    }

    /// The mount points at or below `path`.
    pub fn within(&self, path: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = self
            .points
            .keys()
            .filter(|p| p.starts_with(path))
            .cloned()
            .collect();
        v.sort();
        v
    }

    /// True if a mount point lies on the way from `top` (exclusive) down
    /// to `path` (inclusive): a boundary between them.
    pub fn boundary_between(&self, top: &Path, path: &Path) -> bool {
        path.starts_with(top)
            && path
                .ancestors()
                .take_while(|a| *a != top)
                .any(|a| self.is_mount(a))
    }

    /// [`real_as_far_as_possible`], but a path on a network filesystem
    /// is taken as it is (see [`Mounts::is_remote`]).
    pub fn real_as_far_as_possible(&self, path: &Path) -> PathBuf {
        if self.is_remote(path) {
            path.to_owned()
        } else {
            real_as_far_as_possible(path)
        }
    }

    /// All mount points.
    pub fn points(&self) -> impl Iterator<Item = &Path> {
        self.points.keys().map(PathBuf::as_path)
    }
}

/// The GVfs FUSE mounts among `points`.
fn containers_of(points: &HashMap<PathBuf, String>) -> Arc<Vec<PathBuf>> {
    Arc::new(
        points
            .iter()
            .filter(|(_, id)| fstype(id) == GVFS_TYPE)
            .map(|(p, _)| p.clone())
            .collect(),
    )
}

/// The type shown for the GVfs share at `dir`.
fn share_type(dir: &Path) -> &'static str {
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    match name.split_once(':').map(|(kind, _)| kind) {
        Some("smb-share" | "smb-server") => "smb",
        Some("sftp") => "sftp",
        _ => "GVfs share",
    }
}

/// The address of a GVfs share directory name such as
/// `smb-share:server=srv,share=data,user=bob` (`smb://bob@srv/data`).
fn share_address(name: &str) -> Option<String> {
    let (kind, spec) = name.split_once(':')?;
    let mut keys: HashMap<&str, String> = HashMap::new();
    for kv in spec.split(',') {
        let (k, v) = kv.split_once('=')?;
        keys.insert(k, percent_decode(v));
    }
    let scheme = match kind {
        "smb-share" | "smb-server" => "smb",
        k => k,
    };
    let host = keys.get("server").or_else(|| keys.get("host"))?;
    let mut out = format!("{scheme}://");
    if let Some(user) = keys.get("user") {
        if let Some(domain) = keys.get("domain") {
            out.push_str(domain);
            out.push(';');
        }
        out.push_str(user);
        out.push('@');
    }
    out.push_str(host);
    if let Some(port) = keys.get("port") {
        out.push(':');
        out.push_str(port);
    }
    if let Some(share) = keys.get("share") {
        out.push('/');
        out.push_str(share);
    }
    Some(out)
}

/// Undoes `%XX` escapes (bytes that do not make UTF-8 are replaced).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `path` with its longest existing beginning made real (links resolved),
/// the rest kept as it is.
pub fn real_as_far_as_possible(path: &Path) -> PathBuf {
    for a in path.ancestors() {
        if let Ok(real) = std::fs::canonicalize(a) {
            let rest = path.strip_prefix(a).unwrap_or(Path::new(""));
            return if rest.as_os_str().is_empty() {
                real
            } else {
                real.join(rest)
            };
        }
    }
    path.to_owned()
}

/// True if one of `paths` lies at, above or below one of the mount points
/// `changed`: what was read there may belong to another filesystem now.
pub fn touches(changed: &[PathBuf], paths: &[PathBuf]) -> Option<PathBuf> {
    changed
        .iter()
        .find(|m| paths.iter().any(|p| p.starts_with(m) || m.starts_with(p)))
        .cloned()
}

/// The mount points of a `mountinfo` text (the fifth field of each line,
/// with its octal escapes undone). Names that are not UTF-8 stay as they
/// are.
pub fn parse_mountinfo(text: &[u8]) -> Vec<PathBuf> {
    parse_mountinfo_ids(text)
        .into_iter()
        .map(|(p, _)| p)
        .collect()
}

/// The mount points of a `mountinfo` text, each with what is mounted
/// there: the mount id, the device, the mounted directory of that device
/// and the filesystem type (`"36 98:0 /a ext3"`). A point listed twice
/// (mounted over) has the last, the visible one.
pub fn parse_mountinfo_ids(text: &[u8]) -> Vec<(PathBuf, String)> {
    text.split(|&b| b == b'\n')
        .filter_map(|line| {
            let f: Vec<&[u8]> = line.split(|&b| b == b' ').collect();
            if f.len() < 5 || f[4].is_empty() {
                return None;
            }
            let fstype = f
                .iter()
                .position(|x| *x == b"-")
                .and_then(|i| f.get(i + 1))
                .copied()
                .unwrap_or_default();
            let id = format!(
                "{} {} {} {}",
                String::from_utf8_lossy(f[0]),
                String::from_utf8_lossy(f[2]),
                String::from_utf8_lossy(f[3]),
                String::from_utf8_lossy(fstype)
            );
            Some((PathBuf::from(OsString::from_vec(unescape(f[4]))), id))
        })
        .collect()
}

/// The mount id the system never gives twice (`statx`, Linux 6.8 on) of
/// the mount at `path`, whose [`parse_mountinfo_ids`] text is `id`. Not
/// asked of network and FUSE filesystems, which may not answer, and never
/// mounting anything on the way.
fn unique_mount_id(path: &Path, id: &str) -> Option<u64> {
    let fstype = id.rsplit(' ').next().unwrap_or_default();
    if fstype.starts_with("fuse") || REMOTE.contains(&fstype) {
        return None;
    }
    tzw_sys::mounts::unique_mount_id_of(path)
}

/// Undoes the `\ooo` escapes of a mountinfo field.
fn unescape(f: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(f.len());
    let mut i = 0;
    while i < f.len() {
        if f[i] == b'\\' && i + 3 < f.len() {
            let oct = &f[i + 1..i + 4];
            if oct.iter().all(|c| (b'0'..=b'7').contains(c)) {
                let v = oct.iter().fold(0u32, |a, c| a * 8 + u32::from(c - b'0'));
                if let Ok(b) = u8::try_from(v) {
                    out.push(b);
                    i += 4;
                    continue;
                }
            }
        }
        out.push(f[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn mountinfo_macos_format_with_spaces() {
        // macOS read_mountinfo encodes spaces as \040 in device and mount-point
        // fields so the space-delimited parser is not confused.
        // "map auto_home" is a real macOS device name that contains a space.
        let text = b"1 0 map\\040auto_home_autofs / /home rw - autofs map\\040auto_home rw\n\
2 0 disk1s1_apfs / /Volumes/My\\040Drive rw - apfs disk1s1 rw\n";
        let p = parse_mountinfo(text);
        assert_eq!(p[0], PathBuf::from("/home"), "device space: mount point ok");
        assert_eq!(
            p[1],
            PathBuf::from("/Volumes/My Drive"),
            "mount point space decoded"
        );
        assert_eq!(p.len(), 2);
    }

    #[test]
    fn mountinfo_fields_and_escapes() {
        let text = b"29 34 0:26 / /proc rw,nosuid shared:13 - proc proc rw\n\
36 35 98:0 /mnt1 /mnt/with\\040space rw - ext3 /dev/root rw\n\
37 35 98:0 / /mnt/b\\134s\\011t rw - ext3 /dev/root rw\n\
38 35 98:0 / /mnt/\\377raw rw - ext3 /dev/root rw\n";
        let p = parse_mountinfo(text);
        assert_eq!(p[0], PathBuf::from("/proc"));
        assert_eq!(p[1], PathBuf::from("/mnt/with space"));
        assert_eq!(p[2], PathBuf::from("/mnt/b\\s\tt"));
        assert_eq!(p[3].as_os_str().as_bytes(), b"/mnt/\xffraw");
        assert_eq!(p.len(), 4);
    }

    #[test]
    fn innermost_within_and_boundaries() {
        let m = Mounts::fixed(vec!["/".into(), "/m".into(), "/m/a/b".into()]);
        assert_eq!(
            m.innermost(Path::new("/m/a/b/c")),
            Some(Path::new("/m/a/b"))
        );
        assert_eq!(m.innermost(Path::new("/m/a")), Some(Path::new("/m")));
        assert_eq!(m.innermost(Path::new("/x")), Some(Path::new("/")));
        assert_eq!(m.within(Path::new("/m/a")), vec![PathBuf::from("/m/a/b")]);
        assert!(m.boundary_between(Path::new("/m"), Path::new("/m/a/b")));
        assert!(m.boundary_between(Path::new("/m"), Path::new("/m/a/b/c")));
        assert!(!m.boundary_between(Path::new("/m"), Path::new("/m/a")));
        assert!(!m.boundary_between(Path::new("/m/a/b"), Path::new("/m/a/b/c")));
    }

    #[test]
    fn reload_reads_the_source_again() {
        use std::sync::Mutex;
        let list = Arc::new(Mutex::new(vec![PathBuf::from("/a")]));
        let l2 = list.clone();
        let mut m = Mounts::from_source(Arc::new(move || l2.lock().unwrap().clone()));
        assert!(m.is_mount(Path::new("/a")));
        assert!(m.reload().is_empty());
        list.lock().unwrap().push("/b".into());
        assert_eq!(m.reload(), vec![PathBuf::from("/b")]);
        assert!(m.is_mount(Path::new("/b")));
    }

    #[test]
    fn a_list_that_cannot_be_read_is_not_an_empty_list() {
        use std::sync::Mutex;
        type Read = Option<Vec<(PathBuf, String)>>;
        let first: Read = Some(vec![(PathBuf::from("/a"), "40 0:50".into())]);
        let list = Arc::new(Mutex::new(first));
        let l2 = list.clone();
        let mut m = Mounts::fallible(Arc::new(move || {
            l2.lock()
                .unwrap()
                .clone()
                .ok_or_else(|| std::io::Error::other("no /proc"))
        }));
        assert!(m.readable());
        *list.lock().unwrap() = None;
        // Unreadable: nothing changed is reported, what was read stays.
        assert!(m.reload().is_empty());
        assert!(!m.readable());
        assert!(m.is_mount(Path::new("/a")));
        // Readable again, and genuinely empty: /a went.
        *list.lock().unwrap() = Some(Vec::new());
        assert_eq!(m.reload(), vec![PathBuf::from("/a")]);
        assert!(m.readable());
        let never = Mounts::fallible(Arc::new(|| Err(std::io::Error::other("no /proc"))));
        assert!(!never.readable() && !never.is_mount(Path::new("/")));
    }

    #[test]
    fn another_mount_at_the_same_point_is_a_change() {
        use std::sync::Mutex;
        let list = Arc::new(Mutex::new(vec![
            (PathBuf::from("/a"), "40 0:50".to_string()),
            (PathBuf::from("/b"), "41 0:51".to_string()),
        ]));
        let l2 = list.clone();
        let mut m = Mounts::identified(Arc::new(move || l2.lock().unwrap().clone()));
        list.lock().unwrap()[0].1 = "42 0:52".into();
        assert_eq!(m.reload(), vec![PathBuf::from("/a")]);
        list.lock().unwrap().remove(1);
        assert_eq!(m.reload(), vec![PathBuf::from("/b")]);
        assert!(m.reload().is_empty());
    }

    #[test]
    fn mountinfo_ids_take_the_mount_id_and_device_and_the_last_wins() {
        let text = b"36 35 98:0 /a /mnt rw - ext3 /dev/root rw\n\
37 36 0:44 / /mnt rw - tmpfs t rw\n";
        let p = parse_mountinfo_ids(text);
        let m: HashMap<PathBuf, String> = p.into_iter().collect();
        assert_eq!(m[Path::new("/mnt")], "37 0:44 / tmpfs");
    }

    fn gvfs() -> Mounts {
        Mounts::identified(Arc::new(|| {
            vec![
                (PathBuf::from("/"), "1 8:1 / ext4".to_string()),
                (PathBuf::from("/srv/nfs"), "2 0:40 / nfs4".to_string()),
                (
                    PathBuf::from("/run/user/1/gvfs"),
                    "50 0:60 / fuse.gvfsd-fuse".to_string(),
                ),
            ]
        }))
    }

    #[test]
    fn each_share_under_the_gvfs_mount_is_a_boundary() {
        let m = gvfs();
        let share = Path::new("/run/user/1/gvfs/smb-share:server=a,share=b");
        assert!(m.is_mount(share));
        assert_eq!(m.innermost(&share.join("x/y")), Some(share));
        assert!(m.boundary_between(Path::new("/run/user/1/gvfs"), &share.join("x")));
        assert!(!m.boundary_between(share, &share.join("x")));
        assert!(!m.is_mount(&share.join("x")));
        assert!(m.is_remote(&share.join("x")));
        assert!(m.is_remote(Path::new("/srv/nfs/a")));
        assert!(!m.is_remote(Path::new("/home/a")));
    }

    #[test]
    fn the_type_is_that_of_the_innermost_mount() {
        let m = gvfs();
        assert_eq!(m.fstype_of(Path::new("/home/a")), Some("ext4"));
        assert_eq!(m.fstype_of(Path::new("/srv/nfs/a")), Some("nfs4"));
        // A share not (yet) known by name.
        assert_eq!(m.fstype_of(Path::new("/run/user/1/gvfs/x:host=h")), None);
        let fixed = Mounts::fixed(vec!["/".into()]);
        assert_eq!(fixed.fstype_of(Path::new("/a")), None);
    }

    #[test]
    fn a_share_has_a_readable_type() {
        let base = vec![(
            PathBuf::from("/run/user/1/gvfs"),
            "50 0:60 / fuse.gvfsd-fuse".to_string(),
        )];
        let g = PathBuf::from("/run/user/1/gvfs");
        let cases = [
            ("smb-share:server=a,share=b", "smb"),
            ("sftp:host=h", "sftp"),
            ("mtp:host=phone", "GVfs share"),
        ];
        let shares: Vec<(PathBuf, u64)> = (cases.iter().zip(1..))
            .map(|((n, _), serial)| (g.join(n), serial))
            .collect();
        let entries = with_shares(base, &shares);
        let m = Mounts::identified(Arc::new(move || entries.clone()));
        for (name, shown) in cases {
            assert_eq!(m.fstype_of(&g.join(name).join("x")), Some(shown));
            assert!(m.is_remote(&g.join(name)));
        }
    }

    #[test]
    fn shares_are_added_with_their_own_identity() {
        let base = vec![
            (PathBuf::from("/"), "1 8:1 / ext4".to_string()),
            (
                PathBuf::from("/run/user/1/gvfs"),
                "50 0:60 / fuse.gvfsd-fuse".to_string(),
            ),
        ];
        let share = PathBuf::from("/run/user/1/gvfs/sftp:host=h");
        let elsewhere = PathBuf::from("/tmp/sftp:host=h");
        let one = with_shares(base.clone(), &[(share.clone(), 1), (elsewhere.clone(), 2)]);
        let ids: HashMap<PathBuf, String> = one.into_iter().collect();
        assert!(ids.contains_key(&share));
        assert!(!ids.contains_key(&elsewhere), "only below a gvfs mount");
        // Mounted again: another identity, so a change.
        let two: HashMap<PathBuf, String> = with_shares(base, &[(share.clone(), 3)])
            .into_iter()
            .collect();
        assert_ne!(ids[&share], two[&share]);
    }

    #[test]
    fn a_share_path_reads_as_its_address() {
        let m = gvfs();
        let g = Path::new("/run/user/1/gvfs");
        assert_eq!(
            m.address_of(&g.join("smb-share:server=srv,share=data,user=bob/x/y")),
            Some("smb://bob@srv/data/x/y".to_string())
        );
        assert_eq!(
            m.address_of(&g.join("smb-share:domain=WG,server=srv,share=data,user=bob")),
            Some("smb://WG;bob@srv/data".to_string())
        );
        assert_eq!(
            m.address_of(&g.join("smb-share:domain=WG,server=srv,share=data")),
            Some("smb://srv/data".to_string())
        );
        assert_eq!(
            m.address_of(&g.join("sftp:host=h,port=2222,user=u/home")),
            Some("sftp://u@h:2222/home".to_string())
        );
        assert_eq!(
            m.address_of(&g.join("sftp:host=h%2Cx,user=u")),
            Some("sftp://u@h,x".to_string())
        );
        assert_eq!(m.address_of(Path::new("/home/x")), None);
        assert_eq!(m.address_of(g), None);
        let raw = g.join(OsStr::from_bytes(b"sftp:host=h/\xffraw"));
        assert_eq!(m.address_of(&raw), Some("sftp://h/\u{fffd}raw".to_string()));
    }

    #[test]
    fn touches_is_at_above_or_below() {
        let ch = vec![PathBuf::from("/m/a")];
        assert!(touches(&ch, &[PathBuf::from("/m")]).is_some());
        assert!(touches(&ch, &[PathBuf::from("/m/a/b")]).is_some());
        assert!(touches(&ch, &[PathBuf::from("/m/ab")]).is_none());
    }
}
