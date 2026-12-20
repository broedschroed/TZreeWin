// SPDX-License-Identifier: GPL-3.0-or-later

//! An archive's members as a [`Tree`] (Shift-F5 / Alt-F5 open an archive
//! as a tree; see `app::archive_session`).
//!
//! # The tree
//! - The top is the archive: its path is the archive file's path, its name
//!   the file name. Below it, the members' directories (implicit parents
//!   are made, mode `drwxr-xr-x`) and their files with the size, time and
//!   mode of the listing. Every directory counts as logged; the tree has
//!   no mount points, so nothing in the program ever reads the disk for
//!   it (and the paths below the archive, `/x/pack.zip/a/b`, exist on no
//!   disk).
//! - Kinds are in the mode bits: regular files `-`, directories `d`,
//!   symbolic and hard links `l`, other special members (devices, FIFOs)
//!   `p`. Links and special members are shown but never extracted.
//! - File ids (`FileEntry::id`) are synthetic: `(u64::MAX, n)` for the
//!   n-th member, so they never match a file on disk.
//!
//! # Member paths
//! Every name is checked with [`tzw_archive::safe_member_path`] (the check
//! extraction uses) and the tree is built from the components of its
//! result: no empty, `.` or `..` component, no `/` inside a name. The path
//! of an entry below the top ([`dir_member_path`], [`file_member_path`])
//! is therefore exactly the normalized member path that
//! `tzw_archive::extract_with` compares its selection with. The mapping is
//! one to one because the builder never puts two entries of the same name
//! into one directory:
//!
//! - **Unsafe names** (absolute, drive prefix, `..`, NUL, over 4096 bytes
//!   or 128 levels) are left out and counted.
//! - **Duplicates** (the same normalized path twice, e.g. `x` and `./x`,
//!   or a member appended again to a TAR): one entry, with the data and
//!   kind of the *last* member; counted. Ruling (TAR semantics): the last
//!   member wins in the display *and* in extraction, so an extraction must
//!   take only the last member of a path.
//! - **A file and a directory of the same name** (`a/b` a file, `a/b/c`
//!   below a directory `a/b`, in either order): the directory wins, the
//!   file is left out and counted. Both cannot exist on disk anyway.
//! - **Case**: names are compared as bytes; `A` and `a` are two entries
//!   (as on a Linux file system).
//!
//! # Limits
//! Listing stops after `LIST_MAX_ENTRIES` (100,000) members or directories
//! made (whichever comes first, so a few deep names cannot make millions
//! of directories),
//! `LIST_MAX_NAME_BYTES` of names (16 MiB) or `LIST_TIME` (2 s, checked
//! on every read of the archive, inside a member too); the tree then holds
//! what was read and [`ArchiveTree::incomplete`] says why.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use tzw_archive::{EntryKind, Flow, Format, Member};

use crate::tree::{DirId, FileEntry, SyntheticDir, Tree};
use crate::view::FileRef;

const S_IFREG: u32 = 0o100_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFLNK: u32 = 0o120_000;
const S_IFIFO: u32 = 0o010_000;

/// Most members listed (as the V listing).
pub const LIST_MAX_ENTRIES: usize = 100_000;
/// Most bytes of member names listed (as the V listing).
pub const LIST_MAX_NAME_BYTES: usize = 16 * 1024 * 1024;
/// Longest time spent listing (as the V listing).
pub const LIST_TIME: Duration = Duration::from_secs(2);

/// Bounds of [`read`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_entries: usize,
    pub max_name_bytes: usize,
    pub time: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_entries: LIST_MAX_ENTRIES,
            max_name_bytes: LIST_MAX_NAME_BYTES,
            time: LIST_TIME,
        }
    }
}

/// An archive read as a tree.
#[derive(Debug)]
pub struct ArchiveTree {
    pub tree: Tree,
    pub format: Format,
    /// Members read (shown or not).
    pub members: usize,
    /// Members left out for an unsafe name.
    pub unsafe_names: usize,
    /// Members whose path an earlier member had already (the last is
    /// shown).
    pub duplicates: usize,
    /// Files left out because a directory has the same path.
    pub collisions: usize,
    /// Why the listing stopped early, if it did.
    pub incomplete: Option<String>,
    /// Member paths of encrypted members (they cannot be extracted).
    pub encrypted: HashSet<PathBuf>,
}

