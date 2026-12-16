// SPDX-License-Identifier: GPL-3.0-or-later

//! Compare: which files of a first list match a second list by name, size,
//! date and content.
//!
//! Each item of the first list has at most one partner in the second: the
//! first item there, in listing order, whose name is equal (as bytes, or
//! case-folded when the case option is off, see [`name_key`]). The partner
//! is found through a hash map of the second list's names.
//!
//! The criteria combine as follows: Identical, Unique, Newer, Older and
//! Size with "or"; Binary with "and" to Identical, Newer, Older and Size
//! (or on its own, if none of these is chosen), and with "or" to Unique.
//! An item without a partner matches only Unique.
//!
//! Times are compared to the full precision of [`SystemTime`]; a
//! [`Tolerance`] lets small or one-hour differences count as equal, see
//! [`ignore_time_difference`].
//!
//! Contents are read (never written) in blocks of 64 KiB with the cancel
//! token checked before each block. Files are opened with `O_NOFOLLOW`: a
//! symbolic link, a file that is not a regular file and a file that cannot
//! be opened or read all count as "different".

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::ops::{OpProgress, OpReport, Phase};
use crate::tree::{CancelToken, Tree};
use crate::view::FileRef;

/// Size of one block of a content comparison.
pub const BLOCK: usize = 64 * 1024;

/// The comparison was cancelled through its [`CancelToken`]; no partial
/// result is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Aborted;

impl fmt::Display for Aborted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("comparison aborted")
    }
}

impl std::error::Error for Aborted {}

/// What "identical" means: the same name, and optionally the same size
/// and/or date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Identical {
    Name,
    NameSize,
    NameDate,
    NameSizeDate,
}

/// The size of the first file against the size of its partner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeRule {
    Smaller,
    Larger,
    Differ,
}

/// The content of the first file against the content of its partner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryRule {
    Same,
    Different,
}

/// The chosen criteria; [`Default`] chooses none (and compares names with
/// their case).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Criteria {
    pub identical: Option<Identical>,
    /// The name has no partner in the second list.
    pub unique: bool,
    /// The first file's date is later than its partner's.
    pub newer: bool,
    /// The first file's date is earlier than its partner's.
    pub older: bool,
    pub size: Option<SizeRule>,
    pub binary: Option<BinaryRule>,
    /// Names that differ only in case are different names.
    pub case_sensitive: bool,
}

impl Default for Criteria {
    fn default() -> Self {
        Criteria {
            identical: None,
            unique: false,
            newer: false,
            older: false,
            size: None,
            binary: None,
            case_sensitive: true,
        }
    }
}

impl Criteria {
    /// No criterion is chosen (the case option is not one): nothing can
    /// match.
    pub fn is_empty(&self) -> bool {
        self.identical.is_none()
            && !self.unique
            && !self.newer
            && !self.older
            && self.size.is_none()
            && self.binary.is_none()
    }

    /// Identical, Newer, Older or Size is chosen (the criteria Binary is
    /// combined with by "and").
    fn has_partner_rule(&self) -> bool {
        self.identical.is_some() || self.newer || self.older || self.size.is_some()
    }
}

/// Which time differences count as none. [`Default`]: both off, only equal
/// times are equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tolerance {
    /// A difference of up to two seconds counts as none.
    pub two_seconds: bool,
    /// A difference of exactly one hour counts as none.
    pub one_hour: bool,
}

/// One file of a list to compare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: OsString,
    pub size: u64,
    pub mtime: SystemTime,
    /// Where its content is read from (for Binary only).
    pub path: PathBuf,
}

