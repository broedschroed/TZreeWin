// SPDX-License-Identifier: GPL-3.0-or-later

//! The logged directory tree: an arena of directories with their files.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::SystemTime;

/// Index of a directory inside a [`Tree`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DirId(pub u32);

/// A logged file. Names are raw `OsString`s (not necessarily UTF-8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: OsString,
    pub size: u64,
    pub mtime: SystemTime,
    pub mode: u32,
    /// Tag bits, one per side of a Split Screen (bit 0 and bit 1, manual
    /// 1.8: each side keeps its own tags). Which bit counts is the tree's
    /// [`Tree::tag_side`]; read and change tags through [`Tree::is_tagged`]
    /// and the tag functions of [`crate::tags`], or with an explicit side
    /// through [`FileEntry::tagged_on`] / [`FileEntry::set_tagged_on`].
    pub tags: u8,
}

impl FileEntry {
    /// True if the entry is tagged on side `side` (0 or 1).
    pub fn tagged_on(&self, side: usize) -> bool {
        self.tags & side_bit(side) != 0
    }

    /// Sets or clears the tag of side `side` (0 or 1).
    pub fn set_tagged_on(&mut self, side: usize, on: bool) {
        if on {
            self.tags |= side_bit(side);
        } else {
            self.tags &= !side_bit(side);
        }
    }
}

/// Bit of tag side `side` (anything but 0 counts as side 1).
pub(crate) fn side_bit(side: usize) -> u8 {
    if side == 0 {
        1
    } else {
        2
    }
}

#[derive(Debug)]
struct Dir {
    name: OsString,
    parent: Option<DirId>,
    children: Vec<DirId>,
    files: Vec<FileEntry>,
    /// True once the files and subdirectory names have been read (1.1).
    logged: bool,
    /// `st_mode` of the directory when it was last read or listed; 0 if
    /// not known.
    mode: u32,
    /// What the last listing could not tell, for [`Tree::graft`].
    missed: Missed,
}

/// The entries of a directory a listing could not report on. What the tree
/// already knows of them stays.
#[derive(Debug, Clone, Default)]
enum Missed {
    #[default]
    Nothing,
    /// Entries that were listed but could not be examined.
    Names(HashSet<OsString>),
    /// The directory could not be listed, or not to the end.
    Everything,
}

impl Missed {
    fn covers(&self, name: &OsStr) -> bool {
        match self {
            Missed::Nothing => false,
            Missed::Names(n) => n.contains(name),
            Missed::Everything => true,
        }
    }

    fn add(&mut self, name: OsString) {
        match self {
            Missed::Nothing => *self = Missed::Names(HashSet::from([name])),
            Missed::Names(n) => {
                n.insert(name);
            }
            Missed::Everything => {}
        }
    }
}

/// What [`read_listing`] found.
struct Listing {
    /// Sorted, untagged.
    files: Vec<FileEntry>,
    /// Names and modes of the subdirectories, sorted.
    subdirs: Vec<(OsString, u32)>,
    missed: Missed,
    /// The new logged state; `None` if it stays as it was.
    logged: Option<bool>,
}

