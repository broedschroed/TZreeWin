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

use crate::mounts::Mounts;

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
    /// Device and inode number as listed. With the type, size and
    /// modification time they tell whether the name still holds the file
    /// that was listed (Delete, Move and Rename refuse it otherwise, see
    /// `crate::listed`).
    pub id: (u64, u64),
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

/// One directory of a [`Tree::synthetic`] tree.
#[derive(Debug, Clone, Default)]
pub struct SyntheticDir {
    pub name: OsString,
    /// Index of the parent in the list given to [`Tree::synthetic`].
    pub parent: Option<usize>,
    /// `st_mode`, type bits included.
    pub mode: u32,
    /// In any order; sorted by [`Tree::synthetic`].
    pub files: Vec<FileEntry>,
}

/// Bit of tag side `side` (anything but 0 counts as side 1).
pub(crate) fn side_bit(side: usize) -> u8 {
    if side == 0 {
        1
    } else {
        2
    }
}

#[derive(Debug, Clone)]
struct Dir {
    name: OsString,
    parent: Option<DirId>,
    children: Vec<DirId>,
    files: Vec<FileEntry>,
    /// True once the files and subdirectory names have been read (1.1).
    logged: bool,
    /// What is below is not shown in the Directory Window (F6, F5).
    collapsed: bool,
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

/// The name of a top directory at `path`: its last component, else the
/// whole path (`/`).
fn top_name(path: &Path) -> OsString {
    path.file_name()
        .map(OsStr::to_owned)
        .unwrap_or_else(|| path.as_os_str().to_owned())
}

/// What a change of the mount list did (see [`Tree::reload_mounts`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MountChange {
    /// The mount points that came, went or have something else mounted.
    pub changed: Vec<PathBuf>,
    /// Drives and directories whose content was dropped.
    pub dropped: Vec<PathBuf>,
    /// Tagged files among what was dropped.
    pub untagged: usize,
}

impl MountChange {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty()
    }

    /// The message for the person; `None` if nothing was dropped.
    pub fn message(&self) -> Option<String> {
        let first = self.dropped.first()?;
        let more = match self.dropped.len() {
            1 => String::new(),
            n => format!(" and {} more", n - 1),
        };
        let tags = match self.untagged {
            0 => String::new(),
            1 => ", 1 tagged file untagged".to_string(),
            n => format!(", {n} tagged files untagged"),
        };
        Some(format!(
            "Mounts changed: dropped what was read of {}{more}{tags}",
            first.display()
        ))
    }
}

/// The refusal of a writing command while the mount list cannot be read.
pub const MOUNTS_UNREADABLE: &str =
    "Not done: the mount list cannot be read (/proc/self/mountinfo; /proc not mounted?)";

/// Arena-based directory tree. Directory ids are never reused: a directory
/// that vanishes on a relog is detached (see [`Tree::is_attached`]) and
/// emptied, its id stays valid but lists nothing.
#[derive(Debug)]
pub struct Tree {
    /// The path of every directory without a parent (the tops of the
    /// drives, and former tops), by id.
    top_paths: HashMap<DirId, PathBuf>,
    /// The logged drives in the order they were logged: their topmost
    /// directories. Never empty. No directory belongs to two of them.
    drives: Vec<DirId>,
    /// Index into `drives` of the current drive (see [`Tree::root`]).
    current: usize,
    /// The mount points: boundaries between drives.
    mounts: Mounts,
    /// The last change of the mount list not yet reported.
    mount_note: Option<MountChange>,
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

/// A snapshot, e.g. to show the lists while the tree itself is out on a job.
/// The recorded errors keep their kind and text only.
impl Clone for Tree {
    fn clone(&self) -> Tree {
        Tree {
            top_paths: self.top_paths.clone(),
            drives: self.drives.clone(),
            current: self.current,
            mounts: self.mounts.clone(),
            mount_note: self.mount_note.clone(),
            dirs: self.dirs.clone(),
            errors: (self.errors.iter())
                .map(|(p, e)| (p.clone(), io::Error::new(e.kind(), e.to_string())))
                .collect(),
            structure_generation: self.structure_generation,
            tag_generation: self.tag_generation,
            tag_side: self.tag_side,
            hide_hidden: self.hide_hidden,
        }
    }
}

impl Tree {
    /// Creates a tree containing only the (not yet logged) root directory.
    pub fn new(root: PathBuf) -> Tree {
        Tree::with_mounts(root, Mounts::system())
    }