/// Whether the times `a` and `b` count as equal under `tol`.
///
/// The difference is taken exactly (nanoseconds, either sign, times before
/// 1970 included). They are equal if the difference is zero; with
/// `two_seconds` if it is at most 2 s; with `one_hour` if it is exactly
/// 3600 s; with both if it is within 2 s of 3600 s (3598 s to 3602 s,
/// inclusive). Bounds are inclusive and exact: 2.000000001 s is not
/// within 2 s, 3600.5 s is not one hour without `two_seconds`.
pub fn ignore_time_difference(a: SystemTime, b: SystemTime, tol: Tolerance) -> bool {
    let diff = match a.duration_since(b) {
        Ok(d) => d,
        Err(e) => e.duration(),
    };
    let two = Duration::from_secs(2);
    let hour = Duration::from_secs(3600);
    if diff.is_zero() || (tol.two_seconds && diff <= two) {
        return true;
    }
    if tol.one_hour {
        let off = diff.abs_diff(hour);
        return off.is_zero() || (tol.two_seconds && off <= two);
    }
    false
}

/// The key a name is matched by: its bytes, or when `case_sensitive` is
/// off its lower case (Unicode lower case for a valid UTF-8 name, ASCII
/// lower case of the bytes otherwise).
pub fn name_key(name: &OsStr, case_sensitive: bool) -> Vec<u8> {
    let bytes = name.as_bytes();
    if case_sensitive {
        return bytes.to_vec();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_lowercase().into_bytes(),
        Err(_) => bytes.to_ascii_lowercase(),
    }
}

/// The indices of `first` (ascending) that match `c` against `second`.
///
/// `progress` is called with the number of items of `first` done so far
/// after each one. The cancel token is checked before each item and
/// between blocks of a content read; if it is set the result is
/// [`Aborted`]. A file whose content cannot be read counts as different.
pub fn matches(
    first: &[Item],
    second: &[Item],
    c: &Criteria,
    tol: Tolerance,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(usize),
) -> Result<Vec<usize>, Aborted> {
    let mut out = Vec::new();
    if c.is_empty() {
        return Ok(out);
    }
    let mut partners: HashMap<Vec<u8>, &Item> = HashMap::with_capacity(second.len());
    for s in second {
        partners
            .entry(name_key(&s.name, c.case_sensitive))
            .or_insert(s);
    }
    for (i, f) in first.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(Aborted);
        }
        let partner = partners.get(&name_key(&f.name, c.case_sensitive)).copied();
        if item_matches(f, partner, c, tol, cancel)? {
            out.push(i);
        }
        progress(i + 1);
    }
    Ok(out)
}

fn item_matches(
    f: &Item,
    partner: Option<&Item>,
    c: &Criteria,
    tol: Tolerance,
    cancel: &CancelToken,
) -> Result<bool, Aborted> {
    let Some(p) = partner else {
        return Ok(c.unique);
    };
    let by_partner = partner_rule(f, p, c, tol);
    match c.binary {
        None => Ok(by_partner),
        Some(rule) => {
            if c.has_partner_rule() && !by_partner {
                return Ok(false);
            }
            let same = same_content(&f.path, &p.path, cancel)?;
            Ok(same == (rule == BinaryRule::Same))
        }
    }
}

/// Identical, Newer, Older and Size of `f` against its partner `p`,
/// combined with "or".
fn partner_rule(f: &Item, p: &Item, c: &Criteria, tol: Tolerance) -> bool {
    let same_time = ignore_time_difference(f.mtime, p.mtime, tol);
    let identical = c.identical.is_some_and(|id| match id {
        Identical::Name => true,
        Identical::NameSize => f.size == p.size,
        Identical::NameDate => same_time,
        Identical::NameSizeDate => f.size == p.size && same_time,
    });
    let newer = c.newer && !same_time && f.mtime > p.mtime;
    let older = c.older && !same_time && f.mtime < p.mtime;
    let size = c.size.is_some_and(|r| match r {
        SizeRule::Smaller => f.size < p.size,
        SizeRule::Larger => f.size > p.size,
        SizeRule::Differ => f.size != p.size,
    });
    identical || newer || older || size
}

/// Opens a regular file for reading without following a symbolic link
/// (and without blocking on a FIFO or device, which are refused, nor
/// making a terminal the controlling one).
pub fn open_regular(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    Ok(file)
}

