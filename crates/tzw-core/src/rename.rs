// SPDX-License-Identifier: GPL-3.0-or-later

//! Renaming files (manual 3.3): rename mask (3.3.1), find-and-replace
//! (3.3.2) and change of case (3.3.3), plus [`rename_tagged`], which applies
//! any such name function to a set of files.
//!
//! # Names are bytes
//!
//! File names are `OsStr`s and need not be UTF-8. Every function works on
//! "units": a valid UTF-8 character is one unit, every byte that is not part
//! of valid UTF-8 is a unit of its own. Positions (`?`, `/`, ...) count
//! units, and units that are not touched are copied back byte for byte, so
//! a name is never mangled and nothing can panic. Case mapping and
//! ignore-case matching only apply to valid characters.
//!
//! # Rename mask (3.3.1), decisions
//!
//! - Implemented: the rules 3.3.1.1 to 3.3.1.13 (sections, substitution,
//!   `*`, `?`, `/`, excess/insufficient characters, priorities, the `<...>`
//!   insertion pair incl. wildcards and periods). All values of the
//!   manual's examples are tests.
//! - The colon pairs `:...:` and the `|` chain are handled by
//!   [`crate::rename_template`], which hands finished masks to this module.
//!   A mask with a colon, `"` or `|` is invalid here.
//! - An invalid mask (more than one `*` per section, unbalanced or nested
//!   `<>`, see [`try_apply_mask`]) leaves the name unchanged in
//!   [`apply_mask`]; the manual says "Error: Invalid mask".
//! - The sections are split at the rightmost period outside `<>`. A mask
//!   without such a period has an empty extension mask, so the extension is
//!   deleted (manual 3.3.1.2: `1*` renames `ABC.DEF.XYZ` to `1BC.DEF`).
//! - The old name is split at the rightmost period too, but a leading dot
//!   (`.bashrc`) does not start an extension (same convention as
//!   `ops::rename_seq`; the manual is about DOS names and silent here).
//! - Without an asterisk, or when the substituting characters of a section
//!   do not leave room for the asterisk (priority rule 3.3.1.10), the mask
//!   is applied left to right and the asterisk retains nothing.
//!
//! # Find-and-replace (3.3.2)
//!
//! [`find_replace`] uses the default operation codes (name section only,
//! ignore case, all occurrences); [`find_replace_ops`] takes the codes `N E
//! B X`, `I C`, `1`..`9`/`-1`..`-9`, `S` and `L U W`. The `"old"new"O`
//! string syntax is for the caller's input line and is not parsed here.
//!
//! # Changing case (3.3.3)
//!
//! [`change_case`] changes the whole name including the extension (Tab in
//! the manual). Case of the extension only (Ctrl-Tab) is available as
//! `find_replace_ops(name, "", "", "EU")` (`EL`, `EW`).

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::durable::{self, Stamp};
use crate::listed::Dirs;
use crate::ops::{copy_one, link_unsupported, OpEnv, OpProgress, OpReport, Phase};
use crate::tree::{CancelToken, DirId, Tree};
use crate::view::FileRef;
use tzw_sys::noreplace::noreplace_unsupported;
use tzw_sys::{Loc, Stat};

/// Target case for [`change_case`] (manual 3.3.3 and the `L`, `U` and `W`
/// find-and-replace codes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseMode {
    Upper,
    Lower,
    /// "Word Caps": the first letter of each word upper case, the rest
    /// lower case. Words are separated by anything that is not a letter or
    /// digit (an apostrophe does not separate).
    Title,
}

// --- Units -------------------------------------------------------------------

type Unit<'a> = &'a [u8];

/// Splits bytes into valid UTF-8 characters and single invalid bytes.
fn units(b: &[u8]) -> Vec<Unit<'_>> {
    fn chars<'a>(s: &'a str, out: &mut Vec<Unit<'a>>) {
        for (i, c) in s.char_indices() {
            out.push(&s.as_bytes()[i..i + c.len_utf8()]);
        }
    }
    let mut out = Vec::new();
    let mut rest = b;
    while !rest.is_empty() {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                chars(s, &mut out);
                break;
            }
            Err(e) => {
                let ok = e.valid_up_to();
                if let Ok(s) = std::str::from_utf8(&rest[..ok]) {
                    chars(s, &mut out);
                }
                let bad = e.error_len().unwrap_or(rest.len() - ok);
                for i in ok..ok + bad {
                    out.push(&rest[i..i + 1]);
                }
                rest = &rest[ok + bad..];
            }
        }
    }
    out
}

