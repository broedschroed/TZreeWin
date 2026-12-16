// SPDX-License-Identifier: GPL-3.0-or-later

//! File window views (Normal, Branch, Showall, Global), sorting and
//! statistics (manual sections 1.2, 1.6 and the Alt-Sort command).

use std::cmp::Ordering;

use crate::filter::Filter;
use crate::tree::{DirId, FileEntry, Tree};

/// Width of the extension column of the file windows, the dot included.
pub const EXT_DEFAULT: usize = 6;
/// The widest extension column.
pub const EXT_MAX: usize = 24;

/// Which files a file window lists (manual 1.2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    /// Only the current directory.
    Normal,
    /// The current directory and all its logged subdirectories.
    Branch,
    /// All logged files of the disk (v1: the whole tree).
    Showall,
    /// Every logged file of every logged drive (v1: the one tree).
    Global,
}

/// How much a file window says about a file (Alt-F, "Alt-File display").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisplayMode {
    /// Name, size, date and time.
    #[default]
    Standard,
    /// Name, attributes, size, date and time.
    Attributes,
    /// The name alone, over the whole width.
    LongName,
}

impl DisplayMode {
    /// The format Alt-F switches to.
    pub fn next(self) -> DisplayMode {
        match self {
            DisplayMode::Standard => DisplayMode::Attributes,
            DisplayMode::Attributes => DisplayMode::LongName,
            DisplayMode::LongName => DisplayMode::Standard,
        }
    }
}

/// Sort criteria (manual: Alt-Sort).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    /// Name, then extension.
    Name,
    /// Extension, then name.
    Extension,
    /// Size, then name, extension.
    Size,
    /// Modification time, then name, extension.
    Date,
    /// File mode bits, then name, extension.
    Attr,
    /// Directory path, then name, extension.
    Dir,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub key: SortKey,
    pub ascending: bool,
}

/// Reference to a file: directory plus index into `Tree::files(dir)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileRef {
    pub dir: DirId,
    pub idx: usize,
}

/// Totals over a list of files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    pub files: usize,
    pub bytes: u64,
    pub tagged: usize,
    pub tagged_bytes: u64,
    /// Number of distinct directories contributing files.
    pub dirs: usize,
}

/// Directories shown by a window, in DFS order (attached directories only).
pub(crate) fn visit_dirs(tree: &Tree, kind: WindowKind, cur: DirId) -> Vec<DirId> {
    match kind {
        WindowKind::Normal => vec![cur],
        // Showall: the drive of `cur`; Global: all drives.
        WindowKind::Showall => tree.visible_dirs_of(tree.top_of(cur)),
        WindowKind::Global => tree.visible_dirs_all(),
        WindowKind::Branch => {
            let mut out = Vec::new();
            let mut stack = vec![cur];
            while let Some(d) = stack.pop() {
                out.push(d);
                stack.extend(tree.visible_children(d).rev());
            }
            out
        }
    }
}

/// Per-directory data computed once: path prefix lengths (in chars, including
/// the trailing separator) for the filter's `F` and `R` specs.
struct DirInfo {
    id: DirId,
    full_prefix: usize,
    rel_prefix: usize,
    /// Rank of the directory path (case-insensitive, component-wise).
    rank: u32,
}

fn dir_infos(tree: &Tree, dirs: &[DirId]) -> Vec<DirInfo> {
    let mut keyed: Vec<(Vec<String>, usize)> = Vec::with_capacity(dirs.len());
    let mut infos: Vec<DirInfo> = Vec::with_capacity(dirs.len());
    for (i, &d) in dirs.iter().enumerate() {
        let path = tree.path(d);
        let (full_prefix, rel_prefix) = path_prefixes(tree, d);
        let comps = path
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect();
        keyed.push((comps, i));
        infos.push(DirInfo {
            id: d,
            full_prefix,
            rel_prefix,
            rank: 0,
        });
    }
    keyed.sort();
    for (rank, (_, i)) in keyed.into_iter().enumerate() {
        infos[i].rank = rank as u32;
    }
    infos
}

