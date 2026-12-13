// SPDX-License-Identifier: GPL-3.0-or-later

//! Rename extras (manual 3.3, 3.3.1.14 to 3.3.1.19): colon pairs `:...:`
//! that insert sequential numbers, date and time or directory names, and
//! `|` to chain several operations.
//!
//! What a colon pair may hold: digits (a number counting up from there,
//! `4i` / `4d` in front for the step and direction, `x` = number of files,
//! `0x` = one less), `dd mm yy yyyy cc jjj hh nn ss t tt` (a leading `a`,
//! `c` or `w` takes the file's last access, creation or last write instead
//! of now), `%6` (current directory), `%j6` (the other side's directory in
//! a Split Screen), `<...>` (literal text), the wildcards `*` `?` `/`, and
//! any character that is not a letter. `%v` (volume name) is not there.

use std::ffi::{OsStr, OsString};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::rename::{find_replace_ops, try_apply_mask, valid_ops, MaskError};

/// A local date and time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stamp {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    /// 1 to 366.
    pub yday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub nanos: u32,
}

impl Stamp {
    /// `t` in local time; all zero if it is out of range.
    pub fn local(t: SystemTime) -> Stamp {
        let (secs, nanos) = match t.duration_since(UNIX_EPOCH) {
            Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
            Err(e) => (-(e.duration().as_secs() as i64), 0),
        };
        let secs = secs as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
            return Stamp::default();
        }
        Stamp {
            year: i64::from(tm.tm_year) + 1900,
            month: tm.tm_mon as u32 + 1,
            day: tm.tm_mday as u32,
            yday: tm.tm_yday as u32 + 1,
            hour: tm.tm_hour as u32,
            minute: tm.tm_min as u32,
            second: tm.tm_sec as u32,
            nanos,
        }
    }
}

/// What a colon pair can insert, for one file.
#[derive(Debug, Clone, Default)]
pub struct Ctx {
    /// Position of the file among those renamed, from 0.
    pub index: usize,
    pub count: usize,
    pub now: Stamp,
    pub accessed: Stamp,
    pub modified: Stamp,
    pub created: Stamp,
    pub dir_name: String,
    pub other_dir_name: String,
}

/// Where a number starts.
#[derive(Debug, Clone, Copy)]
enum Start {
    Given {
        value: u64,
        width: usize,
    },
    /// The number of files, less `0` or `1`.
    Count {
        less: u64,
    },
}

#[derive(Debug, Clone, Copy)]
enum Elem {
    /// Inserted as it is.
    Lit(char),
    /// A wildcard of the surrounding mask.
    Wild(char),
    /// `step` is 0 for a plain file count.
    Number {
        step: i64,
        start: Start,
    },
    Field(Field),
    DirName,
    OtherDirName,
}

#[derive(Debug, Clone, Copy)]
enum Field {
    Year,
    ShortYear,
    Century,
    YearDay,
    Day,
    Month,
    Hour,
    Minute,
    Second,
    Tenths,
    Hundredths,
}

/// Longest first, so `yyyy` is not two `yy`.
const FIELDS: [(&str, Field); 11] = [
    ("yyyy", Field::Year),
    ("jjj", Field::YearDay),
    ("yy", Field::ShortYear),
    ("cc", Field::Century),
    ("dd", Field::Day),
    ("mm", Field::Month),
    ("hh", Field::Hour),
    ("nn", Field::Minute),
    ("ss", Field::Second),
    ("tt", Field::Hundredths),
    ("t", Field::Tenths),
];

#[derive(Debug)]
struct Pair {
    /// `a`, `c` or `w` in front: which time of the file.
    source: Option<char>,
    elems: Vec<Elem>,
}

#[derive(Debug)]
enum Part {
    Text(String),
    Pair(Pair),
}

/// The leading digits of `s` as a number, and the rest.
fn digits(s: &str) -> (&str, &str) {
    let n = s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    s.split_at(n)
}