/// Splits a name into the name section and the extension section at the
/// rightmost period; a leading period does not start an extension.
fn split_ext<'a, 'b>(u: &'b [Unit<'a>]) -> (&'b [Unit<'a>], Option<&'b [Unit<'a>]>) {
    match u.iter().rposition(|x| *x == b".") {
        Some(i) if i > 0 => (&u[..i], Some(&u[i + 1..])),
        _ => (u, None),
    }
}

fn concat(u: &[Unit<'_>]) -> Vec<u8> {
    u.concat()
}

// --- Rename mask -------------------------------------------------------------

/// Why a rename mask is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskError {
    /// More than one asterisk in a section (3.3.1.4).
    TooManyAsterisks,
    /// Unbalanced or nested `<` `>`.
    BadInsertion,
    /// A character that is not supported: `:`, `"` or `|`.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Star,
    Retain,
    Delete,
    /// Overwrites the next old character (or is appended when none is left).
    Subst(Vec<u8>),
    /// Inserted in front of the next old character.
    Insert(Vec<u8>),
}

fn parse_section(s: &str) -> Result<Vec<Tok>, MaskError> {
    let mut toks = Vec::new();
    let mut inside = false;
    let mut stars = 0;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            // Put there by `rename_template`: the next character is
            // inserted as it is. (No name or typed line holds a NUL.)
            '\0' => {
                if let Some(c) = chars.next() {
                    toks.push(Tok::Insert(c.to_string().into_bytes()));
                }
            }
            '<' if inside => return Err(MaskError::BadInsertion),
            '<' => inside = true,
            '>' if !inside => return Err(MaskError::BadInsertion),
            '>' => inside = false,
            ':' | '"' | '|' => return Err(MaskError::Unsupported),
            '*' => {
                stars += 1;
                toks.push(Tok::Star);
            }
            '?' => toks.push(Tok::Retain),
            '/' => toks.push(Tok::Delete),
            c => {
                let mut b = [0u8; 4];
                let v = c.encode_utf8(&mut b).as_bytes().to_vec();
                toks.push(if inside {
                    Tok::Insert(v)
                } else {
                    Tok::Subst(v)
                });
            }
        }
    }
    if inside {
        return Err(MaskError::BadInsertion);
    }
    if stars > 1 {
        return Err(MaskError::TooManyAsterisks);
    }
    Ok(toks)
}

/// Splits a mask at the rightmost period outside `<>`.
fn split_mask(mask: &str) -> (&str, &str) {
    let mut depth = false;
    let mut last = None;
    let mut literal = false;
    for (i, c) in mask.char_indices() {
        if std::mem::take(&mut literal) {
            continue;
        }
        match c {
            '\0' => literal = true,
            '<' => depth = true,
            '>' => depth = false,
            '.' if !depth => last = Some(i),
            _ => {}
        }
    }
    match last {
        Some(i) => (&mask[..i], &mask[i + 1..]),
        None => (mask, ""),
    }
}

