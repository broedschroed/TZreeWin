// SPDX-License-Identifier: GPL-3.0-or-later

//! Mount points: the boundaries between drives.
//!
//! What counts is what the system lists as mounted
//! (`/proc/self/mountinfo`), not a change of the device number, so a btrfs
//! subvolume is no boundary while a bind mount is. The list is read again
//! with [`Mounts::reload`]; where it comes from can be replaced
//! ([`Mounts::from_source`]), so tests need no real mounts.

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

/// The mount points as last read.
#[derive(Clone)]
pub struct Mounts {
    source: IdentifiedSource,
    points: Arc<HashMap<PathBuf, String>>,
}

impl fmt::Debug for Mounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mounts")
            .field("points", &self.points)
            .finish()
    }
}

impl Default for Mounts {
    fn default() -> Mounts {
        Mounts::system()
    }
}

impl Mounts {
    /// The mounts of this process (`/proc/self/mountinfo`); none if it
    /// cannot be read.
    pub fn system() -> Mounts {
        Mounts::identified(Arc::new(|| {
            let Ok(text) = std::fs::read("/proc/self/mountinfo") else {
                return Vec::new();
            };
            parse_mountinfo_ids(&text)
                .into_iter()
                .map(|(path, mut id)| {
                    // Mount ids are given again once free: the id that is
                    // never reused tells a new mount at the same place.
                    if let Some(u) = unique_mount_id(&path, &id) {
                        id.push_str(&format!(" u{u}"));
                    }
                    (path, id)
                })
                .collect()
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
        let points = Arc::new(source().into_iter().collect());
        Mounts { source, points }
    }

    /// Reads the list again. Returns the mount points that changed: those
    /// that came, went, or have something else mounted now (sorted).
    pub fn reload(&mut self) -> Vec<PathBuf> {
        let now: HashMap<PathBuf, String> = (self.source)().into_iter().collect();
        if now == *self.points {
            return Vec::new();
        }
        let older = self.clone();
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
    }

    /// The innermost mount point at or above `path`.
    pub fn innermost<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        path.ancestors().find(|a| self.points.contains_key(*a))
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
                .any(|a| self.points.contains_key(a))
    }

    /// All mount points.
    pub fn points(&self) -> impl Iterator<Item = &Path> {
        self.points.keys().map(PathBuf::as_path)
    }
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
    use std::os::unix::ffi::OsStrExt;
    let fstype = id.rsplit(' ').next().unwrap_or_default();
    let remote = ["nfs", "nfs4", "cifs", "smb3", "smbfs", "ceph", "9p", "afs"];
    if fstype.starts_with("fuse") || remote.contains(&fstype) {
        return None;
    }
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: zeroed is a valid statx buffer.
    let mut buf: libc::statx = unsafe { std::mem::zeroed() };
    // SAFETY: a live string and buffer.
    let r = unsafe {
        libc::statx(
            libc::AT_FDCWD,
            c.as_ptr(),
            libc::AT_STATX_DONT_SYNC | libc::AT_NO_AUTOMOUNT | libc::AT_SYMLINK_NOFOLLOW,
            libc::STATX_MNT_ID_UNIQUE,
            &mut buf,
        )
    };
    (r == 0 && buf.stx_mask & libc::STATX_MNT_ID_UNIQUE != 0).then_some(buf.stx_mnt_id)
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
    use std::os::unix::ffi::OsStrExt;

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

    #[test]
    fn touches_is_at_above_or_below() {
        let ch = vec![PathBuf::from("/m/a")];
        assert!(touches(&ch, &[PathBuf::from("/m")]).is_some());
        assert!(touches(&ch, &[PathBuf::from("/m/a/b")]).is_some());
        assert!(touches(&ch, &[PathBuf::from("/m/ab")]).is_none());
    }
}