impl ArchiveTree {
    /// The message after opening: what is shown and what is not.
    pub fn summary(&self) -> String {
        let (mut files, dirs) = (0usize, self.tree.dir_count().saturating_sub(1));
        for d in 0..self.tree.dir_count() {
            files += self.tree.files(DirId(d as u32)).len();
        }
        let name = self.tree.dir_name(self.tree.root()).to_string_lossy();
        let mut s = format!(
            "{name}: {} {}, {} {}",
            files,
            if files == 1 { "file" } else { "files" },
            dirs,
            if dirs == 1 {
                "directory"
            } else {
                "directories"
            }
        );
        let mut note = |n: usize, one: &str, many: &str| {
            if n > 0 {
                s.push_str(&format!("; {n} {}", if n == 1 { one } else { many }));
            }
        };
        note(
            self.unsafe_names,
            "unsafe name not shown",
            "unsafe names not shown",
        );
        note(
            self.duplicates,
            "duplicate name (the last one is shown)",
            "duplicate names (the last ones are shown)",
        );
        note(
            self.collisions,
            "file not shown (a directory has its name)",
            "files not shown (a directory has their name)",
        );
        if let Some(why) = &self.incomplete {
            s.push_str(&format!("; listing incomplete: {why}"));
        }
        s
    }
}

/// Reads the archive at `path` into a tree (see the module docs). An
/// error only if not a single member could be read (not an archive,
/// damaged at the start, RAR, ...); a later problem makes the listing
/// incomplete instead.
pub fn read(path: &Path, limits: &Limits) -> io::Result<ArchiveTree> {
    let format = match tzw_archive::detect(path) {
        Some(f) if f.is_supported() => f,
        Some(_) => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "RAR archives are not supported (no free RAR library)",
            ))
        }
        None => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not a supported archive",
            ))
        }
    };
    let start = Instant::now();
    let time = limits.time;
    let deadline = move || start.elapsed() > time;
    let mut b = Builder::new();
    let mut name_bytes = 0usize;
    let mut stop: Option<String> = None;
    let res = tzw_archive::for_each_member(path, &deadline, &mut |m| {
        if deadline() {
            return Err(tzw_archive::ArchiveError::Cancelled.into());
        }
        // Directories count too: one deep member makes up to 127 of
        // them, so the tree holds at most max_entries + 128 directories.
        if b.members >= limits.max_entries || b.dirs.len() >= limits.max_entries {
            stop = Some(format!("more than {} entries", limits.max_entries));
            return Ok(Flow::Stop);
        }
        name_bytes = name_bytes.saturating_add(m.name.len());
        if name_bytes > limits.max_name_bytes {
            stop = Some(format!(
                "more than {} MiB of member names",
                limits.max_name_bytes / (1024 * 1024)
            ));
            return Ok(Flow::Stop);
        }
        b.add(m);
        Ok(Flow::Continue)
    });
    let incomplete = match res {
        Ok(()) => stop,
        Err(e) if tzw_archive::ArchiveError::is_cancelled(&e) => {
            Some(format!("stopped after {} s", time.as_secs_f64()))
        }
        Err(e) if b.members == 0 => return Err(e),
        Err(e) => Some(e.to_string()),
    };
    Ok(b.finish(path, format, incomplete))
}

/// Collects members into directories (see the module docs for the rules).
#[derive(Debug, Default)]
struct Builder {
    dirs: Vec<SyntheticDir>,
    /// Files per directory; `None` where a file was taken out again.
    files: Vec<Vec<Option<FileEntry>>>,
    dir_index: HashMap<(usize, OsString), usize>,
    file_index: HashMap<(usize, OsString), usize>,
    members: usize,
    unsafe_names: usize,
    duplicates: usize,
    collisions: usize,
    /// Encrypted files by (directory, name); paths are made at the end.
    encrypted: HashSet<(usize, OsString)>,
}

impl Builder {
    fn new() -> Builder {
        let mut b = Builder::default();
        b.dirs.push(SyntheticDir {
            mode: S_IFDIR | 0o755,
            ..SyntheticDir::default()
        });
        b.files.push(Vec::new());
        b
    }

    fn add(&mut self, m: &Member) {
        self.members += 1;
        let Ok(rel) = tzw_archive::safe_member_path(&m.name) else {
            self.unsafe_names += 1;
            return;
        };
        let names: Vec<&OsStr> = rel.iter().collect();
        let Some((last, parents)) = names.split_last() else {
            // `./`: the archive itself; anything else of no name is odd.
            if m.kind != EntryKind::Dir {
                self.unsafe_names += 1;
            }
            return;
        };
        let mut d = 0;
        for n in parents {
            d = self.dir(d, n, None);
        }
        if m.kind == EntryKind::Dir {
            self.dir(d, last, Some(S_IFDIR | (m.mode.unwrap_or(0o755) & 0o7777)));
        } else {
            self.file(d, last, m);
        }
    }