fn step(tok: &Tok, old: &[Unit<'_>], pos: &mut usize, out: &mut Vec<u8>) {
    match tok {
        Tok::Star => {}
        Tok::Insert(v) => out.extend_from_slice(v),
        Tok::Subst(v) => {
            out.extend_from_slice(v);
            *pos = (*pos + 1).min(old.len());
        }
        Tok::Retain => {
            if let Some(u) = old.get(*pos) {
                out.extend_from_slice(u);
                *pos += 1;
            }
        }
        Tok::Delete => *pos = (*pos + 1).min(old.len()),
    }
}

fn apply_section(old: &[Unit<'_>], toks: &[Tok]) -> Vec<u8> {
    let consuming = |t: &&Tok| matches!(t, Tok::Subst(_) | Tok::Retain | Tok::Delete);
    let need = toks.iter().filter(consuming).count();
    let mut out = Vec::new();
    let mut pos = 0;
    match toks.iter().position(|t| *t == Tok::Star) {
        Some(star) if need <= old.len() => {
            let (left, right) = (&toks[..star], &toks[star + 1..]);
            let right_need = right.iter().filter(consuming).count();
            for t in left {
                step(t, old, &mut pos, &mut out);
            }
            let keep_to = old.len() - right_need;
            out.extend(concat(&old[pos..keep_to]));
            pos = keep_to;
            for t in right {
                step(t, old, &mut pos, &mut out);
            }
        }
        // No asterisk, or the question marks, slashes and substituted
        // characters take all the room: left to right, nothing retained
        // by the asterisk; old characters left over are deleted.
        _ => {
            for t in toks {
                step(t, old, &mut pos, &mut out);
            }
        }
    }
    out
}

/// Applies a rename mask (manual 3.3.1) to `name`.
pub fn try_apply_mask(name: &OsStr, mask: &str) -> Result<OsString, MaskError> {
    let (name_mask, ext_mask) = split_mask(mask);
    let name_toks = parse_section(name_mask)?;
    let ext_toks = parse_section(ext_mask)?;
    let u = units(name.as_bytes());
    let (stem, ext) = split_ext(&u);
    let mut out = apply_section(stem, &name_toks);
    let new_ext = apply_section(ext.unwrap_or(&[]), &ext_toks);
    if !new_ext.is_empty() {
        out.push(b'.');
        out.extend(new_ext);
    }
    Ok(OsString::from_vec(out))
}

/// Applies a rename mask; an invalid mask leaves the name unchanged.
pub fn apply_mask(name: &OsStr, mask: &str) -> OsString {
    try_apply_mask(name, mask).unwrap_or_else(|_| name.to_owned())
}

// --- Find and replace --------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Name,
    Ext,
    Both,
    Whole,
}

struct Ops {
    target: Target,
    case_sensitive: bool,
    /// Positive: first n; negative: last n; 0: all.
    limit: i32,
    separate: bool,
    case: Option<CaseMode>,
}

fn parse_ops(s: &str) -> Option<Ops> {
    let mut o = Ops {
        target: Target::Name,
        case_sensitive: false,
        limit: 0,
        separate: false,
        case: None,
    };
    let (mut t, mut sens, mut lim, mut cs) = (false, false, false, false);
    let mut neg = false;
    for c in s.chars() {
        match c.to_ascii_uppercase() {
            n @ ('N' | 'E' | 'B' | 'X') => {
                if std::mem::replace(&mut t, true) {
                    return None;
                }
                o.target = match n {
                    'N' => Target::Name,
                    'E' => Target::Ext,
                    'B' => Target::Both,
                    _ => Target::Whole,
                };
            }
            f @ ('I' | 'C') => {
                if std::mem::replace(&mut sens, true) {
                    return None;
                }
                o.case_sensitive = f == 'C';
            }
            '-' if !neg && !lim => neg = true,
            d @ '1'..='9' => {
                if std::mem::replace(&mut lim, true) {
                    return None;
                }
                let n = d as i32 - '0' as i32;
                o.limit = if neg { -n } else { n };
            }
            'S' => o.separate = true,
            m @ ('L' | 'U' | 'W') => {
                if std::mem::replace(&mut cs, true) {
                    return None;
                }
                o.case = Some(match m {
                    'L' => CaseMode::Lower,
                    'U' => CaseMode::Upper,
                    _ => CaseMode::Title,
                });
            }
            _ => return None,
        }
    }
    if neg && !lim {
        return None;
    }
    Some(o)
}

fn fold(u: Unit<'_>) -> Option<String> {
    std::str::from_utf8(u).ok().map(str::to_lowercase)
}

fn same_unit(a: Unit<'_>, b: Unit<'_>, sensitive: bool) -> bool {
    a == b || (!sensitive && matches!((fold(a), fold(b)), (Some(x), Some(y)) if x == y))
}

fn is_alpha(u: Unit<'_>) -> bool {
    std::str::from_utf8(u).is_ok_and(|s| s.chars().all(char::is_alphabetic))
}

fn replace_in(text: &[Unit<'_>], find: &[Unit<'_>], repl: &[u8], o: &Ops) -> Vec<u8> {
    let (n, m) = (text.len(), find.len());
    if m == 0 || m > n {
        return concat(text);
    }
    let hit = |i: usize| {
        find.iter()
            .enumerate()
            .all(|(k, f)| same_unit(text[i + k], f, o.case_sensitive))
            && (!o.separate
                || ((i == 0 || !is_alpha(text[i - 1])) && (i + m == n || !is_alpha(text[i + m]))))
    };
    let max = if o.limit == 0 {
        usize::MAX
    } else {
        o.limit.unsigned_abs() as usize
    };
    let mut starts = Vec::new();
    if o.limit >= 0 {
        let mut i = 0;
        while i + m <= n && starts.len() < max {
            if hit(i) {
                starts.push(i);
                i += m;
            } else {
                i += 1;
            }
        }
    } else {
        let mut i = n - m;
        loop {
            if hit(i) {
                starts.push(i);
                if starts.len() >= max || i < m {
                    break;
                }
                i -= m;
            } else if i == 0 {
                break;
            } else {
                i -= 1;
            }
        }
        starts.reverse();
    }
    let mut out = Vec::new();
    let mut at = 0;
    for s in starts {
        out.extend(concat(&text[at..s]));
        out.extend_from_slice(repl);
        at = s + m;
    }
    out.extend(concat(&text[at..]));
    out
}

fn section(text: &[Unit<'_>], find: &[Unit<'_>], repl: &[u8], o: &Ops) -> Vec<u8> {
    let out = replace_in(text, find, repl, o);
    match o.case {
        Some(m) => case_bytes(&out, m),
        None => out,
    }
}

/// Find-and-replace with the default operation codes: name section only,
/// ignoring case, every occurrence (manual 3.3.2).
pub fn find_replace(name: &OsStr, find: &str, repl: &str) -> OsString {
    find_replace_ops(name, find, repl, "")
}

/// True if `ops` is a valid set of find-and-replace operation codes for
/// [`find_replace_ops`] (manual 3.3.2), so a caller can reject bad input
/// instead of silently leaving names unchanged.
pub fn valid_ops(ops: &str) -> bool {
    parse_ops(ops).is_some()
}

/// Find-and-replace with operation codes (manual 3.3.2). Invalid codes
/// (unknown letters, two name operators, ...) leave the name unchanged.
pub fn find_replace_ops(name: &OsStr, find: &str, repl: &str, ops: &str) -> OsString {
    let Some(o) = parse_ops(ops) else {
        return name.to_owned();
    };
    let f = units(find.as_bytes());
    let r = repl.as_bytes();
    let u = units(name.as_bytes());
    let out = match o.target {
        Target::Whole => section(&u, &f, r, &o),
        t => {
            let (stem, ext) = split_ext(&u);
            let mut out = if matches!(t, Target::Name | Target::Both) {
                section(stem, &f, r, &o)
            } else {
                concat(stem)
            };
            if let Some(e) = ext {
                out.push(b'.');
                if matches!(t, Target::Ext | Target::Both) {
                    out.extend(section(e, &f, r, &o));
                } else {
                    out.extend(concat(e));
                }
            }
            out
        }
    };
    OsString::from_vec(out)
}

// --- Case --------------------------------------------------------------------

fn case_bytes(b: &[u8], mode: CaseMode) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut in_word = false;
    for u in units(b) {
        let Some(c) = std::str::from_utf8(u).ok().and_then(|s| s.chars().next()) else {
            out.extend_from_slice(u);
            in_word = false;
            continue;
        };
        let upper = match mode {
            CaseMode::Upper => true,
            CaseMode::Lower => false,
            CaseMode::Title => {
                if c.is_alphanumeric() {
                    let first = !in_word;
                    in_word = true;
                    first
                } else {
                    if c != '\'' {
                        in_word = false;
                    }
                    false
                }
            }
        };
        let mapped: String = if upper {
            c.to_uppercase().collect()
        } else {
            c.to_lowercase().collect()
        };
        out.extend_from_slice(mapped.as_bytes());
    }
    out
}