/// A number element at the start of `s`, if there is one.
fn number(s: &str) -> Result<Option<(Elem, &str)>, MaskError> {
    let (first, rest) = digits(s);
    let mut letters = rest.chars();
    let dir = letters.next().map(|c| c.to_ascii_lowercase());
    let after = letters.as_str();
    let steps = matches!(dir, Some('i' | 'd'))
        && after.starts_with(|c: char| c.is_ascii_digit() || c == 'x' || c == 'X');
    let too_long = |_| MaskError::Unsupported;
    let (step, start_digits, rest) = if steps {
        let step: i64 = if first.is_empty() {
            1
        } else {
            first.parse().map_err(too_long)?
        };
        let step = if dir == Some('d') { -step } else { step };
        let (start, rest) = digits(after);
        (Some(step), start, rest)
    } else {
        (None, first, rest)
    };
    if let Some(rest) = rest.strip_prefix(['x', 'X']) {
        let less = match start_digits {
            "" => 0,
            "0" => 1,
            _ => return Err(MaskError::Unsupported),
        };
        let start = Start::Count { less };
        let step = step.unwrap_or(0);
        return Ok(Some((Elem::Number { step, start }, rest)));
    }
    if start_digits.is_empty() {
        return Ok(None);
    }
    let start = Start::Given {
        value: start_digits.parse().map_err(too_long)?,
        width: start_digits.len(),
    };
    let step = step.unwrap_or(1);
    Ok(Some((Elem::Number { step, start }, rest)))
}

fn parse_pair(body: &str) -> Result<Pair, MaskError> {
    let mut s = body;
    // An odd number of leading `c` is one selector and then centuries.
    let cs = s
        .chars()
        .take_while(|c| c.eq_ignore_ascii_case(&'c'))
        .count();
    let source = match s.chars().next().map(|c| c.to_ascii_lowercase()) {
        Some(c @ ('a' | 'w')) => Some(c),
        Some('c') if cs % 2 == 1 => Some('c'),
        _ => None,
    };
    if source.is_some() {
        s = &s[1..];
    }
    let mut elems = Vec::new();
    while let Some(c) = s.chars().next() {
        if let Some((elem, rest)) = number(s)? {
            // A wildcard must not follow a number directly.
            if rest.starts_with(['*', '?', '/']) {
                return Err(MaskError::Unsupported);
            }
            elems.push(elem);
            s = rest;
            continue;
        }
        if let Some(rest) = s.strip_prefix('<') {
            let end = rest.find('>').ok_or(MaskError::BadInsertion)?;
            elems.extend(rest[..end].chars().map(Elem::Lit));
            s = &rest[end + 1..];
            continue;
        }
        if let Some(rest) = s.strip_prefix("%6") {
            elems.push(Elem::DirName);
            s = rest;
            continue;
        }
        if let Some(rest) = s.strip_prefix("%j6").or_else(|| s.strip_prefix("%J6")) {
            elems.push(Elem::OtherDirName);
            s = rest;
            continue;
        }
        let field = FIELDS.iter().find(|(name, _)| {
            s.get(..name.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(name))
        });
        if let Some(&(name, field)) = field {
            elems.push(Elem::Field(field));
            s = &s[name.len()..];
            continue;
        }
        if c.is_alphabetic() || c == '>' {
            return Err(MaskError::Unsupported);
        }
        elems.push(match c {
            '*' | '?' | '/' => Elem::Wild(c),
            c => Elem::Lit(c),
        });
        s = &s[c.len_utf8()..];
    }
    if elems.is_empty() {
        return Err(MaskError::Unsupported);
    }
    Ok(Pair { source, elems })
}

/// The text between the colon pairs, and the pairs.
fn parse_mask(mask: &str) -> Result<Vec<Part>, MaskError> {
    let mut parts = Vec::new();
    for (i, piece) in mask.split(':').enumerate() {
        parts.push(if i % 2 == 0 {
            Part::Text(piece.to_owned())
        } else {
            Part::Pair(parse_pair(piece)?)
        });
    }
    // An even number of pieces: a colon without its partner.
    if parts.len() % 2 == 0 {
        return Err(MaskError::Unsupported);
    }
    Ok(parts)
}

/// Appends `text` as characters to be inserted as they are.
fn literal(out: &mut String, text: &str) {
    for c in text.chars() {
        out.push('\0');
        out.push(c);
    }
}

fn field(out: &mut String, f: Field, t: &Stamp) {
    let tenths = t.nanos / 100_000_000;
    let hundredths = t.nanos / 10_000_000;
    let text = match f {
        Field::Year => format!("{:04}", t.year),
        Field::ShortYear => format!("{:02}", t.year.rem_euclid(100)),
        Field::Century => format!("{:02}", t.year.div_euclid(100)),
        Field::YearDay => format!("{:03}", t.yday),
        Field::Day => format!("{:02}", t.day),
        Field::Month => format!("{:02}", t.month),
        Field::Hour => format!("{:02}", t.hour),
        Field::Minute => format!("{:02}", t.minute),
        Field::Second => format!("{:02}", t.second),
        Field::Tenths => format!("{tenths}"),
        Field::Hundredths => format!("{hundredths:02}"),
    };
    literal(out, &text);
}

