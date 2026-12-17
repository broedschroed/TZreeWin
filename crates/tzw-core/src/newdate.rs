// SPDX-License-Identifier: GPL-3.0-or-later

//! New date: the input (set a date and time, adjust by an amount, or
//! increment from file to file) and the change of the last write and last
//! access times of files and directories of the tree.
//!
//! Dates and times are local time. A blank date or time, an adjustment and
//! an increment without a start all work from the file's own current time,
//! read from the opened file; with [`Which::Both`] each of the two times is
//! worked out from its own value.
//!
//! Calendar arithmetic goes through the C library (`localtime_r` and
//! `mktime` with `tm_isdst = -1`): years and months move the date with its
//! day clamped to the end of the month, days are calendar days (the clock
//! time stays across a change to or from summer time), hours, minutes and
//! seconds are plain seconds. A clock time that does not exist (skipped by
//! the change to summer time) or that happens twice (the change back) gets
//! whatever moment `mktime` picks for it: within the hour of the gap, or
//! one of the two moments. A time that cannot be represented (an overflow,
//! or a year outside what the C library can express) is an error for that
//! file only.
//!
//! As in [`crate::chmod`], no symbolic link is ever followed or changed:
//! each target is opened component by component with `O_NOFOLLOW`, checked
//! to be the file the command was given for, and changed through that
//! descriptor.

use std::collections::HashMap;
use std::ffi::CString;
use std::io;
use std::os::fd::AsRawFd;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::chmod::{open_target, path_of, Target, LINK_REASON};
use crate::dirops::sys;
use crate::ops::{untag_entry, OpProgress, OpReport, Phase};
use crate::tree::{CancelToken, Tree};

/// Which time of the targets is changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Which {
    /// The last write (modification) time.
    #[default]
    Written,
    /// The last access time.
    Accessed,
    Both,
}

impl Which {
    pub fn written(self) -> bool {
        matches!(self, Which::Written | Which::Both)
    }

    pub fn accessed(self) -> bool {
        matches!(self, Which::Accessed | Which::Both)
    }
}

/// How the input line is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// `[date] [time]`.
    #[default]
    Set,
    /// `[+/-d|m|y][+/-h|n|s][e]`, see [`Adjust`].
    Adjust,
    /// `[date] [time] [step]`, the step written like an adjustment.
    Increment,
}

/// A date `(year, month, day)`.
pub type Date = (i32, u32, u32);
/// A clock time `(hour, minute, second)`.
pub type Clock = (u32, u32, u32);

/// An amount to move a time by: each part a signed number followed by its
/// letter (`y` years, `m` months, `d` days, `h` hours, `n` minutes, `s`
/// seconds), optionally followed by `e` (round up to the next even
/// second).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Adjust {
    pub years: i32,
    pub months: i32,
    pub days: i64,
    pub hours: i64,
    pub minutes: i64,
    pub seconds: i64,
    pub even: bool,
}