    /// The subdirectory `name` of `parent`, made if needed; a file of
    /// that name there goes.
    fn dir(&mut self, parent: usize, name: &OsStr, mode: Option<u32>) -> usize {
        let key = (parent, name.to_os_string());
        if let Some(&i) = self.dir_index.get(&key) {
            if let Some(m) = mode {
                self.dirs[i].mode = m;
            }
            return i;
        }
        if let Some(fi) = self.file_index.remove(&key) {
            self.files[parent][fi] = None;
            self.encrypted.remove(&key);
            self.collisions += 1;
        }
        let i = self.dirs.len();
        self.dirs.push(SyntheticDir {
            name: key.1.clone(),
            parent: Some(parent),
            mode: mode.unwrap_or(S_IFDIR | 0o755),
            files: Vec::new(),
        });
        self.files.push(Vec::new());
        self.dir_index.insert(key, i);
        i
    }

    fn file(&mut self, d: usize, name: &OsStr, m: &Member) {
        let key = (d, name.to_os_string());
        if self.dir_index.contains_key(&key) {
            self.collisions += 1;
            return;
        }
        let perm = m.mode.unwrap_or(match m.kind {
            EntryKind::Symlink => 0o777,
            _ => 0o644,
        }) & 0o7777;
        let kind = match m.kind {
            EntryKind::File => S_IFREG,
            EntryKind::Symlink | EntryKind::Hardlink => S_IFLNK,
            EntryKind::Other => S_IFIFO,
            EntryKind::Dir => S_IFDIR, // not reached
        };
        let entry = FileEntry {
            name: key.1.clone(),
            size: m.size,
            mtime: m.mtime.unwrap_or(SystemTime::UNIX_EPOCH),
            mode: kind | perm,
            id: (u64::MAX, self.members as u64),
            tags: 0,
        };
        if m.encrypted {
            self.encrypted.insert(key.clone());
        } else {
            self.encrypted.remove(&key);
        }
        match self.file_index.get(&key) {
            Some(&fi) => {
                self.files[d][fi] = Some(entry);
                self.duplicates += 1;
            }
            None => {
                self.file_index.insert(key, self.files[d].len());
                self.files[d].push(Some(entry));
            }
        }
    }

    /// The member path of entry `name` of directory `d`.
    fn rel_of(&self, d: usize, name: &OsStr) -> PathBuf {
        let mut parts = vec![name];
        let mut cur = d;
        while let Some(p) = self.dirs[cur].parent {
            parts.push(self.dirs[cur].name.as_os_str());
            cur = p;
        }
        parts.into_iter().rev().collect()
    }

    fn finish(mut self, path: &Path, format: Format, incomplete: Option<String>) -> ArchiveTree {
        let encrypted = (self.encrypted.iter())
            .map(|(d, n)| self.rel_of(*d, n))
            .collect();
        for (dir, files) in self.dirs.iter_mut().zip(self.files) {
            dir.files = files.into_iter().flatten().collect();
        }
        ArchiveTree {
            tree: Tree::synthetic(path.to_path_buf(), self.dirs),
            format,
            members: self.members,
            unsafe_names: self.unsafe_names,
            duplicates: self.duplicates,
            collisions: self.collisions,
            incomplete,
            encrypted,
        }
    }
}

/// The member path of directory `d` of an archive tree (empty for the
/// top, the archive itself).
pub fn dir_member_path(tree: &Tree, d: DirId) -> PathBuf {
    let mut parts = Vec::new();
    let mut cur = d;
    while let Some(p) = tree.parent(cur) {
        parts.push(tree.dir_name(cur));
        cur = p;
    }
    parts.into_iter().rev().collect()
}

