// SPDX-License-Identifier: GPL-3.0-or-later

//! Changing permissions: the mode input (octal or chmod notation) and the
//! operation on files and directories of the tree.
//!
//! No symbolic link is ever followed. Each target is opened component by
//! component from the tree root with `O_NOFOLLOW`, checked to be the very
//! file the command was given for, and changed through that open descriptor,
//! so renaming or replacing anything in between cannot redirect the change.

use std::ffi::OsString;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use crate::dirops::{sys, Ident};
use crate::durable::{self, Stamp};
use crate::ops::{untag_entry, OpProgress, OpReport, Phase};
use crate::tree::{CancelToken, DirId, Tree};

pub(crate) const LINK_REASON: &str = "symbolic link not changed";

/// A parsed mode input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModeSpec {
    /// Three or four octal digits, or five with a leading `0`; `full` for
    /// five, which also clears the set-id bits of a directory.
    Octal { bits: u32, full: bool },
    /// The actions of chmod notation, in order.
    Symbolic(Vec<Action>),
}

/// One `[who](+-=)perms` step of chmod notation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    /// The bits the who letters stand for.
    who: u32,
    op: char,
    /// `rwxst` as their bits for everybody.
    perms: u32,
    /// `X`.
    conditional_x: bool,
}

/// `u`: its `rwx` and set-user-id; `g` likewise; `o`: its `rwx` and sticky.
const USER: u32 = 0o4700;
const GROUP: u32 = 0o2070;
const OTHER: u32 = 0o1007;
const ALL: u32 = USER | GROUP | OTHER;

impl ModeSpec {
    /// Parses `644`, `0755`, `00755` or `[ugoa]*([+-=][rwxXst]*)+` clauses separated
    /// by commas; `None` for anything else. Without `ugoa` a clause is for
    /// everybody (the umask plays no part).
    pub fn parse(text: &str) -> Option<ModeSpec> {
        if text.starts_with(|c: char| c.is_ascii_digit()) {
            let digits = text.len();
            let full = digits == 5 && text.starts_with('0');
            if !(full || (3..=4).contains(&digits))
                || !text.bytes().all(|b| (b'0'..=b'7').contains(&b))
            {
                return None;
            }
            let bits = u32::from_str_radix(text, 8).ok()?;
            return Some(ModeSpec::Octal { bits, full });
        }
        let mut actions = Vec::new();
        for clause in text.split(',') {
            parse_clause(clause, &mut actions)?;
        }
        Some(ModeSpec::Symbolic(actions))
    }

    /// The permission bits (`0o7777`) for a file of `st_mode` `mode`.
    pub fn apply(&self, mode: u32) -> u32 {
        let is_dir = mode & 0o170000 == 0o040000;
        // chmod leaves the set-id bits of a directory alone unless they are
        // named.
        let kept = if is_dir { 0o6000 } else { 0 };
        match self {
            ModeSpec::Octal { bits, full: true } => *bits,
            ModeSpec::Octal { bits, full: false } => bits | (mode & kept),
            ModeSpec::Symbolic(actions) => actions.iter().fold(mode & 0o7777, |m, a| {
                let mut perms = a.perms;
                if a.conditional_x && (is_dir || m & 0o111 != 0) {
                    perms |= 0o111;
                }
                let bits = perms & a.who;
                match a.op {
                    '+' => m | bits,
                    '-' => m & !bits,
                    _ => (m & !(a.who & !kept)) | bits,
                }
            }),
        }
    }
}

fn parse_clause(clause: &str, actions: &mut Vec<Action>) -> Option<()> {
    let mut chars = clause.chars().peekable();
    let mut who = 0;
    while let Some(c) = chars.peek() {
        who |= match c {
            'u' => USER,
            'g' => GROUP,
            'o' => OTHER,
            'a' => ALL,
            _ => break,
        };
        chars.next();
    }
    let who = if who == 0 { ALL } else { who };
    loop {
        let op = chars.next().filter(|c| matches!(c, '+' | '-' | '='))?;
        let mut perms = 0;
        let mut conditional_x = false;
        let mut any = false;
        while let Some(c) = chars.peek() {
            perms |= match c {
                'r' => 0o444,
                'w' => 0o222,
                'x' => 0o111,
                's' => 0o6000,
                't' => 0o1000,
                'X' => 0,
                _ => break,
            };
            conditional_x |= *c == 'X';
            any = true;
            chars.next();
        }
        // Only `=` means something without permissions.
        if !any && op != '=' {
            return None;
        }
        actions.push(Action {
            who,
            op,
            perms,
            conditional_x,
        });
        if chars.peek().is_none() {
            return Some(());
        }
    }
}

/// A file (`name` in `dir`) or a directory (`dir` itself) to change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub dir: DirId,
    pub name: Option<OsString>,
    /// Device and inode it must have: for a file as the tree lists it, for
    /// a directory as it was when the command was given; `None` if that
    /// could not be read.
    pub ident: Option<Ident>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChmodPlan {
    pub targets: Vec<Target>,
    pub spec: ModeSpec,
    /// The targets are the tagged files: those changed are untagged.
    pub untag: bool,
}

