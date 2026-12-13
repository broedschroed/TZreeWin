// SPDX-License-Identifier: GPL-3.0-or-later

//! Mount points: the boundaries between drives.
//!
//! What counts is what the system lists as mounted
//! (`/proc/self/mountinfo`), not a change of the device number, so a btrfs
//! subvolume is no boundary while a bind mount is. The list is read again
//! with [`Mounts::reload`]; where it comes from can be replaced
//! ([`Mounts::from_source`]), so tests need no real mounts.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where a mount list comes from.
pub type MountSource = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

/// The mount points as last read.
#[derive(Clone)]
pub struct Mounts {
    source: MountSource,
    points: Arc<HashSet<PathBuf>>,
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
        Mounts::from_source(Arc::new(|| {
            std::fs::read("/proc/self/mountinfo")
                .map(|t| parse_mountinfo(&t))
                .unwrap_or_default()
        }))
    }

    /// A list that never changes (tests).
    pub fn fixed(points: Vec<PathBuf>) -> Mounts {
        Mounts::from_source(Arc::new(move || points.clone()))
    }

    /// The list `source` returns, read now and at every
    /// [`Mounts::reload`].
    pub fn from_source(source: MountSource) -> Mounts {
        let points = Arc::new(source().into_iter().collect());
        Mounts { source, points }
    }

    /// Reads the list again; true if it changed.
    pub fn reload(&mut self) -> bool {
        let now: HashSet<PathBuf> = (self.source)().into_iter().collect();
        if now == *self.points {
            return false;
        }
        self.points = Arc::new(now);
        true
    }

    /// True if something is mounted at `path` (compared as given: real
    /// paths, as the system lists them).
    pub fn is_mount(&self, path: &Path) -> bool {
        self.points.contains(path)
    }

    /// The innermost mount point at or above `path`.
    pub fn innermost<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        path.ancestors().find(|a| self.points.contains(*a))
    }

    /// The mount points at or below `path`.
    pub fn within(&self, path: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = self
            .points
            .iter()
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
                .any(|a| self.points.contains(a))
    }

    /// All mount points.
    pub fn points(&self) -> impl Iterator<Item = &Path> {
        self.points.iter().map(PathBuf::as_path)
    }
}

/// The mount points of a `mountinfo` text (the fifth field of each line,
/// with its octal escapes undone). Names that are not UTF-8 stay as they
/// are.
pub fn parse_mountinfo(text: &[u8]) -> Vec<PathBuf> {
    text.split(|&b| b == b'\n')
        .filter_map(|line| line.split(|&b| b == b' ').nth(4))
        .filter(|f| !f.is_empty())
        .map(|f| PathBuf::from(OsString::from_vec(unescape(f))))
        .collect()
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
        assert!(!m.reload());
        list.lock().unwrap().push("/b".into());
        assert!(m.reload());
        assert!(m.is_mount(Path::new("/b")));
    }
}