/// The member path of the file `r` of an archive tree; `None` if `r` is
/// not valid.
pub fn file_member_path(tree: &Tree, r: FileRef) -> Option<PathBuf> {
    if r.dir.0 as usize >= tree.dir_count() {
        return None;
    }
    let f = tree.files(r.dir).get(r.idx)?;
    Some(dir_member_path(tree, r.dir).join(&f.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(name: &[u8], kind: EntryKind) -> Member {
        Member {
            index: 0,
            name: name.to_vec(),
            kind,
            size: 3,
            mtime: None,
            mode: None,
            encrypted: false,
            link: None,
        }
    }

    fn build(members: &[Member]) -> ArchiveTree {
        let mut b = Builder::new();
        for m in members {
            b.add(m);
        }
        b.finish(Path::new("/t/x.tar"), Format::Tar, None)
    }

    fn all_paths(at: &ArchiveTree) -> Vec<(String, bool)> {
        let t = &at.tree;
        let mut out = Vec::new();
        for d in t.attached_dirs() {
            if d != t.root() {
                out.push((dir_member_path(t, d).display().to_string(), true));
            }
            for idx in 0..t.files(d).len() {
                let p = file_member_path(t, FileRef { dir: d, idx }).unwrap();
                out.push((p.display().to_string(), false));
            }
        }
        out.sort();
        out
    }

    #[test]
    fn implicit_parents_and_member_paths() {
        let at = build(&[
            member(b"a/b/c.txt", EntryKind::File),
            member(b"./a//d.txt", EntryKind::File),
            member(b"e/", EntryKind::Dir),
        ]);
        assert_eq!(
            all_paths(&at),
            vec![
                ("a".into(), true),
                ("a/b".into(), true),
                ("a/b/c.txt".into(), false),
                ("a/d.txt".into(), false),
                ("e".into(), true),
            ]
        );
        assert_eq!(at.tree.dir_name(at.tree.root()), "x.tar");
        assert_eq!(at.tree.path(at.tree.root()), Path::new("/t/x.tar"));
    }

    #[test]
    fn file_and_directory_of_one_name_keep_the_directory() {
        for order in [[0, 1], [1, 0]] {
            let ms = [
                member(b"a/b", EntryKind::File),
                member(b"a/b/c", EntryKind::File),
            ];
            let at = build(&[ms[order[0]].clone(), ms[order[1]].clone()]);
            assert_eq!(
                all_paths(&at),
                vec![
                    ("a".into(), true),
                    ("a/b".into(), true),
                    ("a/b/c".into(), false)
                ],
                "{order:?}"
            );
            assert_eq!(at.collisions, 1);
        }
    }

    #[test]
    fn an_encrypted_file_replaced_by_a_directory_is_not_encrypted() {
        let mut enc = member(b"a/b", EntryKind::File);
        enc.encrypted = true;
        let mut other = member(b"x/y", EntryKind::File);
        other.encrypted = true;
        let at = build(&[enc, member(b"a/b/c", EntryKind::File), other]);
        assert_eq!(at.encrypted, HashSet::from([PathBuf::from("x/y")]));
    }

    #[test]
    fn duplicates_show_the_last_member() {
        let mut second = member(b"./x", EntryKind::File);
        second.size = 99;
        let at = build(&[member(b"x", EntryKind::File), second]);
        assert_eq!(at.duplicates, 1);
        let f = &at.tree.files(at.tree.root())[0];
        assert_eq!(f.size, 99);
        assert_eq!(at.tree.files(at.tree.root()).len(), 1);
    }

    #[test]
    fn unsafe_names_are_left_out_and_counted() {
        let long = vec![b'n'; tzw_archive::MAX_NAME_LEN + 1];
        let deep = b"d/".repeat(tzw_archive::MAX_NAME_DEPTH + 1);
        let at = build(&[
            member(b"../evil", EntryKind::File),
            member(b"/abs", EntryKind::File),
            member(b"C:/x", EntryKind::File),
            member(b"a\\..\\..\\x", EntryKind::File),
            member(b"a/\0b", EntryKind::File),
            member(&long, EntryKind::File),
            member(&deep, EntryKind::File),
            member(b"ok", EntryKind::File),
        ]);
        assert_eq!(at.unsafe_names, 7);
        assert_eq!(all_paths(&at), vec![("ok".into(), false)]);
    }

    #[test]
    fn kinds_are_in_the_mode() {
        let mut f = member(b"f", EntryKind::File);
        f.mode = Some(0o4755);
        let at = build(&[
            f,
            member(b"l", EntryKind::Symlink),
            member(b"h", EntryKind::Hardlink),
            member(b"o", EntryKind::Other),
            member(b"d", EntryKind::Dir),
        ]);
        let t = &at.tree;
        let mode = |n: &str| t.files(t.root()).iter().find(|e| e.name == n).unwrap().mode;
        assert_eq!(mode("f"), S_IFREG | 0o4755);
        assert_eq!(mode("l") & 0o170000, S_IFLNK);
        assert_eq!(mode("h") & 0o170000, S_IFLNK);
        assert_eq!(mode("o") & 0o170000, S_IFIFO);
        assert_eq!(t.dir_mode(t.children(t.root())[0]) & 0o170000, S_IFDIR);
        assert!(t.files(t.root()).iter().all(|e| e.id.0 == u64::MAX));
    }

    #[test]
    fn names_with_newlines_backslashes_and_bytes() {
        let at = build(&[
            member(b"a\nb/c\\d", EntryKind::File),
            member(b"\xff\xfe", EntryKind::File),
        ]);
        let p = all_paths(&at);
        assert!(p.contains(&("a\nb/c\\d".into(), false)), "{p:?}");
        assert_eq!(p.len(), 3);
    }
}