/// The mask with every colon pair replaced by what it stands for.
fn expand(mask: &str, ctx: &Ctx) -> Result<String, MaskError> {
    let parts = parse_mask(mask)?;
    // All given start values are the last one given.
    let shared = (parts.iter())
        .filter_map(|p| match p {
            Part::Pair(p) => Some(&p.elems),
            Part::Text(_) => None,
        })
        .flatten()
        .filter_map(|e| match e {
            Elem::Number {
                start: Start::Given { value, width },
                ..
            } => Some((*value, *width)),
            _ => None,
        })
        .next_back();
    let mut out = String::new();
    for part in &parts {
        let pair = match part {
            Part::Text(t) => {
                out.push_str(t);
                continue;
            }
            Part::Pair(p) => p,
        };
        let time = match pair.source {
            Some('a') => &ctx.accessed,
            Some('c') => &ctx.created,
            Some(_) => &ctx.modified,
            None => &ctx.now,
        };
        for elem in &pair.elems {
            match *elem {
                Elem::Lit(c) => literal(&mut out, c.encode_utf8(&mut [0; 4])),
                Elem::Wild(c) => out.push(c),
                Elem::Field(f) => field(&mut out, f, time),
                Elem::DirName => literal(&mut out, &ctx.dir_name),
                Elem::OtherDirName => literal(&mut out, &ctx.other_dir_name),
                Elem::Number { step, start } => {
                    let (value, width) = match start {
                        Start::Given { value, width } => shared.unwrap_or((value, width)),
                        Start::Count { less } => ((ctx.count as u64).saturating_sub(less), 1),
                    };
                    let moved = i128::from(value) + i128::from(step) * ctx.index as i128;
                    // Below zero it stays zero; the names then collide and
                    // are reported.
                    let moved = moved.max(0);
                    literal(&mut out, &format!("{moved:0width$}"));
                }
            }
        }
    }
    Ok(out)
}

/// One step of a chain.
enum Op<'a> {
    Mask(&'a str),
    Replace {
        find: &'a str,
        replace: &'a str,
        codes: &'a str,
    },
}

/// Splits at the `|` that are not inside an `"old"new"` string.
fn operations(text: &str) -> Result<Vec<Op<'_>>, MaskError> {
    let mut ops = Vec::new();
    let mut rest = text;
    loop {
        let (op, tail) = if let Some(quoted) = rest.strip_prefix('"') {
            let mut parts = quoted.splitn(3, '"');
            let (Some(find), Some(replace), Some(after)) =
                (parts.next(), parts.next(), parts.next())
            else {
                return Err(MaskError::Unsupported);
            };
            let (codes, tail) = match after.split_once('|') {
                Some((codes, tail)) => (codes, Some(tail)),
                None => (after, None),
            };
            if !valid_ops(codes) {
                return Err(MaskError::Unsupported);
            }
            let op = Op::Replace {
                find,
                replace,
                codes,
            };
            (op, tail)
        } else {
            let (mask, tail) = match rest.split_once('|') {
                Some((mask, tail)) => (mask, Some(tail)),
                None => (rest, None),
            };
            if mask.is_empty() {
                return Err(MaskError::Unsupported);
            }
            (Op::Mask(mask), tail)
        };
        ops.push(op);
        match tail {
            Some(t) => rest = t,
            None => return Ok(ops),
        }
    }
}

/// True if `text` has a colon pair or a chain, so it needs this module.
pub fn needed(text: &str) -> bool {
    match operations(text) {
        Ok(ops) => ops.len() > 1 || matches!(ops[..], [Op::Mask(m)] if m.contains(':')),
        Err(_) => text.contains([':', '|']),
    }
}

/// The new name of `name` after all operations of `text`.
pub fn apply(name: &OsStr, text: &str, ctx: &Ctx) -> Result<OsString, MaskError> {
    let mut name = name.to_owned();
    for op in operations(text)? {
        name = match op {
            Op::Mask(mask) => try_apply_mask(&name, &expand(mask, ctx)?)?,
            Op::Replace {
                find,
                replace,
                codes,
            } => find_replace_ops(&name, find, replace, codes),
        };
    }
    Ok(name)
}