impl Adjust {
    /// Parses `+1y-5n`, `-3d+10se`, `e` and the like: no whitespace, each
    /// letter at most once, a sign before every number, `e` only at the
    /// end. `None` for anything else, the empty text included.
    pub fn parse(text: &str) -> Option<Adjust> {
        if text.is_empty() {
            return None;
        }
        let b = text.as_bytes();
        let mut a = Adjust::default();
        let mut seen = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if &b[i..] == b"e" {
                a.even = true;
                return Some(a);
            }
            if !matches!(b[i], b'+' | b'-') {
                return None;
            }
            let start = i;
            i += 1;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i == start + 1 || i == b.len() {
                return None;
            }
            // Sign and digits, all ASCII.
            let number = &text[start..i];
            let unit = b[i];
            i += 1;
            if seen.contains(&unit) {
                return None;
            }
            seen.push(unit);
            match unit {
                b'y' => a.years = number.parse().ok()?,
                b'm' => a.months = number.parse().ok()?,
                b'd' => a.days = number.parse().ok()?,
                b'h' => a.hours = number.parse().ok()?,
                b'n' => a.minutes = number.parse().ok()?,
                b's' => a.seconds = number.parse().ok()?,
                _ => return None,
            }
        }
        Some(a)
    }

    /// `t` moved by the amount: years and months first (the day clamped to
    /// the end of the month), then days, hours, minutes and seconds, then
    /// the rounding of `e`. `None` if the result cannot be represented.
    pub fn apply(&self, t: SystemTime) -> Option<SystemTime> {
        let (secs, nanos) = split(t);
        let (secs, nanos) = self.apply_parts(secs, nanos)?;
        join(secs, nanos)
    }

    /// The amount `k` times (with the same `e`); `None` on overflow.
    pub fn times(&self, k: i64) -> Option<Adjust> {
        let k32 = i32::try_from(k).ok()?;
        Some(Adjust {
            years: self.years.checked_mul(k32)?,
            months: self.months.checked_mul(k32)?,
            days: self.days.checked_mul(k)?,
            hours: self.hours.checked_mul(k)?,
            minutes: self.minutes.checked_mul(k)?,
            seconds: self.seconds.checked_mul(k)?,
            even: self.even,
        })
    }

    fn apply_parts(&self, secs: i64, nanos: u32) -> Option<(i64, u32)> {
        let mut s = secs;
        // Without calendar parts the time is not taken through the clock:
        // a time in the hour that happens twice keeps its moment.
        if self.years != 0 || self.months != 0 || self.days != 0 {
            let mut tm = local(secs)?;
            if self.years != 0 || self.months != 0 {
                let total = (i64::from(tm.tm_year) + 1900) * 12
                    + i64::from(tm.tm_mon)
                    + i64::from(self.years) * 12
                    + i64::from(self.months);
                let year = total.div_euclid(12);
                let month = total.rem_euclid(12) as u32;
                tm.tm_year = i32::try_from(year - 1900).ok()?;
                tm.tm_mon = month as i32;
                tm.tm_mday = tm.tm_mday.min(days_in_month(year, month + 1) as i32);
            }
            tm.tm_mday = i32::try_from(i64::from(tm.tm_mday).checked_add(self.days)?).ok()?;
            s = make(&mut tm)?;
        }
        s = s
            .checked_add(self.hours.checked_mul(3600)?)?
            .checked_add(self.minutes.checked_mul(60)?)?
            .checked_add(self.seconds)?;
        let mut n = nanos;
        if self.even {
            if n > 0 {
                s = s.checked_add(1)?;
                n = 0;
            }
            if s.rem_euclid(2) == 1 {
                s = s.checked_add(1)?;
            }
        }
        // It must be a date the C library can name.
        local(s)?;
        Some((s, n))
    }
}

/// A parsed input line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DateSpec {
    /// The parts given replace those of the file's time, the others stay.
    Set {
        date: Option<Date>,
        time: Option<Clock>,
    },
    Adjust(Adjust),
    /// Target `k` (from 0) gets the start plus `k` times the step; a blank
    /// start (or part of it) is the file's own time.
    Increment {
        start_date: Option<Date>,
        start_time: Option<Clock>,
        step: Adjust,
    },
}

impl DateSpec {
    /// The new value, as `(seconds since the epoch, nanoseconds)`, of a
    /// time now at `own` for target `k`; `None` if it cannot be
    /// represented.
    fn value(&self, own: (i64, u32), k: usize) -> Option<(i64, u32)> {
        match self {
            DateSpec::Set { date, time } => set_parts(own, *date, *time),
            DateSpec::Adjust(a) => a.apply_parts(own.0, own.1),
            DateSpec::Increment {
                start_date,
                start_time,
                step,
            } => {
                let start = set_parts(own, *start_date, *start_time)?;
                let step = step.times(i64::try_from(k).ok()?)?;
                step.apply_parts(start.0, start.1)
            }
        }
    }
}

/// Parses an input line for `mode`. Whitespace separates the date, the
/// time and the step; within an adjustment it is ignored. Dates are
/// `YYYY-MM-DD` or `MM-DD-YYYY` (separators `-`, `/` or `.`), times
/// `hh:mm[:ss]`. An empty line is an error.
pub fn parse_input(text: &str, mode: Mode) -> Result<DateSpec, String> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.is_empty() {
        return Err("no date given".to_string());
    }
    let bad_step = || format!("not an adjustment: {}", text.trim());
    match mode {
        Mode::Adjust => Adjust::parse(&parts.concat())
            .map(DateSpec::Adjust)
            .ok_or_else(bad_step),
        Mode::Set => {
            let (date, time, rest) = date_time(&parts)?;
            match rest.first() {
                Some(p) => Err(format!("not a date or time: {p}")),
                None => Ok(DateSpec::Set { date, time }),
            }
        }
        Mode::Increment => {
            let (start_date, start_time, rest) = date_time(&parts)?;
            let step = if rest.is_empty() {
                Adjust::default()
            } else {
                Adjust::parse(&rest.concat()).ok_or_else(bad_step)?
            };
            Ok(DateSpec::Increment {
                start_date,
                start_time,
                step,
            })
        }
    }
}