/// True if the error says that there is no such entry (any more), as opposed
/// to one that cannot be looked at.
fn is_gone(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// Adds the files of `old` the listing could not report on and that are not
/// known to be gone.
fn keep_missed_files(dir: &Path, old: Vec<FileEntry>, new: &mut Listing) {
    let listed: HashSet<&OsStr> = (new.files.iter().map(|f| f.name.as_os_str()))
        .chain(new.subdirs.iter().map(|(n, _)| n.as_os_str()))
        .collect();
    let kept: Vec<FileEntry> = old
        .into_iter()
        .filter(|f| new.missed.covers(&f.name) && !listed.contains(f.name.as_os_str()))
        .filter(|f| !fs::symlink_metadata(dir.join(&f.name)).is_err_and(|e| is_gone(&e)))
        .collect();
    if !kept.is_empty() {
        new.files.extend(kept);
        new.files.sort_by(|a, b| a.name.cmp(&b.name));
    }
}

/// Arena-based directory tree. Directory ids are never reused: a directory
/// that vanishes on a relog is detached (see [`Tree::is_attached`]) and
/// emptied, its id stays valid but lists nothing.
#[derive(Debug)]
pub struct Tree {
    root_path: PathBuf,
    /// The topmost directory; changes with [`Tree::raise_root`].
    top: DirId,
    dirs: Vec<Dir>,
    errors: Vec<(PathBuf, io::Error)>,
    /// Bumped by every mutable access that may change which files exist or
    /// their attributes (see [`Tree::structure_generation`]).
    structure_generation: u64,
    /// Bumped by pure tag changes (see [`Tree::tag_generation`]).
    tag_generation: u64,
    /// The tag bit in effect (see [`FileEntry::tags`]).
    tag_side: usize,
    /// Hidden entries are not shown (see [`crate::hidden`]).
    hide_hidden: bool,
}

impl Tree {
    /// Creates a tree containing only the (not yet logged) root directory.
    pub fn new(root: PathBuf) -> Tree {
        let name = root
            .file_name()
            .map(OsStr::to_owned)
            .unwrap_or_else(|| root.as_os_str().to_owned());
        Tree {
            root_path: root,
            top: DirId(0),
            dirs: vec![Dir {
                name,
                parent: None,
                children: Vec::new(),
                files: Vec::new(),
                logged: false,
                mode: 0,
                missed: Missed::Nothing,
            }],
            errors: Vec::new(),
            structure_generation: 0,
            tag_generation: 0,
            tag_side: 0,
            hide_hidden: false,
        }
    }

    /// The tag side in effect (0 or 1): the side whose tag bit
    /// [`Tree::is_tagged`] and all tag functions use.
    pub fn tag_side(&self) -> usize {
        self.tag_side
    }

    /// Makes `side` (0 or 1) the tag side in effect. O(1); counts as a tag
    /// change (bumps [`Tree::tag_generation`]) if the side changes.
    pub fn set_tag_side(&mut self, side: usize) {
        let side = usize::from(side != 0);
        if side != self.tag_side {
            self.tag_side = side;
            self.tag_generation += 1;
        }
    }

    /// True if hidden files and directories are listed (the default).
    pub fn show_hidden(&self) -> bool {
        !self.hide_hidden
    }

    /// Lists hidden entries or not. Counts as a structural change (what the
    /// lists hold changes).
    pub fn set_show_hidden(&mut self, show: bool) {
        if show != self.show_hidden() {
            self.hide_hidden = !show;
            self.structure_generation += 1;
        }
    }

    /// True if `e` is tagged on the tag side in effect.
    pub fn is_tagged(&self, e: &FileEntry) -> bool {
        e.tagged_on(self.tag_side)
    }

    /// Modification counter: changes whenever the tree may have changed
    /// (every mutable access: `files_mut`, `add_child`, `log_dir`, tagging).
    /// Equal values mean unchanged content, for caches. The sum of
    /// [`Tree::structure_generation`] and [`Tree::tag_generation`]; both
    /// only grow, so an equal sum means neither changed.
    pub fn generation(&self) -> u64 {
        self.structure_generation + self.tag_generation
    }

    /// Counter of changes that may alter which files exist, their names,
    /// attributes or the directory structure: `files_mut`, `add_child`,
    /// `log_dir` (everything except the tag functions of
    /// [`crate::tags`]). Caches of file lists key on this, plus
    /// [`Tree::tag_generation`] where tags matter.
    pub fn structure_generation(&self) -> u64 {
        self.structure_generation
    }

    /// Counter of pure tag changes (`set_tag`, `tag_*`, `invert_tags_*`).
    /// A tag change through [`Tree::files_mut`] counts as structural.
    pub fn tag_generation(&self) -> u64 {
        self.tag_generation
    }

    /// `st_mode` of directory `d` as last read, 0 if not known.
    pub fn dir_mode(&self, d: DirId) -> u32 {
        self.dirs[d.0 as usize].mode
    }

    /// Records a changed mode of directory `d`.
    pub(crate) fn set_dir_mode(&mut self, d: DirId, mode: u32) {
        self.structure_generation += 1;
        self.dirs[d.0 as usize].mode = mode;
    }

    /// True if the files and subdirectory names of `d` are in memory. An
    /// unlogged directory is shown with `+` and lists nothing (manual 1.1).
    pub fn is_logged(&self, d: DirId) -> bool {
        self.dirs[d.0 as usize].logged
    }

    /// Releases (unlogs) `d`: its files and tags are dropped and the whole
    /// branch below it leaves the tree (`-`, manual 1.1).
    pub fn release(&mut self, d: DirId) {
        self.structure_generation += 1;
        let dir = &mut self.dirs[d.0 as usize];
        dir.files = Vec::new();
        dir.logged = false;
        let old = std::mem::take(&mut dir.children);
        self.clear_detached(&old, &[]);
    }

    pub fn root(&self) -> DirId {
        self.top
    }

    /// Makes the parent of the root directory the new root, logged one
    /// level, with the tree so far below it (ids, files and tags stay).
    /// False at `/`.
    pub fn raise_root(&mut self) -> bool {
        let Some(parent) = self.root_path.parent().map(Path::to_owned) else {
            return false;
        };
        let old = self.top;
        let name = parent
            .file_name()
            .map(OsStr::to_owned)
            .unwrap_or_else(|| parent.as_os_str().to_owned());
        let top = DirId(self.dirs.len() as u32);
        self.dirs.push(Dir {
            name,
            parent: None,
            children: Vec::new(),
            files: Vec::new(),
            logged: false,
            mode: 0,
            missed: Missed::Nothing,
        });
        self.top = top;
        self.root_path = parent;
        self.dirs[old.0 as usize].parent = Some(top);
        // An unreadable parent stays unlogged and lists only the old root.
        let _ = log_dir(
            self,
            top,
            false,
            &LogOptions::default(),
            &CancelToken::default(),
            &mut |_| {},
        );
        // The listing made a fresh entry for the old root: put it back.
        let old_name = self.dirs[old.0 as usize].name.clone();
        let mut children = std::mem::take(&mut self.dirs[top.0 as usize].children);
        match children
            .iter()
            .position(|c| self.dirs[c.0 as usize].name == old_name)
        {
            Some(i) => children[i] = old,
            None => {
                let i = children.partition_point(|c| self.dirs[c.0 as usize].name < old_name);
                children.insert(i, old);
            }
        }
        self.dirs[top.0 as usize].children = children;
        true
    }

    pub fn dir_name(&self, d: DirId) -> &OsStr {
        &self.dirs[d.0 as usize].name
    }

    pub fn parent(&self, d: DirId) -> Option<DirId> {
        self.dirs[d.0 as usize].parent
    }

    /// Child directories, sorted alphabetically by name.
    pub fn children(&self, d: DirId) -> &[DirId] {
        &self.dirs[d.0 as usize].children
    }

    /// Files of a directory, sorted alphabetically by name.
    pub fn files(&self, d: DirId) -> &[FileEntry] {
        &self.dirs[d.0 as usize].files
    }

    /// Mutable file list of `d`. Counts as a structural change (see
    /// [`Tree::structure_generation`]), whatever the caller changes.
    pub fn files_mut(&mut self, d: DirId) -> &mut Vec<FileEntry> {
        self.structure_generation += 1;
        &mut self.dirs[d.0 as usize].files
    }

    /// Files of `d` for tag changes only: callers must not change anything
    /// but [`FileEntry::tagged`]. Bumps [`Tree::tag_generation`] only.
    pub(crate) fn tag_files_mut(&mut self, d: DirId) -> &mut [FileEntry] {
        self.tag_generation += 1;
        &mut self.dirs[d.0 as usize].files
    }

    /// Files of `d` for changes of the tag bit NOT in effect only (the
    /// inactive Split Screen side): no generation changes, since nothing
    /// visible through [`Tree::is_tagged`] changes.
    pub(crate) fn other_tag_files_mut(&mut self, d: DirId) -> &mut [FileEntry] {
        &mut self.dirs[d.0 as usize].files
    }

    /// True if `d` still is a directory on disk and no component between
    /// the root and it is a symbolic link (the root itself may be reached
    /// through one: the user chose it).
    pub fn is_real_dir(&self, d: DirId) -> bool {
        match self.parent(d) {
            None => fs::metadata(&self.root_path).is_ok_and(|m| m.is_dir()),
            Some(p) => {
                self.is_real_dir(p) && fs::symlink_metadata(self.path(d)).is_ok_and(|m| m.is_dir())
            }
        }
    }

    /// Adds the directories of `old` (children of `path`) the listing could
    /// not report on and that are not known to be gone.
    fn keep_missed_children(
        &self,
        path: &Path,
        old: &[DirId],
        missed: &Missed,
        children: &mut Vec<DirId>,
    ) {
        let before = children.len();
        for &c in old {
            let name = self.dir_name(c);
            if !missed.covers(name) || children.iter().any(|&n| self.dir_name(n) == name) {
                continue;
            }
            match fs::symlink_metadata(path.join(name)) {
                Ok(m) if !m.is_dir() => {}
                Err(e) if is_gone(&e) => {}
                _ => children.push(c),
            }
        }
        if children.len() > before {
            children.sort_by(|a, b| self.dir_name(*a).cmp(self.dir_name(*b)));
        }
    }

    /// Like [`Tree::is_real_dir`], but an error if that cannot be found out.
    fn real_dir_state(&self, d: DirId) -> io::Result<bool> {
        let meta = match self.parent(d) {
            None => fs::metadata(&self.root_path),
            Some(p) => {
                if !self.real_dir_state(p)? {
                    return Ok(false);
                }
                fs::symlink_metadata(self.path(d))
            }
        };
        match meta {
            Ok(m) => Ok(m.is_dir()),
            Err(e) if is_gone(&e) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Reads the files of the logged directory `d` again, keeping the tags
    /// of those still there. Subdirectories are neither added nor removed,
    /// except one that is a file now. What cannot be read stays as it was;
    /// a directory that is gone (or became a link) lists nothing and counts
    /// as unlogged.
    pub(crate) fn reread_files(&mut self, d: DirId) {
        self.structure_generation += 1;
        let path = self.path(d);
        match self.real_dir_state(d) {
            Ok(true) => {}
            Ok(false) => {
                let dir = &mut self.dirs[d.0 as usize];
                dir.files = Vec::new();
                dir.logged = false;
                return;
            }
            Err(e) => {
                self.errors.push((path, e));
                return;
            }
        }
        let mut new = read_listing(self, d, &LogOptions::default(), &mut |_| {}, &mut 0);
        let old = std::mem::take(&mut self.dirs[d.0 as usize].files);
        let tags: HashMap<OsString, u8> = old
            .iter()
            .filter(|f| f.tags != 0)
            .map(|f| (f.name.clone(), f.tags))
            .collect();
        keep_missed_files(&path, old, &mut new);
        for f in &mut new.files {
            f.tags = tags.get(&f.name).copied().unwrap_or(0);
        }
        // A subdirectory that is a file now must not stay in the tree.
        if new.logged != Some(false) {
            let children = self.dirs[d.0 as usize].children.clone();
            let (replaced, kept): (Vec<DirId>, Vec<DirId>) = children.into_iter().partition(|&c| {
                new.files
                    .binary_search_by(|f| f.name.as_os_str().cmp(self.dir_name(c)))
                    .is_ok()
            });
            self.clear_detached(&replaced, &kept);
            self.dirs[d.0 as usize].children = kept;
        }
        self.dirs[d.0 as usize].files = new.files;
    }

    /// Full filesystem path of a directory.
    pub fn path(&self, d: DirId) -> PathBuf {
        let mut parts = Vec::new();
        let mut cur = d;
        while let Some(p) = self.parent(cur) {
            parts.push(self.dir_name(cur));
            cur = p;
        }
        let mut path = self.root_path.clone();
        path.extend(parts.into_iter().rev());
        path
    }

    /// Number of directories in the arena; valid ids are `DirId(0..n)`.
    pub fn dir_count(&self) -> usize {
        self.dirs.len()
    }

    /// Unreadable directories/entries encountered while logging.
    pub fn errors(&self) -> &[(PathBuf, io::Error)] {
        &self.errors
    }

    /// The directory of the tree at `path`, if it is known.
    ///
    /// The path is compared lexically below the root path; if that fails,
    /// both are canonicalized (so symlinked or `..` spellings still match).
    pub fn find_dir(&self, path: &Path) -> Option<DirId> {
        if let Some(d) = self.find_lexical(&self.root_path, path) {
            return Some(d);
        }
        let root = fs::canonicalize(&self.root_path).ok()?;
        let path = fs::canonicalize(path).ok()?;
        self.find_lexical(&root, &path)
    }

    fn find_lexical(&self, root: &Path, path: &Path) -> Option<DirId> {
        let rel = path.strip_prefix(root).ok()?;
        let mut cur = self.root();
        for comp in rel.components() {
            match comp {
                Component::CurDir => {}
                Component::Normal(name) => {
                    cur = *self
                        .children(cur)
                        .iter()
                        .find(|c| self.dir_name(**c) == name)?;
                }
                _ => return None,
            }
        }
        Some(cur)
    }

    /// Returns the child `name` of `parent`, adding it (in sorted order and
    /// with no files) if it is not known yet. Used after creating a
    /// directory on disk below a logged directory.
    pub fn add_child(&mut self, parent: DirId, name: &OsStr) -> DirId {
        self.structure_generation += 1;
        if let Some(c) = self
            .children(parent)
            .iter()
            .copied()
            .find(|c| self.dir_name(*c) == name)
        {
            return c;
        }
        let id = self.add_dir(name.to_owned(), parent);
        // Just created, so there is nothing unread in it.
        self.dirs[id.0 as usize].logged = true;
        self.dirs[id.0 as usize].mode = fs::symlink_metadata(self.path(id)).map_or(0, |m| m.mode());
        let pos = self
            .children(parent)
            .iter()
            .position(|c| self.dir_name(*c) > name)
            .unwrap_or(self.children(parent).len());
        self.dirs[parent.0 as usize].children.insert(pos, id);
        id
    }

    /// Like [`Tree::add_child`] for a directory found on disk and not yet
    /// read.
    pub(crate) fn add_unlogged_child(&mut self, parent: DirId, name: &OsStr) -> DirId {
        let id = self.add_child(parent, name);
        self.dirs[id.0 as usize].logged = false;
        id
    }

    /// Undoes [`Tree::raise_root`]: `old`, a directory below the root,
    /// becomes the root again and everything outside its branch leaves the
    /// tree.
    pub(crate) fn lower_root(&mut self, old: DirId) {
        let Some(parent) = self.parent(old) else {
            return;
        };
        let path = self.path(old);
        let former = self.top;
        self.dirs[parent.0 as usize].children.retain(|c| *c != old);
        self.dirs[old.0 as usize].parent = None;
        self.top = old;
        self.root_path = path;
        self.clear_detached(&[former], &[]);
        self.structure_generation += 1;
    }

    /// Takes `d` with its branch out of its parent's list, to be put
    /// back with [`Tree::adopt_dir`] (it was moved) or [`Tree::drop_dir`].
    pub fn unlink_dir(&mut self, d: DirId) {
        let Some(parent) = self.parent(d) else {
            return;
        };
        self.structure_generation += 1;
        self.dirs[parent.0 as usize].children.retain(|c| *c != d);
    }

    /// Makes the unlinked `d` a child of the logged directory `parent`,
    /// in place of any child of its name. Ids, files and tags stay.
    pub fn adopt_dir(&mut self, d: DirId, parent: DirId) {
        self.structure_generation += 1;
        let name = self.dir_name(d).to_owned();
        let mut children = std::mem::take(&mut self.dirs[parent.0 as usize].children);
        let replaced: Vec<DirId> = children
            .iter()
            .copied()
            .filter(|c| self.dir_name(*c) == name)
            .collect();
        children.retain(|c| !replaced.contains(c));
        let pos = children.partition_point(|c| self.dir_name(*c) < name.as_os_str());
        children.insert(pos, d);
        self.clear_detached(&replaced, &[]);
        self.dirs[parent.0 as usize].children = children;
        self.dirs[d.0 as usize].parent = Some(parent);
    }

    /// Empties the unlinked `d` for good (it left the tree).
    pub fn drop_dir(&mut self, d: DirId) {
        self.structure_generation += 1;
        self.clear_detached(&[d], &[]);
    }

    /// Gives `d` a new name (after it was renamed on disk); its id, content
    /// and tags stay, and a sibling of that name (gone from the disk) goes.
    /// False for the root, which cannot be renamed.
    pub fn rename_dir(&mut self, d: DirId, name: OsString) -> bool {
        let Some(parent) = self.parent(d) else {
            return false;
        };
        self.unlink_dir(d);
        self.dirs[d.0 as usize].name = name;
        self.adopt_dir(d, parent);
        true
    }

    /// Replaces the content of `at` (files and the whole branch below it)
    /// with `sub`, a tree logged separately whose root is the same
    /// directory (e.g. by a background thread, so this tree is never seen
    /// half-built). Like relogging with [`log_dir`]: known children keep
    /// their ids (matched by name), children missing from `sub` are
    /// detached (see [`Tree::is_attached`]) and emptied with their whole
    /// branch (no files, no children), file lists are replaced (tags
    /// in the branch are lost) and `sub`'s errors are appended.
    pub fn graft(&mut self, at: DirId, mut sub: Tree) {
        self.structure_generation += 1;
        let mut stack = vec![(at, sub.root())];
        while let Some((dst, src)) = stack.pop() {
            let path = self.path(dst);
            let subdirs = (sub.dirs[src.0 as usize].children.iter())
                .map(|c| (sub.dirs[c.0 as usize].name.clone(), 0))
                .collect();
            let s = &mut sub.dirs[src.0 as usize];
            let mut new = Listing {
                files: std::mem::take(&mut s.files),
                subdirs,
                missed: std::mem::take(&mut s.missed),
                logged: None,
            };
            let old_files = std::mem::take(&mut self.dirs[dst.0 as usize].files);
            keep_missed_files(&path, old_files, &mut new);
            self.dirs[dst.0 as usize].files = new.files;
            let s = &mut sub.dirs[src.0 as usize];
            // A directory the log could not list stays as logged as it was.
            let unlisted = matches!(new.missed, Missed::Everything);
            self.dirs[dst.0 as usize].logged =
                s.logged || (unlisted && self.dirs[dst.0 as usize].logged);
            if s.mode != 0 {
                self.dirs[dst.0 as usize].mode = s.mode;
            }
            let src_children = std::mem::take(&mut s.children);
            let old = std::mem::take(&mut self.dirs[dst.0 as usize].children);
            let mut children = Vec::with_capacity(src_children.len());
            for sc in src_children {
                let name = std::mem::take(&mut sub.dirs[sc.0 as usize].name);
                let id = old
                    .iter()
                    .copied()
                    .find(|c| self.dir_name(*c) == name)
                    .unwrap_or_else(|| self.add_dir(name, dst));
                children.push(id);
                stack.push((id, sc));
            }
            self.keep_missed_children(&path, &old, &new.missed, &mut children);
            self.clear_detached(&old, &children);
            self.dirs[dst.0 as usize].children = children;
        }
        self.errors.append(&mut sub.errors);
        self.structure_generation += 1;
    }

    /// True if `d` is still reachable from the root, i.e. it was not
    /// detached by a relog that no longer found it on disk.
    pub fn is_attached(&self, d: DirId) -> bool {
        let mut cur = d;
        while let Some(p) = self.parent(cur) {
            if !self.children(p).contains(&cur) {
                return false;
            }
            cur = p;
        }
        cur == self.root()
    }

    /// The nearest directory at or above `d` that is attached (see
    /// [`Tree::is_attached`]); the root for an out-of-range id. Use it
    /// wherever a saved `DirId` is restored after the tree may have been
    /// relogged.
    pub fn nearest_attached(&self, d: DirId) -> DirId {
        if d.0 as usize >= self.dirs.len() {
            return self.root();
        }
        let mut d = d;
        while !self.is_attached(d) {
            d = self.parent(d).unwrap_or(self.root());
        }
        d
    }

    /// Every directory attached to the tree (reachable from the root), in
    /// display order (depth first, children sorted). Detached directories
    /// (vanished on a relog) are never part of it; iterate this, not the
    /// arena ids, wherever all logged directories are meant.
    pub fn attached_dirs(&self) -> Vec<DirId> {
        let mut out = Vec::with_capacity(self.dirs.len());
        let mut stack = vec![self.root()];
        while let Some(d) = stack.pop() {
            out.push(d);
            stack.extend(self.children(d).iter().rev().copied());
        }
        out
    }

    /// Detaches the directories of `old` that are not in `kept` for good:
    /// their file lists and children (recursively) are dropped, so no stale
    /// [`crate::view::FileRef`] into them resolves to a file and no
    /// iteration over the arena finds anything in them.
    fn clear_detached(&mut self, old: &[DirId], kept: &[DirId]) {
        if old.is_empty() {
            return;
        }
        let kept: HashSet<DirId> = kept.iter().copied().collect();
        let mut stack: Vec<DirId> = old.iter().copied().filter(|d| !kept.contains(d)).collect();
        while let Some(d) = stack.pop() {
            let dir = &mut self.dirs[d.0 as usize];
            dir.files = Vec::new();
            stack.append(&mut dir.children);
        }
    }

    fn add_dir(&mut self, name: OsString, parent: DirId) -> DirId {
        self.structure_generation += 1;
        let id = DirId(self.dirs.len() as u32);
        self.dirs.push(Dir {
            name,
            parent: Some(parent),
            children: Vec::new(),
            files: Vec::new(),
            logged: false,
            mode: 0,
            missed: Missed::Nothing,
        });
        id
    }
}

/// Shared flag to abort a running [`log_dir`].
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Archive operations check the same token (tzw-archive does not depend
/// on tzw-core; it defines the small [`tzw_archive::Cancel`] trait).
impl tzw_archive::Cancel for CancelToken {
    fn is_cancelled(&self) -> bool {
        CancelToken::is_cancelled(self)
    }
}

/// Options for [`log_dir`].
#[derive(Debug, Clone, Default)]
pub struct LogOptions {
    /// Descend into symlinks that point to directories (default: false).
    pub follow_symlinks: bool,
}

/// Logs `dir`, replacing its file list (relogging never appends).
///
/// Symlinks are never logged as directories unless `follow_symlinks` is set
/// (and then only if they do not point back to an ancestor). Otherwise a
/// symlink, whatever it points to, is listed in `files` using the link's own
/// metadata (`symlink_metadata`). Unreadable directories or entries are
/// recorded in [`Tree::errors`] and do not abort logging. If `cancel` is set
/// the function returns `Ok(())` early with whatever was logged so far.
/// `progress` receives the number of files logged so far.
pub fn log_dir(
    tree: &mut Tree,
    dir: DirId,
    recursive: bool,
    opts: &LogOptions,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(u64),
) -> io::Result<()> {
    let mut count = 0;
    tree.structure_generation += 1;
    log_rec(tree, dir, recursive, opts, cancel, progress, &mut count);
    tree.structure_generation += 1;
    Ok(())
}

fn log_rec(
    tree: &mut Tree,
    dir: DirId,
    recursive: bool,
    opts: &LogOptions,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(u64),
    count: &mut u64,
) {
    if cancel.is_cancelled() {
        return;
    }
    let path = tree.path(dir);
    let mut new = read_listing(tree, dir, opts, progress, count);
    let old_files = std::mem::take(&mut tree.dirs[dir.0 as usize].files);
    keep_missed_files(&path, old_files, &mut new);
    tree.dirs[dir.0 as usize].files = new.files;

    // Reuse ids of already known children so relogging keeps their subtrees.
    let old = std::mem::take(&mut tree.dirs[dir.0 as usize].children);
    let mut children = Vec::with_capacity(new.subdirs.len());
    for (name, mode) in new.subdirs {
        let id = old
            .iter()
            .copied()
            .find(|c| tree.dir_name(*c) == name)
            .unwrap_or_else(|| tree.add_dir(name, dir));
        tree.dirs[id.0 as usize].mode = mode;
        children.push(id);
    }
    tree.keep_missed_children(&path, &old, &new.missed, &mut children);
    tree.clear_detached(&old, &children);
    tree.dirs[dir.0 as usize].children = children.clone();

    if recursive {
        for c in children {
            if cancel.is_cancelled() {
                return;
            }
            log_rec(tree, c, true, opts, cancel, progress, count);
        }
    }
}

/// Reads the directory `dir` from disk and records its new logged state and
/// mode. What cannot be read is recorded in [`Tree::errors`].
fn read_listing(
    tree: &mut Tree,
    dir: DirId,
    opts: &LogOptions,
    progress: &mut dyn FnMut(u64),
    count: &mut u64,
) -> Listing {
    let path = tree.path(dir);
    let mut files = Vec::new();
    let mut subdirs: Vec<(OsString, u32)> = Vec::new();
    let mut missed = Missed::Nothing;
    let mut logged = Some(true);
    if let Ok(m) = fs::metadata(&path) {
        tree.dirs[dir.0 as usize].mode = m.mode();
    }
    match fs::read_dir(&path) {
        Err(e) => {
            if is_gone(&e) {
                logged = Some(false);
            } else {
                logged = None;
                missed = Missed::Everything;
            }
            tree.errors.push((path.clone(), e));
        }
        Ok(rd) => {
            for entry in rd {
                let entry = match entry {
                    Ok(e) => e,
                    Err(e) => {
                        missed = Missed::Everything;
                        tree.errors.push((path.clone(), e));
                        continue;
                    }
                };
                let epath = entry.path();
                let meta = match fs::symlink_metadata(&epath) {
                    Ok(m) => m,
                    Err(e) => {
                        if !is_gone(&e) {
                            missed.add(entry.file_name());
                        }
                        tree.errors.push((epath, e));
                        continue;
                    }
                };
                let is_dir = if meta.is_dir() {
                    true
                } else if meta.file_type().is_symlink() && opts.follow_symlinks {
                    fs::metadata(&epath).is_ok_and(|m| m.is_dir())
                        && !points_to_ancestor(&epath, &path)
                } else {
                    false
                };
                if is_dir {
                    subdirs.push((entry.file_name(), meta.mode()));
                } else {
                    files.push(FileEntry {
                        name: entry.file_name(),
                        size: meta.len(),
                        mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                        mode: meta.mode(),
                        tags: 0,
                    });
                    *count += 1;
                    progress(*count);
                }
            }
        }
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    subdirs.sort();
    let d = &mut tree.dirs[dir.0 as usize];
    if let Some(l) = logged {
        d.logged = l;
    }
    d.missed = missed.clone();
    Listing {
        files,
        subdirs,
        missed,
        logged,
    }
}

/// [`log_dir`] that keeps the tags of files that are still there.
pub(crate) fn relog_keep_tags(tree: &mut Tree, dir: DirId, recursive: bool) {
    fn walk(tree: &Tree, d: DirId, recursive: bool, out: &mut Vec<DirId>) {
        out.push(d);
        if recursive {
            for c in tree.children(d) {
                walk(tree, *c, true, out);
            }
        }
    }
    let mut dirs = Vec::new();
    walk(tree, dir, recursive, &mut dirs);
    let mut tags: HashMap<PathBuf, u8> = HashMap::new();
    for d in dirs {
        let base = tree.path(d);
        for f in tree.files(d) {
            if f.tags != 0 {
                tags.insert(base.join(&f.name), f.tags);
            }
        }
    }
    let _ = log_dir(
        tree,
        dir,
        recursive,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    );
    if tags.is_empty() {
        return;
    }
    let mut dirs = Vec::new();
    walk(tree, dir, recursive, &mut dirs);
    for d in dirs {
        let base = tree.path(d);
        let hits: Vec<(usize, u8)> = tree
            .files(d)
            .iter()
            .enumerate()
            .filter_map(|(i, f)| tags.get(&base.join(&f.name)).map(|t| (i, *t)))
            .collect();
        if hits.is_empty() {
            continue;
        }
        let files = tree.files_mut(d);
        for (i, t) in hits {
            files[i].tags = t;
        }
    }
}

/// True if the symlink `link` resolves to `dir` or one of its ancestors.
fn points_to_ancestor(link: &std::path::Path, dir: &std::path::Path) -> bool {
    let Ok(target) = fs::canonicalize(link) else {
        return true;
    };
    match fs::canonicalize(dir) {
        Ok(real) => real.starts_with(&target),
        Err(_) => true,
    }
}