    /// [`Tree::new`] with the mount list `mounts`.
    pub fn with_mounts(root: PathBuf, mounts: Mounts) -> Tree {
        let name = top_name(&root);
        Tree {
            top_paths: HashMap::from([(DirId(0), root)]),
            drives: vec![DirId(0)],
            current: 0,
            mounts,
            mount_note: None,
            dirs: vec![Dir {
                name,
                parent: None,
                children: Vec::new(),
                files: Vec::new(),
                logged: false,
                collapsed: false,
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

    /// A tree that does not come from the disk (the members of an
    /// archive): one drive whose top has the path `top`, built from
    /// `dirs`. `dirs[0]` is the top (its name and parent are ignored: the
    /// name is the last component of `top`); every other entry names its
    /// parent by an index smaller than its own (an invalid one hangs it
    /// below the top). Every directory counts as logged, so nothing ever
    /// reads the disk for it; the mount list is empty and never changes,
    /// so nothing is ever dropped or joined by a mount change.
    ///
    /// The caller guarantees that the names within one directory are
    /// unique among its files and subdirectories together; children and
    /// files are sorted by name here.
    pub fn synthetic(top: PathBuf, dirs: Vec<SyntheticDir>) -> Tree {
        let mut tree = Tree::with_mounts(top, Mounts::fixed(Vec::new()));
        let mut it = dirs.into_iter();
        if let Some(first) = it.next() {
            let root = &mut tree.dirs[0];
            root.mode = first.mode;
            root.files = first.files;
        }
        tree.dirs[0].logged = true;
        for d in it {
            let n = tree.dirs.len();
            let parent = d.parent.filter(|&p| p < n).unwrap_or(0);
            tree.dirs.push(Dir {
                name: d.name,
                parent: Some(DirId(parent as u32)),
                children: Vec::new(),
                files: d.files,
                logged: true,
                collapsed: false,
                mode: d.mode,
                missed: Missed::Nothing,
            });
            tree.dirs[parent].children.push(DirId(n as u32));
        }
        for i in 0..tree.dirs.len() {
            let mut children = std::mem::take(&mut tree.dirs[i].children);
            children.sort_by(|a, b| {
                tree.dirs[a.0 as usize]
                    .name
                    .cmp(&tree.dirs[b.0 as usize].name)
            });
            let dir = &mut tree.dirs[i];
            dir.children = children;
            dir.files.sort_by(|a, b| a.name.cmp(&b.name));
        }
        tree.structure_generation += 1;
        tree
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

    /// True if `d` is collapsed: the Directory Window shows nothing below it.
    pub fn is_collapsed(&self, d: DirId) -> bool {
        self.dirs[d.0 as usize].collapsed
    }

    /// Collapses or expands `d`. Nothing is released, so no generation
    /// changes: lists, tags and statistics stay as they are.
    pub fn set_collapsed(&mut self, d: DirId, on: bool) {
        self.dirs[d.0 as usize].collapsed = on;
    }

    /// Expands `d` and every directory below it.
    pub fn expand_branch(&mut self, d: DirId) {
        let mut stack = vec![d];
        while let Some(d) = stack.pop() {
            let dir = &mut self.dirs[d.0 as usize];
            dir.collapsed = false;
            stack.extend_from_slice(&dir.children);
        }
    }

    /// Expands every directory above `d`, so that `d` is shown.
    pub fn reveal(&mut self, mut d: DirId) {
        while let Some(p) = self.parent(d) {
            self.set_collapsed(p, false);
            d = p;
        }
    }

    /// `d`, or the collapsed directory above it that hides it (the
    /// topmost one).
    pub fn nearest_shown(&self, d: DirId) -> DirId {
        let (mut shown, mut cur) = (d, d);
        while let Some(p) = self.parent(cur) {
            if self.is_collapsed(p) {
                shown = p;
            }
            cur = p;
        }
        shown
    }

    /// The children the Directory Window lists: the visible ones, none if
    /// `d` is collapsed.
    pub fn shown_children(&self, d: DirId) -> impl DoubleEndedIterator<Item = DirId> + '_ {
        (!self.is_collapsed(d))
            .then(|| self.visible_children(d))
            .into_iter()
            .flatten()
    }

    /// The directories of the drive of `top` the Directory Window lists, in
    /// display order.
    pub fn shown_dirs_of(&self, top: DirId) -> Vec<DirId> {
        let mut out = Vec::new();
        let mut stack = vec![top];
        while let Some(d) = stack.pop() {
            out.push(d);
            stack.extend(self.shown_children(d).rev());
        }
        out
    }

    /// Releases (unlogs) `d`: its files and tags are dropped and the whole
    /// branch below it leaves the tree (`-`, manual 1.1).
    pub fn release(&mut self, d: DirId) {
        self.structure_generation += 1;
        let dir = &mut self.dirs[d.0 as usize];
        dir.files = Vec::new();
        dir.logged = false;
        dir.collapsed = false;
        let old = std::mem::take(&mut dir.children);
        self.clear_detached(&old, &[]);
    }

    /// The topmost directory of the current drive.
    pub fn root(&self) -> DirId {
        self.drives[self.current]
    }

    /// Makes the parent of the current drive's topmost directory its new
    /// top, logged one level, with the tree so far below it (ids, files
    /// and tags stay). Drives below the new top in the same mounted area
    /// become part of it. False at `/` and at a mount point.
    pub fn raise_root(&mut self) -> bool {
        self.raise_drive(self.root(), true).is_some()
    }

    /// True if raising the drive of `top` would take in another drive.
    pub fn raise_takes_drive(&self, top: DirId) -> bool {
        let Some(parent) = self.path(top).parent().map(Path::to_owned) else {
            return false;
        };
        let Some(base) = self.real_of(&parent) else {
            return false;
        };
        self.drives
            .iter()
            .filter(|&&t| t != top)
            .any(|&t| self.absorbable(&base, t).is_some())
    }

    /// [`Tree::raise_root`] for the drive whose top is `top`; with
    /// `absorb` false it refuses (`None`) where it would take in another
    /// drive. The new top.
    pub fn raise_drive(&mut self, top: DirId, absorb: bool) -> Option<DirId> {
        let i = self.drives.iter().position(|&t| t == top)?;
        let old_path = self.path(top);
        let parent = old_path.parent().map(Path::to_owned)?;
        if let Some(real) = self.real_of(&old_path) {
            if self.mounts.is_mount(&real) {
                return None;
            }
        }
        if !absorb && self.raise_takes_drive(top) {
            return None;
        }
        let old = top;
        let new = DirId(self.dirs.len() as u32);
        self.dirs.push(Dir {
            name: top_name(&parent),
            parent: None,
            children: Vec::new(),
            files: Vec::new(),
            logged: false,
            collapsed: false,
            mode: 0,
            missed: Missed::Nothing,
        });
        self.top_paths.insert(new, parent);
        self.drives[i] = new;
        self.dirs[old.0 as usize].parent = Some(new);
        // An unreadable parent stays unlogged and lists only the old root.
        let _ = log_dir(
            self,
            new,
            false,
            &LogOptions::default(),
            &CancelToken::default(),
            &mut |_| {},
        );
        // The listing made a fresh entry for the old root: put it back.
        let old_name = self.dirs[old.0 as usize].name.clone();
        let mut children = std::mem::take(&mut self.dirs[new.0 as usize].children);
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
        self.dirs[new.0 as usize].children = children;
        self.absorb_into(new);
        Some(self.top_of(new))
    }

    // -- drives -------------------------------------------------------------

    /// The logged drives in the order they were logged: their topmost
    /// directories.
    pub fn drives(&self) -> &[DirId] {
        &self.drives
    }

    /// The topmost directory above `d` (`d` itself for a top).
    pub fn top_of(&self, d: DirId) -> DirId {
        let mut cur = d;
        while let Some(p) = self.parent(cur) {
            cur = p;
        }
        cur
    }

    /// The drive `d` belongs to (its top), if it is attached.
    pub fn drive_of(&self, d: DirId) -> Option<DirId> {
        if d.0 as usize >= self.dirs.len() {
            return None;
        }
        let top = self.top_of(d);
        self.drives.contains(&top).then_some(top)
    }

    /// Makes the drive whose top is `top` the current one (see
    /// [`Tree::root`]). False if it is no drive.
    pub fn set_current_drive(&mut self, top: DirId) -> bool {
        match self.drives.iter().position(|&t| t == top) {
            Some(i) => {
                self.current = i;
                true
            }
            None => false,
        }
    }

    /// Adds a drive at `path` (a real path, not yet logged) after the
    /// others and returns its top. Drives below it in the same mounted
    /// area become part of it, with their ids, logged state and tags. The
    /// caller makes sure that no drive holds `path` already (see
    /// [`Tree::drive_for`]). The current drive stays current unless it was
    /// taken in.
    pub fn add_drive(&mut self, path: PathBuf) -> DirId {
        self.structure_generation += 1;
        let top = DirId(self.dirs.len() as u32);
        let mode = if self.mounts.is_remote(&path) {
            0
        } else {
            fs::metadata(&path).map_or(0, |m| m.mode())
        };
        self.dirs.push(Dir {
            name: top_name(&path),
            parent: None,
            children: Vec::new(),
            files: Vec::new(),
            logged: false,
            collapsed: false,
            mode,
            missed: Missed::Nothing,
        });
        self.top_paths.insert(top, path);
        self.drives.push(top);
        self.absorb_into(top);
        top
    }

    /// Takes the drive whose top is `top` out of the tree with everything
    /// logged of it. False for the last drive and for what is no drive. The
    /// drive after it (or the one before, for the last) becomes current
    /// if it was the current one.
    pub fn release_drive(&mut self, top: DirId) -> bool {
        if self.drives.len() < 2 {
            return false;
        }
        let Some(i) = self.drives.iter().position(|&t| t == top) else {
            return false;
        };
        let cur = self.root();
        self.structure_generation += 1;
        self.drives.remove(i);
        self.clear_detached(&[top], &[]);
        self.dirs[top.0 as usize].logged = false;
        self.current = if cur == top {
            i.min(self.drives.len() - 1)
        } else {
            self.drives.iter().position(|&t| t == cur).unwrap_or(0)
        };
        true
    }

    /// Number of files of the drive of `top` tagged on either side.
    pub fn drive_tagged(&self, top: DirId) -> usize {
        let mut n = 0;
        let mut stack = vec![top];
        while let Some(d) = stack.pop() {
            n += self.files(d).iter().filter(|f| f.tags != 0).count();
            stack.extend(self.children(d).iter().copied());
        }
        n
    }

    /// The drive holding the directory at the real path `real` and the
    /// names leading from its top down to it: a drive whose top contains it
    /// with no mount point on the way. The current drive is tried first.
    pub fn drive_for(&self, real: &Path) -> Option<(DirId, PathBuf)> {
        self.drive_order().into_iter().find_map(|t| {
            let top = self.real_of(&self.path(t))?;
            let rel = real.strip_prefix(&top).ok()?;
            (!self.mounts.boundary_between(&top, real)).then(|| (t, rel.to_owned()))
        })
    }

    /// True if `d` is a mount point inside a drive: shown there, but its
    /// content belongs to a drive of its own and is never read here.
    pub fn is_door(&self, d: DirId) -> bool {
        self.parent(d).is_some() && self.mounts.is_mount(&self.path(d))
    }

    /// The mount list.
    pub fn mounts(&self) -> &Mounts {
        &self.mounts
    }

    /// Uses the mount list `mounts` (see [`Tree::reload_mounts`]).
    pub fn set_mounts(&mut self, mounts: Mounts) {
        self.structure_generation += 1;
        self.mounts = mounts;
        self.mounts_changed();
    }

    /// Reads the mount list again. What was read at, below or above a mount
    /// point that came, went or has something else mounted now belongs to
    /// another filesystem: it is dropped (tags included), whole drives whose
    /// top lies there are released (the last drive stays, emptied). Then a
    /// drive no longer separated from the one around it by a mount point
    /// becomes part of it, so no directory is in two drives. Returns what
    /// changed (empty if nothing did); the same is kept for
    /// [`Tree::take_mount_note`].
    pub fn reload_mounts(&mut self) -> MountChange {
        let changed = self.mounts.reload();
        if changed.is_empty() {
            return MountChange::default();
        }
        let mut change = MountChange {
            changed: changed.clone(),
            ..MountChange::default()
        };
        for m in &changed {
            // Drives at or below the changed point.
            for t in self.drives.clone() {
                let top = self.path(t);
                let real = self.real_of(&top).unwrap_or_else(|| top.clone());
                if !(top.starts_with(m) || real.starts_with(m)) {
                    continue;
                }
                change.untagged += self.drive_tagged(t);
                change.dropped.push(top);
                if !self.release_drive(t) {
                    self.release(t);
                }
            }
            // A directory at the changed point inside a drive.
            let hit = self
                .drives
                .clone()
                .into_iter()
                .find_map(|t| self.find_lexical(t, &self.path(t), m));
            if let Some(d) = hit {
                if self.is_logged(d) || !self.children(d).is_empty() {
                    change.untagged += self.drive_tagged(d);
                    change.dropped.push(self.path(d));
                    self.release(d);
                }
            }
        }
        change.dropped.sort();
        change.dropped.dedup();
        self.mounts_changed();
        self.mount_note = Some(change.clone());
        change
    }

    /// [`Tree::reload_mounts`] before writing at `paths`: the refusal if a
    /// mount at, above or below one of them changed (since the command was
    /// given, what is there may be another filesystem).
    ///
    /// Also the refusal if the mount list cannot be read (no `/proc`): then
    /// no change could be seen, so nothing is written at all.
    pub fn reload_mounts_for(&mut self, paths: &[PathBuf]) -> Option<String> {
        let why = self.reload_mounts_for_reading(paths);
        if why.is_none() && !self.mounts.readable() {
            return Some(MOUNTS_UNREADABLE.to_string());
        }
        why
    }

    /// [`Tree::reload_mounts_for`] for a command that only reads at `paths`
    /// (Compare, Search): an unreadable mount list is no refusal there.
    pub fn reload_mounts_for_reading(&mut self, paths: &[PathBuf]) -> Option<String> {
        let mut all: Vec<PathBuf> = paths.to_vec();
        all.extend(paths.iter().map(|p| self.mounts.real_as_far_as_possible(p)));
        let change = self.reload_mounts();
        let m = crate::mounts::touches(&change.changed, &all)?;
        Some(format!(
            "Not done: the mount at {} changed since the command was given",
            m.display()
        ))
    }

    /// Takes the mount list as it is now for what the tree was read under,
    /// dropping nothing. Only for the start, when the front end has just
    /// learnt the identities of the shares.
    pub fn accept_mounts(&mut self) {
        self.mounts.reload();
    }

    /// What the last [`Tree::reload_mounts`] that found a change did, once.
    pub fn take_mount_note(&mut self) -> Option<MountChange> {
        self.mount_note.take()
    }

    /// Brings the drives in line with the mount list. Changes the
    /// structure generation only where it drops or joins something.
    fn mounts_changed(&mut self) {
        let points: Vec<PathBuf> = self.mounts.points().map(Path::to_owned).collect();
        for m in points {
            let hit = self
                .drives
                .clone()
                .into_iter()
                .find_map(|t| self.find_lexical(t, &self.path(t), &m));
            if let Some(d) = hit {
                if self.parent(d).is_some() && (self.is_logged(d) || !self.children(d).is_empty()) {
                    self.release(d);
                }
            }
        }
        loop {
            let before = self.drives.len();
            for t in self.drives.clone() {
                if self.drives.contains(&t) {
                    self.absorb_into(t);
                }
            }
            if self.drives.len() == before {
                break;
            }
        }
    }

    /// The real path of drive `t`'s top relative to `base` if the drive
    /// lies strictly inside `base` with no mount point on the way.
    fn absorbable(&self, base: &Path, t: DirId) -> Option<PathBuf> {
        let real = self.real_of(&self.path(t))?;
        let rel = real.strip_prefix(base).ok()?;
        if rel.as_os_str().is_empty() || self.mounts.boundary_between(base, &real) {
            return None;
        }
        Some(rel.to_owned())
    }

    /// Makes every other drive inside the drive of `top` (same mounted
    /// area) a part of it, in place of the directory of its name.
    fn absorb_into(&mut self, top: DirId) {
        let Some(base) = self.real_of(&self.path(top)) else {
            return;
        };
        let others: Vec<(DirId, PathBuf)> = self
            .drives
            .iter()
            .filter(|&&t| t != top)
            .filter_map(|&t| Some((t, self.absorbable(&base, t)?)))
            .collect();
        for (t, rel) in others {
            let names: Vec<OsString> = rel.iter().map(OsStr::to_owned).collect();
            let Some((last, way)) = names.split_last() else {
                continue;
            };
            let mut cur = top;
            for name in way {
                cur = match self
                    .children(cur)
                    .iter()
                    .copied()
                    .find(|&c| self.dir_name(c) == name)
                {
                    Some(c) => c,
                    None => self.add_unlogged_child(cur, name),
                };
            }
            let current = self.root();
            self.structure_generation += 1;
            self.drives.retain(|&d| d != t);
            self.dirs[t.0 as usize].name = last.clone();
            self.adopt_dir(t, cur);
            let keep = if current == t { top } else { current };
            self.current = self.drives.iter().position(|&d| d == keep).unwrap_or(0);
        }
    }

    /// The shown directories of the drive of `top` in display order.
    pub fn visible_dirs_of(&self, top: DirId) -> Vec<DirId> {
        let mut out = Vec::new();
        let mut stack = vec![top];
        while let Some(d) = stack.pop() {
            out.push(d);
            stack.extend(self.visible_children(d).rev());
        }
        out
    }

    /// The shown directories of all drives, drive after drive.
    pub fn visible_dirs_all(&self) -> Vec<DirId> {
        self.drives
            .iter()
            .flat_map(|&t| self.visible_dirs_of(t))
            .collect()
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

    /// The entry `name` of `d` (the file lists are sorted by name).
    pub(crate) fn file_named(&self, d: DirId, name: &OsStr) -> Option<&FileEntry> {
        let files = self.files(d);
        let i = files
            .binary_search_by(|f| f.name.as_os_str().cmp(name))
            .ok()?;
        Some(&files[i])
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
            None => fs::metadata(self.path(d)).is_ok_and(|m| m.is_dir()),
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
            None => fs::metadata(self.path(d)),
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
        if self.is_door(d) {
            return;
        }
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
            self.set_children(d, kept);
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
        let mut path = self.top_paths.get(&cur).cloned().unwrap_or_default();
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
        let order = self.drive_order();
        if let Some(d) = order
            .iter()
            .find_map(|&t| self.find_lexical(t, &self.path(t), path))
        {
            return Some(d);
        }
        let real = self.real_of(path)?;
        order.iter().find_map(|&t| {
            let top = self.real_of(&self.path(t))?;
            self.find_lexical(t, &top, &real)
        })
    }

    /// The real path of `path` (links resolved); on a network filesystem
    /// `path` as it is, as resolving it there may block for long (see
    /// [`Mounts::is_remote`]).
    pub fn real_of(&self, path: &Path) -> Option<PathBuf> {
        if self.mounts.is_remote(path) {
            Some(path.to_owned())
        } else {
            fs::canonicalize(path).ok()
        }
    }

    /// The drives, the current one first.
    fn drive_order(&self) -> Vec<DirId> {
        let mut v = vec![self.root()];
        v.extend(self.drives.iter().copied().filter(|&t| t != self.root()));
        v
    }

    fn find_lexical(&self, top: DirId, root: &Path, path: &Path) -> Option<DirId> {
        let rel = path.strip_prefix(root).ok()?;
        let mut cur = top;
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
        let former = self.top_of(old);
        let Some(i) = self.drives.iter().position(|&t| t == former) else {
            return;
        };
        self.dirs[parent.0 as usize].children.retain(|c| *c != old);
        self.dirs[old.0 as usize].parent = None;
        self.drives[i] = old;
        self.top_paths.insert(old, path);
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
            if self.is_door(dst) {
                // A mount point's content belongs to a drive of its own.
                continue;
            }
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
            self.set_children(dst, children);
        }
        self.errors.append(&mut sub.errors);
        self.structure_generation += 1;
    }

    /// Like [`Tree::graft`] for `sub`, a log of one level of `at`: the
    /// files and the list of subdirectories of `at` are replaced, but what
    /// is known below the subdirectories stays (as [`log_dir`] without
    /// recursion does). New subdirectories are unlogged.
    pub fn graft_level(&mut self, at: DirId, mut sub: Tree) {
        if self.is_door(at) {
            return;
        }
        self.structure_generation += 1;
        let path = self.path(at);
        let src = sub.root();
        let subdirs: Vec<(OsString, u32)> = (sub.dirs[src.0 as usize].children.iter())
            .map(|c| {
                let d = &sub.dirs[c.0 as usize];
                (d.name.clone(), d.mode)
            })
            .collect();
        let s = &mut sub.dirs[src.0 as usize];
        let mut new = Listing {
            files: std::mem::take(&mut s.files),
            subdirs,
            missed: std::mem::take(&mut s.missed),
            logged: None,
        };
        let (logged, mode) = (s.logged, s.mode);
        let old_files = std::mem::take(&mut self.dirs[at.0 as usize].files);
        let tags: HashMap<OsString, u8> = old_files
            .iter()
            .filter(|f| f.tags != 0)
            .map(|f| (f.name.clone(), f.tags))
            .collect();
        keep_missed_files(&path, old_files, &mut new);
        for f in &mut new.files {
            f.tags = tags.get(&f.name).copied().unwrap_or(f.tags);
        }
        self.dirs[at.0 as usize].files = new.files;
        let unlisted = matches!(new.missed, Missed::Everything);
        self.dirs[at.0 as usize].logged = logged || (unlisted && self.dirs[at.0 as usize].logged);
        if mode != 0 {
            self.dirs[at.0 as usize].mode = mode;
        }
        let old = std::mem::take(&mut self.dirs[at.0 as usize].children);
        let mut children = Vec::with_capacity(new.subdirs.len());
        for (name, mode) in new.subdirs {
            let id = old
                .iter()
                .copied()
                .find(|c| self.dir_name(*c) == name)
                .unwrap_or_else(|| self.add_dir(name, at));
            if mode != 0 {
                self.dirs[id.0 as usize].mode = mode;
            }
            children.push(id);
        }
        self.keep_missed_children(&path, &old, &new.missed, &mut children);
        self.clear_detached(&old, &children);
        self.set_children(at, children);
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
        self.drives.contains(&cur)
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
        let mut stack: Vec<DirId> = self.drives.iter().rev().copied().collect();
        while let Some(d) = stack.pop() {
            out.push(d);
            stack.extend(self.children(d).iter().rev().copied());
        }
        out
    }

    /// The subdirectories of `d` as last listed. With none left there is
    /// nothing to collapse: later ones are not to be hidden unasked.
    fn set_children(&mut self, d: DirId, children: Vec<DirId>) {
        let dir = &mut self.dirs[d.0 as usize];
        dir.collapsed &= !children.is_empty();
        dir.children = children;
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
            collapsed: false,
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
    ///
    /// The program never sets it. If it ever did, the file commands that
    /// reach files without following links below the drive top (Copy,
    /// Move, Delete, Rename, Attributes, New date; `crate::listed`) would
    /// refuse every file below such a link as changed since it was logged.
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
    if cancel.is_cancelled() || tree.is_door(dir) {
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
    tree.set_children(dir, children.clone());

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
                    // See `LogOptions::follow_symlinks`: the guarded file
                    // commands refuse what is listed below this link.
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
                        id: (meta.dev(), meta.ino()),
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

/// Logs one level of `d` into a tree of its own and installs it with
/// [`Tree::graft_level`], as a background log does: what is known below
/// the subdirectories of `d` stays.
pub fn relog_level(tree: &mut Tree, d: DirId) {
    let mut sub = Tree::with_mounts(tree.path(d), tree.mounts().clone());
    let top = sub.root();
    let _ = log_dir(
        &mut sub,
        top,
        false,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    );
    tree.graft_level(d, sub);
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