/// Whether the files at `a` and `b` have the same content.
///
/// The sizes are compared first (of the opened files); only files of equal
/// size are read, each once, in blocks of [`BLOCK`] bytes, stopping at
/// the first difference. A file that is a symbolic link, not a regular
/// file, or cannot be opened or read gives `Ok(false)`.
pub fn same_content(a: &Path, b: &Path, cancel: &CancelToken) -> Result<bool, Aborted> {
    same_content_in(a, b, cancel, &mut Buffers::default())
}

/// Two read buffers of [`BLOCK`] bytes, to be used for many comparisons.
#[derive(Debug)]
pub struct Buffers(Vec<u8>, Vec<u8>);

impl Default for Buffers {
    fn default() -> Self {
        Buffers(vec![0; BLOCK], vec![0; BLOCK])
    }
}

/// [`same_content`] with the buffers of the caller.
pub fn same_content_in(
    a: &Path,
    b: &Path,
    cancel: &CancelToken,
    bufs: &mut Buffers,
) -> Result<bool, Aborted> {
    if cancel.is_cancelled() {
        return Err(Aborted);
    }
    let (Ok(mut fa), Ok(mut fb)) = (open_regular(a), open_regular(b)) else {
        return Ok(false);
    };
    match (fa.metadata(), fb.metadata()) {
        (Ok(ma), Ok(mb)) if ma.len() == mb.len() => {
            same_stream_in(&mut fa, &mut fb, cancel, &mut bufs.0, &mut bufs.1)
        }
        _ => Ok(false),
    }
}

/// Whether two streams give the same bytes, read in blocks of [`BLOCK`]
/// bytes with the cancel token checked before each block. Each stream is
/// read once, up to the first difference; a read error gives `Ok(false)`.
pub fn same_stream(
    a: &mut dyn Read,
    b: &mut dyn Read,
    cancel: &CancelToken,
) -> Result<bool, Aborted> {
    same_stream_in(a, b, cancel, &mut vec![0u8; BLOCK], &mut vec![0u8; BLOCK])
}