/// Full and root-relative path prefix lengths of `d` in characters,
/// including the trailing separator (for `F` and `R` length specs).
fn path_prefixes(tree: &Tree, d: DirId) -> (usize, usize) {
    let path = tree.path(d);
    let s = path.to_string_lossy();
    let full_prefix = s.chars().count() + usize::from(!s.ends_with('/'));
    let mut rel_prefix = 0;
    let mut cur = d;
    while let Some(p) = tree.parent(cur) {
        rel_prefix += tree.dir_name(cur).to_string_lossy().chars().count() + 1;
        cur = p;
    }
    (full_prefix, rel_prefix)
}

/// Splits a file name before its last dot: the extension keeps the dot and
/// is empty without one (a leading dot does not start an extension).
pub fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    }
}

/// [`split_extension`] without the dot, as the sort orders compare it.
fn split_ext(name: &str) -> (&str, &str) {
    let (stem, ext) = split_extension(name);
    (stem, ext.strip_prefix('.').unwrap_or(ext))
}

/// Case-insensitive comparison without allocating.
fn cmp_ci(a: &str, b: &str) -> Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

fn cmp_name_ext(a: &FileEntry, b: &FileEntry) -> Ordering {
    let (la, lb) = (a.name.to_string_lossy(), b.name.to_string_lossy());
    let ((an, ae), (bn, be)) = (split_ext(&la), split_ext(&lb));
    cmp_ci(an, bn).then_with(|| cmp_ci(ae, be))
}

fn cmp_ext_name(a: &FileEntry, b: &FileEntry) -> Ordering {
    let (la, lb) = (a.name.to_string_lossy(), b.name.to_string_lossy());
    let ((an, ae), (bn, be)) = (split_ext(&la), split_ext(&lb));
    cmp_ci(ae, be).then_with(|| cmp_ci(an, bn))
}

/// Lists, filters and sorts the files for a window.
///
/// `Branch` follows the manual (1.2.2): the current directory plus all its
/// logged subdirectories. `Showall` lists every logged file of the drive of
/// `cur`, `Global` those of all drives.
pub fn collect_files(
    tree: &Tree,
    kind: WindowKind,
    cur: DirId,
    f: &Filter,
    tags_only: bool,
    sort: Sort,
) -> Vec<FileRef> {
    let dirs = visit_dirs(tree, kind, cur);
    let infos = dir_infos(tree, &dirs);
    let needs_len = f.needs_path_lengths();
    let mut items: Vec<(u32, FileRef)> = Vec::new();
    for info in &infos {
        for (idx, e) in tree.files(info.id).iter().enumerate() {
            if !tree.shows_file(e) || tags_only && !tree.is_tagged(e) {
                continue;
            }
            let n = if needs_len {
                e.name.to_string_lossy().chars().count()
            } else {
                0
            };
            if f.matches_with(e, info.full_prefix + n, info.rel_prefix + n) {
                items.push((info.rank, FileRef { dir: info.id, idx }));
            }
        }
    }
    sort_ranked(tree, &mut items, sort);
    items.into_iter().map(|(_, r)| r).collect()
}

/// Sorts `refs` (valid references) in the order [`collect_files`] would
/// list them with `sort`.
pub fn sort_files(tree: &Tree, refs: &mut Vec<FileRef>, sort: Sort) {
    let mut dirs: Vec<DirId> = refs.iter().map(|r| r.dir).collect();
    dirs.sort_unstable_by_key(|d| d.0);
    dirs.dedup();
    let ranks: std::collections::HashMap<DirId, u32> = dir_infos(tree, &dirs)
        .into_iter()
        .map(|i| (i.id, i.rank))
        .collect();
    let mut items: Vec<(u32, FileRef)> = refs.iter().map(|r| (ranks[&r.dir], *r)).collect();
    sort_ranked(tree, &mut items, sort);
    *refs = items.into_iter().map(|(_, r)| r).collect();
}