/// Changes the case of the whole name (manual 3.3.3). Bytes that are not
/// valid UTF-8 are kept as they are.
pub fn change_case(name: &OsStr, mode: CaseMode) -> OsString {
    OsString::from_vec(case_bytes(name.as_bytes(), mode))
}

// --- Renaming files ----------------------------------------------------------

fn invalid_name(new: &OsStr) -> Option<io::Error> {
    let b = new.as_bytes();
    if b.is_empty() || b.contains(&b'/') || b.contains(&0) || b == b"." || b == b".." {
        Some(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid new file name {new:?}"),
        ))
    } else {
        None
    }
}

enum Action {
    /// New name equals the old one.
    Same,
    Invalid(io::Error),
    Rename,
}

struct Job {
    dir: DirId,
    name: OsString,
    new: OsString,
    /// The old and the new name as shown.
    src: PathBuf,
    target: PathBuf,
    /// The file as listed.
    stamp: Stamp,
    action: Action,
}

/// The old and new name of a job in its opened directory.
struct At {
    src: PathBuf,
    target: PathBuf,
}

enum Attempt {
    /// Renamed; the new file where it is another one (copied).
    Done(Option<Metadata>),
    Conflict,
    Failed(io::Error),
}

/// True if the target is the old name of a file still to be renamed.
fn waits(job: &Job, at: &At, pending: &HashSet<PathBuf>) -> bool {
    pending.contains(&job.target) && fs::symlink_metadata(&at.target).is_ok()
}