pub(crate) fn path_of(tree: &Tree, t: &Target) -> PathBuf {
    let dir = tree.path(t.dir);
    match &t.name {
        Some(n) => dir.join(n),
        None => dir,
    }
}

/// The target itself (also a symbolic link), reached from the tree root
/// without following any link below it.
pub(crate) fn open_target(tree: &Tree, dir: DirId, name: Option<&OsString>) -> io::Result<OwnedFd> {
    let mut chain = Vec::new();
    let mut top = dir;
    while let Some(p) = tree.parent(top) {
        chain.push(top);
        top = p;
    }
    let root = tree.path(top);
    if chain.is_empty() && name.is_none() {
        return sys::open_entry(None, root.as_os_str());
    }
    // The root is where the user started: its own path is followed.
    let mut fd = sys::locate(&root)?;
    for &d in chain.iter().rev() {
        if d == dir && name.is_none() {
            return sys::open_entry(Some(fd.as_raw_fd()), tree.dir_name(d));
        }
        fd = sys::locate_child(fd.as_raw_fd(), tree.dir_name(d))?;
    }
    match name {
        Some(n) => sys::open_entry(Some(fd.as_raw_fd()), n),
        None => Ok(fd),
    }
}

/// Device and inode of a target, as it is now.
pub(crate) fn ident_of(tree: &Tree, dir: DirId, name: Option<&OsString>) -> io::Result<Ident> {
    sys::ident(&open_target(tree, dir, name)?)
}

/// True if the opened `fd` (status `st`) is the target `t`: its identity,
/// or for a file the one the tree lists by type, size and time where the
/// file system makes inode numbers up (see `durable::Stamp::holds`).
pub(crate) fn is_target(tree: &Tree, t: &Target, st: &libc::stat, fd: &OwnedFd) -> bool {
    if Some(sys::ident_of(st)) == t.ident {
        return true;
    }
    let (Some(name), Some(_)) = (&t.name, t.ident) else {
        return false;
    };
    let Some(e) = tree.files(t.dir).iter().find(|f| f.name == *name) else {
        return false;
    };
    let proc = PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()));
    let Ok(meta) = std::fs::metadata(&proc) else {
        return false;
    };
    Stamp::listed(e).holds(&meta, &|| durable::real_synthetic_inodes(&proc))
}

/// Changes one target; the new `st_mode`, or `None` for a symbolic link.
fn change(tree: &Tree, t: &Target, spec: &ModeSpec) -> io::Result<Option<u32>> {
    let fd = open_target(tree, t.dir, t.name.as_ref())?;
    let st = sys::fstat(fd.as_raw_fd())?;
    if st.st_mode & libc::S_IFMT == libc::S_IFLNK {
        return Ok(None);
    }
    if !is_target(tree, t, &st, &fd) {
        return Err(changed(t));
    }
    // The magic link of the descriptor leads to the file it was opened on,
    // whatever happened to its name since. (`fchmod` refuses a descriptor
    // opened only to name a file, and opening for reading would fail for a
    // file without read permission.)
    let proc = format!("/proc/self/fd/{}", fd.as_raw_fd());
    std::fs::set_permissions(
        proc,
        std::fs::Permissions::from_mode(spec.apply(st.st_mode)),
    )?;
    Ok(Some(sys::fstat(fd.as_raw_fd())?.st_mode))
}

/// Puts the new mode of a changed target into the tree.
fn record(tree: &mut Tree, t: &Target, mode: u32, untag: bool) {
    let Some(name) = &t.name else {
        tree.set_dir_mode(t.dir, mode);
        return;
    };
    if let Some(i) = tree.files(t.dir).iter().position(|f| f.name == *name) {
        tree.files_mut(t.dir)[i].mode = mode;
        if untag {
            untag_entry(tree, t.dir, name);
        }
    }
}

/// Runs the plan; a cancelled run stops before the next target.
pub fn run(
    tree: &mut Tree,
    plan: &ChmodPlan,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    let mut report = OpReport::default();
    for (i, t) in plan.targets.iter().enumerate() {
        if cancel.is_cancelled() {
            break;
        }
        if t.dir.0 as usize >= tree.dir_count() || !tree.is_attached(t.dir) {
            continue;
        }
        let path = path_of(tree, t);
        let mut report_phase = |done, phase| {
            progress(OpProgress {
                done,
                total: plan.targets.len(),
                path: path.clone(),
                phase,
            })
        };
        report_phase(i, Phase::Start);
        let mut untag = false;
        match change(tree, t, &plan.spec) {
            Ok(Some(mode)) => {
                record(tree, t, mode, plan.untag);
                report.done += 1;
                untag = plan.untag;
            }
            Ok(None) => {
                report.skipped += 1;
                report.note_skips([LINK_REASON]);
            }
            Err(e) => report.failed.push((path.clone(), e)),
        }
        report_phase(i + 1, Phase::End { untag });
    }
    report
}

/// The reason a target is left alone that is not what it was: for a file
/// what the tree lists, for a directory what it was when the command was
/// given.
fn changed(t: &Target) -> io::Error {
    if t.name.is_some() {
        crate::durable::changed_since_listed()
    } else {
        io::Error::other("changed meanwhile, left alone")
    }
}