/// The sort of the file windows on `(rank of the directory path, file)`.
fn sort_ranked(tree: &Tree, items: &mut [(u32, FileRef)], sort: Sort) {
    let entry = |r: &FileRef| &tree.files(r.dir)[r.idx];
    items.sort_by(|(ra, a), (rb, b)| {
        let (ea, eb) = (entry(a), entry(b));
        let key = match sort.key {
            SortKey::Name => cmp_name_ext(ea, eb),
            SortKey::Extension => cmp_ext_name(ea, eb),
            SortKey::Size => ea.size.cmp(&eb.size).then_with(|| cmp_name_ext(ea, eb)),
            SortKey::Date => ea.mtime.cmp(&eb.mtime).then_with(|| cmp_name_ext(ea, eb)),
            SortKey::Attr => ea.mode.cmp(&eb.mode).then_with(|| cmp_name_ext(ea, eb)),
            SortKey::Dir => ra.cmp(rb).then_with(|| cmp_name_ext(ea, eb)),
        };
        let key = if sort.ascending { key } else { key.reverse() };
        // Final levels (manual): directory path, then a deterministic
        // byte-order tie-break, then position.
        key.then_with(|| ra.cmp(rb))
            .then_with(|| ea.name.cmp(&eb.name))
            .then_with(|| a.idx.cmp(&b.idx))
    });
}

/// Totals for the listed files.
pub fn stats(tree: &Tree, refs: &[FileRef]) -> Stats {
    let mut s = Stats::default();
    let mut seen = vec![false; tree.dir_count()];
    for r in refs {
        let e = &tree.files(r.dir)[r.idx];
        s.files += 1;
        s.bytes = s.bytes.saturating_add(e.size);
        if tree.is_tagged(e) {
            s.tagged += 1;
            s.tagged_bytes = s.tagged_bytes.saturating_add(e.size);
        }
        let d = r.dir.0 as usize;
        if !seen[d] {
            seen[d] = true;
            s.dirs += 1;
        }
    }
    s
}

/// Totals of a window's scope in one pass without collecting or sorting:
/// `(all files, files matching f)`, both limited to tagged files if
/// `tags_only`. Equal to [`stats`] over [`collect_files`] with
/// [`Filter::all`] and with `f`.
pub fn stats_for(
    tree: &Tree,
    kind: WindowKind,
    cur: DirId,
    f: &Filter,
    tags_only: bool,
) -> (Stats, Stats) {
    let mut total = Stats::default();
    let mut matching = Stats::default();
    let match_all = f.is_default();
    let needs_len = f.needs_path_lengths();
    let mut visit = |d: DirId| {
        let (full_prefix, rel_prefix) = if needs_len {
            path_prefixes(tree, d)
        } else {
            (0, 0)
        };
        let (mut any_total, mut any_match) = (false, false);
        for e in tree.files(d) {
            if !tree.shows_file(e) || tags_only && !tree.is_tagged(e) {
                continue;
            }
            add(&mut total, e, tree.is_tagged(e));
            any_total = true;
            let ok = match_all || {
                let n = if needs_len {
                    e.name.to_string_lossy().chars().count()
                } else {
                    0
                };
                f.matches_with(e, full_prefix + n, rel_prefix + n)
            };
            if ok {
                add(&mut matching, e, tree.is_tagged(e));
                any_match = true;
            }
        }
        total.dirs += usize::from(any_total);
        matching.dirs += usize::from(any_match);
    };
    match kind {
        WindowKind::Normal => visit(cur),
        WindowKind::Showall => {
            (tree.visible_dirs_of(tree.top_of(cur)).into_iter()).for_each(&mut visit);
        }
        WindowKind::Global => {
            tree.visible_dirs_all().into_iter().for_each(&mut visit);
        }
        WindowKind::Branch => {
            let mut stack = vec![cur];
            while let Some(d) = stack.pop() {
                visit(d);
                stack.extend(tree.visible_children(d));
            }
        }
    }
    (total, matching)
}

fn add(s: &mut Stats, e: &FileEntry, tagged: bool) {
    s.files += 1;
    s.bytes = s.bytes.saturating_add(e.size);
    if tagged {
        s.tagged += 1;
        s.tagged_bytes = s.tagged_bytes.saturating_add(e.size);
    }
}