fn same_stream_in(
    a: &mut dyn Read,
    b: &mut dyn Read,
    cancel: &CancelToken,
    ba: &mut [u8],
    bb: &mut [u8],
) -> Result<bool, Aborted> {
    loop {
        if cancel.is_cancelled() {
            return Err(Aborted);
        }
        let (Ok(na), Ok(nb)) = (read_block(a, ba), read_block(b, bb)) else {
            return Ok(false);
        };
        if na != nb || ba[..na] != bb[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

/// Fills `buf` as far as the stream goes; the count is short only at its
/// end.
pub fn read_block(r: &mut dyn Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// A comparison for the worker (see [`run`]): the files of the tree to tag
/// and the directory they are compared with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComparePlan {
    /// The files of the first side with their names for the comparison
    /// (the path below the compared directory or branch).
    pub first: Vec<(FileRef, PathBuf)>,
    /// The second directory, read by the job (see [`read_side`]).
    pub second_dir: PathBuf,
    /// Compare with the whole branch below `second_dir` (by paths).
    pub branch: bool,
    pub criteria: Criteria,
    pub tol: Tolerance,
}

/// Why [`read_side`] gave no list.
#[derive(Debug)]
pub enum SideError {
    /// The cancel token was set.
    Aborted,
    /// The directory itself could not be read.
    Io(io::Error),
}

/// Reads the second directory, then tags the files of `plan.first` that
/// match on the tree's tag side; no tag is removed. Only a complete result
/// tags anything: if the run is cancelled, every tag stays as it was.
///
/// The report counts the matching files as done and the others as
/// skipped, so `done + skipped` is the number of files only when the run
/// was complete; a second directory that cannot be read is the one entry
/// of `failed`. Progress: a [`Phase::Start`] event for each directory
/// read, a [`Phase::End`] event for each file compared.
pub fn run(
    tree: &mut Tree,
    plan: &ComparePlan,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    let mut report = OpReport::default();
    let mut refs = Vec::with_capacity(plan.first.len());
    let mut items = Vec::with_capacity(plan.first.len());
    for (r, name) in &plan.first {
        if (r.dir.0 as usize) >= tree.dir_count() || !tree.is_attached(r.dir) {
            continue;
        }
        let Some(e) = tree.files(r.dir).get(r.idx) else {
            continue;
        };
        items.push(Item {
            name: name.clone().into_os_string(),
            size: e.size,
            mtime: e.mtime,
            path: tree.path(r.dir).join(&e.name),
        });
        refs.push(*r);
    }
    let total = items.len();
    let mut on_dir = |path: &Path| {
        progress(OpProgress {
            done: 0,
            total,
            path: path.to_owned(),
            phase: Phase::Start,
        })
    };
    // Only a name of the first side can be a partner: the other files of
    // the second side are not kept (no result changes, see `matches`).
    let keys: HashSet<Vec<u8>> = (items.iter())
        .map(|i| name_key(&i.name, plan.criteria.case_sensitive))
        .collect();
    let wanted = |n: &OsStr| keys.contains(&name_key(n, plan.criteria.case_sensitive));
    let second = match read_side_where(&plan.second_dir, plan.branch, cancel, &mut on_dir, &wanted)
    {
        Ok(s) => s,
        Err(SideError::Aborted) => return report,
        Err(SideError::Io(e)) => {
            report.failed.push((plan.second_dir.clone(), e));
            return report;
        }
    };
    let mut each = |n: usize| {
        progress(OpProgress {
            done: n,
            total,
            path: items[n - 1].path.clone(),
            phase: Phase::End { untag: false },
        })
    };
    let found = matches(&items, &second, &plan.criteria, plan.tol, cancel, &mut each);
    let Ok(found) = found else {
        return report;
    };
    if cancel.is_cancelled() {
        // Esc came after the last file: nothing is tagged all the same.
        return report;
    }
    for &i in &found {
        tree.set_tag(refs[i].dir, refs[i].idx, true);
    }
    report.done = found.len();
    report.skipped = plan.first.len() - found.len();
    report
}

/// The regular files of the directory `dir` (`branch`: of everything
/// below it too), sorted by name bytes; their names are the paths below
/// `dir`. Symbolic links are neither followed nor listed, and the walk
/// stays on the file system of `dir` (a mounted directory below it is
/// left out). A subdirectory that cannot be read is left out; `dir` itself
/// must be readable. `on_dir` is called before each directory is read;
/// the cancel token is checked before each directory and each entry.
pub fn read_side(
    dir: &Path,
    branch: bool,
    cancel: &CancelToken,
    on_dir: &mut dyn FnMut(&Path),
) -> Result<Vec<Item>, SideError> {
    read_side_where(dir, branch, cancel, on_dir, &|_| true)
}

/// [`read_side`], keeping only the files whose name (the path below
/// `dir`) `keep` accepts; the others are not stored at all.
pub fn read_side_where(
    dir: &Path,
    branch: bool,
    cancel: &CancelToken,
    on_dir: &mut dyn FnMut(&Path),
    keep: &dyn Fn(&OsStr) -> bool,
) -> Result<Vec<Item>, SideError> {
    use std::os::unix::fs::MetadataExt;
    let dev = std::fs::metadata(dir).map_err(SideError::Io)?.dev();
    let mut out = Vec::new();
    let mut pending = vec![PathBuf::new()];
    let mut first = true;
    while let Some(rel) = pending.pop() {
        if cancel.is_cancelled() {
            return Err(SideError::Aborted);
        }
        let path = dir.join(&rel);
        on_dir(&path);
        let entries = match std::fs::read_dir(&path) {
            Ok(e) => e,
            Err(e) if first => return Err(SideError::Io(e)),
            Err(_) => continue,
        };
        first = false;
        for entry in entries.flatten() {
            // A large directory, or a slow file system: Esc between entries.
            if cancel.is_cancelled() {
                return Err(SideError::Aborted);
            }
            // Not followed: the entry itself.
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let name = rel.join(entry.file_name());
            if meta.is_file() {
                if !keep(name.as_os_str()) {
                    continue;
                }
                out.push(Item {
                    name: name.into_os_string(),
                    size: meta.len(),
                    mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    path: entry.path(),
                });
            } else if branch && meta.is_dir() && meta.dev() == dev {
                pending.push(name);
            }
        }
    }
    out.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
    Ok(out)
}