fn attempt(job: &Job, at: &At, env: &OpEnv) -> Attempt {
    let meta = match fs::symlink_metadata(&at.src) {
        Ok(m) => m,
        Err(e) => return Attempt::Failed(e),
    };
    let synthetic = || (env.synthetic_inodes)(crate::ops::parent(&at.src));
    if let Err(e) = job.stamp.check_listed(&Stat::from(&meta), &synthetic) {
        return Attempt::Failed(e);
    }
    match fs::symlink_metadata(&at.target) {
        Ok(_) => return Attempt::Conflict,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Attempt::Failed(e),
    }
    // renameat2(RENAME_NOREPLACE): atomic, never replaces a target that
    // appeared after the check above, keeps inode and owner.
    match (env.rename_noreplace)(&at.src, &at.target) {
        Ok(()) => return Attempt::Done(None),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Attempt::Conflict,
        Err(e) if noreplace_unsupported(&e) => {}
        Err(e) => return Attempt::Failed(e),
    }
    // Filesystem or kernel without RENAME_NOREPLACE: link + unlink is
    // just as safe (link never replaces).
    match (env.hard_link)(&at.src, &at.target) {
        Ok(()) => match durable::remove_if_is(&Loc::path(&at.src), (meta.dev(), meta.ino())) {
            Ok(()) => Attempt::Done(None),
            Err(e) => {
                // If the source is gone, the new name is the only link:
                // keep it.
                if e.kind() != io::ErrorKind::NotFound {
                    let _ = fs::remove_file(&at.target);
                }
                Attempt::Failed(e)
            }
        },
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Attempt::Conflict,
        // No hard links either (vfat, FUSE, protected_hardlinks): the
        // race-free no-replace copy of ops (temporary file,
        // then RENAME_NOREPLACE), then delete the source.
        Err(e) if link_unsupported(&e) => {
            match copy_one(
                env,
                &at.src,
                &meta,
                &at.target,
                false,
                &crate::tree::CancelToken::default(),
            ) {
                // The old name goes only once the copy is on the disk
                // (one file system: flushed file by file) and only while
                // it is the file that was copied; otherwise the copy goes
                // and the file keeps its name.
                Ok(mut copy) => {
                    let dir = crate::ops::parent(&at.target);
                    let flushed = durable::open_dir(dir).and_then(|d| {
                        let info = (env.fs_info)(&d)?;
                        durable::flush_one(env, copy.file.as_ref(), &d, info.fuse)
                    });
                    // Closed before the new file is looked at: some file
                    // systems show its final times only then.
                    drop(copy.file.take());
                    if let Err(e) = flushed {
                        return Attempt::Failed(
                            durable::unflushed(&e, &Loc::path(&at.target), copy.id, false).0,
                        );
                    }
                    let synthetic = || (env.synthetic_inodes)(crate::ops::parent(&at.src));
                    match durable::remove_if_unchanged(&Loc::path(&at.src), &copy.stamp, &synthetic)
                    {
                        // Only the copy itself gives the entry its stamp
                        // (another inode number counts only where the file
                        // system makes them up); else the old one stays and
                        // later commands refuse the file.
                        Ok(()) => {
                            Attempt::Done(fs::symlink_metadata(&at.target).ok().filter(|m| {
                                (m.dev(), m.ino()) == copy.id
                                    || (env.synthetic_inodes)(crate::ops::parent(&at.target))
                            }))
                        }
                        Err(e) => {
                            // If the old name is gone, the copy is the
                            // only one left: keep it.
                            if e.kind() != io::ErrorKind::NotFound {
                                let _ = durable::remove_if_is(&Loc::path(&at.target), copy.id);
                            }
                            Attempt::Failed(e)
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Attempt::Conflict,
                Err(e) => Attempt::Failed(e),
            }
        }
        Err(e) => Attempt::Failed(e),
    }
}

/// Renames the entry; `copied` is the new file where it is another one.
fn update_entry(tree: &mut Tree, job: &Job, copied: Option<Metadata>) {
    let files = tree.files_mut(job.dir);
    if let Some(i) = files.iter().position(|f| f.name == job.name) {
        // The entry keeps its tag; it moves to its sorted position.
        let mut e = files.remove(i);
        e.name = job.new.clone();
        if let Some(m) = copied {
            e.size = m.len();
            e.mtime = m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            e.mode = m.mode();
            e.id = (m.dev(), m.ino());
        }
        match files.binary_search_by(|f| f.name.as_os_str().cmp(&job.new)) {
            Ok(j) => files[j] = e,
            Err(j) => files.insert(j, e),
        }
    }
}

/// Renames files within their directories; the new name is `f(old name)`.
///
/// Safety rules:
/// - A file is never overwritten: the rename is a hard link followed by
///   removing the old name, which fails if the target exists. An existing
///   target is reported in [`OpReport::conflicts`] as `(source, target)`.
/// - A target that is the old name of another file of the same run waits
///   until that file has been renamed (`a`->`b`, `b`->`c` works). Cycles
///   (`a`<->`b`) and targets whose owner failed end as conflicts.
/// - A file is reached without following a link below the top of its
///   drive and must still be the listed one (see `crate::listed`), else it
///   fails as "changed since it was logged". A file renamed by copy gets
///   the new file's identity in the tree.
/// - Unchanged names count as `skipped`. Empty names, names with `/` or
///   NUL and `.`/`..` fail for that file only.
/// - Items are snapshotted before anything changes; duplicate items are
///   renamed once; files missing on disk are listed in `failed`.
/// - `cancel` is checked before each file; the rest stays untouched.
///
/// Renamed entries keep their tag (the manual defines no change) and are
/// re-sorted by name in their directory, so existing [`FileRef`] indexes
/// are stale afterwards. Renaming directories is not covered.
pub fn rename_tagged(
    tree: &mut Tree,
    items: &[FileRef],
    f: impl Fn(&OsStr) -> OsString,
    cancel: &CancelToken,
) -> OpReport {
    rename_tagged_with(tree, items, f, cancel, &OpEnv::default())
}

/// [`rename_tagged`] with replaceable filesystem primitives (only
/// `rename_noreplace`, `hard_link`, `copy_file` and `flush` are used).
pub fn rename_tagged_with(
    tree: &mut Tree,
    items: &[FileRef],
    f: impl Fn(&OsStr) -> OsString,
    cancel: &CancelToken,
    env: &OpEnv,
) -> OpReport {
    rename_numbered(tree, items, |_, name| f(name), cancel, env, &mut |_| {})
}

/// Like [`rename_tagged_with`]; the new name is `f(position in items, old
/// name)`. `progress` is called before and after each file ([`Phase`]);
/// renamed files keep their tag, so `untag` is never set.
pub fn rename_numbered(
    tree: &mut Tree,
    items: &[FileRef],
    f: impl Fn(usize, &OsStr) -> OsString,
    cancel: &CancelToken,
    env: &OpEnv,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    let mut report = OpReport::default();
    let mut seen = HashSet::new();
    let mut jobs = Vec::new();
    for (i, r) in items.iter().enumerate() {
        if !seen.insert((r.dir, r.idx)) {
            continue;
        }
        let dir_path = tree.path(r.dir);
        let Some(entry) = tree.files(r.dir).get(r.idx) else {
            report.failed.push((
                dir_path,
                io::Error::new(io::ErrorKind::NotFound, "no such file entry"),
            ));
            continue;
        };
        let name = entry.name.clone();
        let new = f(i, &name);
        let action = if new == name {
            Action::Same
        } else if let Some(e) = invalid_name(&new) {
            Action::Invalid(e)
        } else {
            Action::Rename
        };
        jobs.push(Job {
            src: dir_path.join(&name),
            target: dir_path.join(&new),
            stamp: Stamp::listed(entry),
            dir: r.dir,
            name,
            new,
            action,
        });
    }
    let mut pending: HashSet<PathBuf> = jobs
        .iter()
        .filter(|j| matches!(j.action, Action::Rename))
        .map(|j| j.src.clone())
        .collect();
    let total = jobs.len();
    let mut handled = 0;
    let mut report_phase = |done, src: &Path, phase| {
        progress(OpProgress {
            done,
            total,
            path: src.to_path_buf(),
            phase,
        })
    };
    let end = Phase::End { untag: false };
    let mut dirs = Dirs::default();
    let mut round = jobs;
    'rounds: loop {
        let mut waiting = Vec::new();
        let mut changed = false;
        for job in round {
            if cancel.is_cancelled() {
                break 'rounds;
            }
            // The directory opened without following links.
            let at = matches!(job.action, Action::Rename).then(|| {
                dirs.get(tree, job.dir).map(|d| At {
                    src: d.join(&job.name),
                    target: d.join(&job.new),
                })
            });
            if let Some(Ok(at)) = &at {
                if waits(&job, at, &pending) {
                    waiting.push(job);
                    continue;
                }
            }
            report_phase(handled, &job.src, Phase::Start);
            match &job.action {
                Action::Same => {
                    report.skipped += 1;
                    changed = true;
                }
                Action::Invalid(e) => {
                    report
                        .failed
                        .push((job.src.clone(), io::Error::new(e.kind(), e.to_string())));
                    changed = true;
                }
                Action::Rename => {
                    let outcome = match at {
                        Some(Ok(at)) => attempt(&job, &at, env),
                        Some(Err(e)) => Attempt::Failed(e),
                        None => Attempt::Failed(io::Error::other("not renamed")),
                    };
                    match outcome {
                        Attempt::Done(copied) => {
                            report.done += 1;
                            update_entry(tree, &job, copied);
                        }
                        Attempt::Conflict => {
                            report.conflicts.push((job.src.clone(), job.target.clone()));
                        }
                        Attempt::Failed(e) => report.failed.push((job.src.clone(), e)),
                    }
                    pending.remove(&job.src);
                    changed = true;
                }
            }
            handled += 1;
            report_phase(handled, &job.src, end);
        }
        if waiting.is_empty() {
            break;
        }
        if !changed {
            // Only cycles are left: renaming any of them would need a
            // temporary name or an overwrite.
            for job in waiting {
                report_phase(handled, &job.src, Phase::Start);
                handled += 1;
                report_phase(handled, &job.src, end);
                report.conflicts.push((job.src, job.target));
            }
            break;
        }
        round = waiting;
    }
    report
}