type DateTime<'a> = (Option<Date>, Option<Clock>, &'a [&'a str]);

/// A leading date and time, and what follows them.
fn date_time<'a>(parts: &'a [&'a str]) -> Result<DateTime<'a>, String> {
    let mut rest = parts;
    let mut date = None;
    let mut time = None;
    if let Some(p) = rest
        .first()
        .filter(|p| p.starts_with(|c: char| c.is_ascii_digit()) && !p.contains(':'))
    {
        date = Some(parse_date(p).ok_or_else(|| format!("not a date: {p}"))?);
        rest = &rest[1..];
    }
    if let Some(p) = rest.first().filter(|p| p.contains(':')) {
        time = Some(parse_time(p).ok_or_else(|| format!("not a time: {p}"))?);
        rest = &rest[1..];
    }
    Ok((date, time, rest))
}

fn digits(s: &str, max_len: usize) -> Option<u32> {
    if s.is_empty() || s.len() > max_len || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn parse_date(text: &str) -> Option<Date> {
    let parts: Vec<&str> = text.split(['-', '/', '.']).collect();
    let [a, b, c] = parts[..] else {
        return None;
    };
    let (y, m, d) = if a.len() == 4 {
        (digits(a, 4)?, digits(b, 2)?, digits(c, 2)?)
    } else if c.len() == 4 {
        (digits(c, 4)?, digits(a, 2)?, digits(b, 2)?)
    } else {
        return None;
    };
    if y == 0 || !(1..=12).contains(&m) || d == 0 || d > days_in_month(i64::from(y), m) {
        return None;
    }
    Some((y as i32, m, d))
}

fn parse_time(text: &str) -> Option<Clock> {
    let parts: Vec<&str> = text.split(':').collect();
    let (h, m, s) = match parts[..] {
        [h, m] => (digits(h, 2)?, digits(m, 2)?, 0),
        [h, m, s] => (digits(h, 2)?, digits(m, 2)?, digits(s, 2)?),
        _ => return None,
    };
    (h < 24 && m < 60 && s < 60).then_some((h, m, s))
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `own` with the parts given replaced; the nanoseconds go when the clock
/// time is given.
fn set_parts(own: (i64, u32), date: Option<Date>, time: Option<Clock>) -> Option<(i64, u32)> {
    if date.is_none() && time.is_none() {
        return Some(own);
    }
    let mut tm = local(own.0)?;
    let mut nanos = own.1;
    if let Some((y, m, d)) = date {
        tm.tm_year = y.checked_sub(1900)?;
        tm.tm_mon = m as i32 - 1;
        tm.tm_mday = d as i32;
    }
    if let Some((h, m, s)) = time {
        tm.tm_hour = h as i32;
        tm.tm_min = m as i32;
        tm.tm_sec = s as i32;
        nanos = 0;
    }
    let secs = make(&mut tm)?;
    local(secs)?;
    Some((secs, nanos))
}

/// `secs` in local time; `None` if the C library cannot express it.
fn local(secs: i64) -> Option<libc::tm> {
    let t = libc::time_t::try_from(secs).ok()?;
    // SAFETY: a plain C struct of integers (and a pointer that may be
    // null); all-zero bytes are a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to live locals of the right types.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return None;
    }
    Some(tm)
}

/// The moment of the local time `tm` (normalised), summer time worked out
/// by the C library; `None` if it cannot be represented.
fn make(tm: &mut libc::tm) -> Option<i64> {
    tm.tm_isdst = -1;
    // `mktime` gives -1 both for an error and for one second before the
    // epoch: only errno tells them apart.
    // SAFETY: errno is a thread-local int.
    unsafe { *libc::__errno_location() = 0 };
    // SAFETY: `tm` is a valid, exclusive reference.
    let t = unsafe { libc::mktime(tm) };
    if t == -1 && io::Error::last_os_error().raw_os_error() != Some(0) {
        return None;
    }
    Some(t as i64)
}

fn split(t: SystemTime) -> (i64, u32) {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            let (s, n) = (-(d.as_secs() as i64), d.subsec_nanos());
            if n == 0 {
                (s, 0)
            } else {
                (s - 1, 1_000_000_000 - n)
            }
        }
    }
}

fn join(secs: i64, nanos: u32) -> Option<SystemTime> {
    let base = if secs >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_secs(secs as u64))?
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs(secs.unsigned_abs()))?
    };
    base.checked_add(Duration::from_nanos(u64::from(nanos)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatePlan {
    pub targets: Vec<Target>,
    pub spec: DateSpec,
    pub which: Which,
    /// The targets are the tagged files: those changed are untagged.
    pub untag: bool,
}

fn timespec((secs, nanos): (i64, u32)) -> io::Result<libc::timespec> {
    // SAFETY: a plain C struct of integers; all-zero bytes are a valid value.
    let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
    ts.tv_sec = libc::time_t::try_from(secs).map_err(|_| out_of_range())?;
    ts.tv_nsec = nanos as _;
    Ok(ts)
}

fn out_of_range() -> io::Error {
    io::Error::other("date out of range")
}

/// Changes one target (number `k` of the plan); its status afterwards, or
/// `None` for a symbolic link.
fn change(tree: &Tree, t: &Target, plan: &DatePlan, k: usize) -> io::Result<Option<libc::stat>> {
    let fd = open_target(tree, t.dir, t.name.as_ref())?;
    let st = sys::fstat(fd.as_raw_fd())?;
    if st.st_mode & libc::S_IFMT == libc::S_IFLNK {
        return Ok(None);
    }
    match t.ident {
        None => {
            return Err(io::Error::other(
                "could not be opened when the command was given, left alone",
            ))
        }
        Some(_) if !crate::chmod::is_target(tree, t, &st, &fd) => return Err(changed(t)),
        Some(_) => {}
    }
    let new = |secs: i64, nanos: i64| {
        plan.spec
            .value((secs, nanos as u32), k)
            .ok_or_else(out_of_range)
            .and_then(timespec)
    };
    // SAFETY: as in `timespec`.
    let mut omit: libc::timespec = unsafe { std::mem::zeroed() };
    omit.tv_nsec = libc::UTIME_OMIT;
    let accessed = if plan.which.accessed() {
        new(st.st_atime, st.st_atime_nsec)?
    } else {
        omit
    };
    let written = if plan.which.written() {
        new(st.st_mtime, st.st_mtime_nsec)?
    } else {
        omit
    };
    // The magic link of the descriptor leads to the file it was opened on,
    // whatever happened to its name since (`futimens` refuses a descriptor
    // opened only to name a file).
    let proc =
        CString::new(format!("/proc/self/fd/{}", fd.as_raw_fd())).expect("no NUL in a number");
    let times = [accessed, written];
    // SAFETY: `proc` is a live NUL-terminated string, `times` two timespecs.
    if unsafe { libc::utimensat(libc::AT_FDCWD, proc.as_ptr(), times.as_ptr(), 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let after = sys::fstat(fd.as_raw_fd())?;
    // The times the tree keeps are those of a fresh look after the file is
    // closed: some file systems (GVfs) round them only then.
    drop(fd);
    // Only the same file counts (another inode number only where the file
    // system makes them up).
    let fresh = open_target(tree, t.dir, t.name.as_ref())
        .ok()
        .and_then(|f| {
            let n = sys::fstat(f.as_raw_fd()).ok()?;
            let proc = std::path::PathBuf::from(format!("/proc/self/fd/{}", f.as_raw_fd()));
            let same = sys::ident_of(&n) == sys::ident_of(&after)
                || crate::durable::real_synthetic_inodes(&proc);
            (same && n.st_mode & libc::S_IFMT == after.st_mode & libc::S_IFMT).then_some(n)
        });
    Ok(Some(fresh.unwrap_or(after)))
}

/// Puts the new write time of a changed file into the tree. For a file
/// with more than one link its listed identity and new time, for
/// [`record_links`].
fn record(
    tree: &mut Tree,
    t: &Target,
    st: &libc::stat,
    plan: &DatePlan,
) -> Option<((u64, u64), SystemTime)> {
    let name = t.name.as_ref()?;
    let i = tree.files(t.dir).iter().position(|f| f.name == *name)?;
    let mut linked = None;
    if plan.which.written() {
        if let Some(m) = join(st.st_mtime, st.st_mtime_nsec as u32) {
            let e = &mut tree.files_mut(t.dir)[i];
            e.mtime = m;
            linked = (st.st_nlink > 1).then_some((e.id, m));
        }
    }
    if plan.untag {
        untag_entry(tree, t.dir, name);
    }
    linked
}

/// Gives the other listed names of files with several links their new
/// write time.
fn record_links(tree: &mut Tree, linked: &HashMap<(u64, u64), SystemTime>) {
    if linked.is_empty() {
        return;
    }
    for d in tree.attached_dirs() {
        for f in tree.files_mut(d) {
            if let Some(m) = linked.get(&f.id) {
                f.mtime = *m;
            }
        }
    }
}

/// Runs the plan; a cancelled run stops before the next target.
pub fn run(
    tree: &mut Tree,
    plan: &DatePlan,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    let mut report = OpReport::default();
    let mut linked = HashMap::new();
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
        match change(tree, t, plan, i) {
            Ok(Some(st)) => {
                linked.extend(record(tree, t, &st, plan));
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
    record_links(tree, &linked);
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
