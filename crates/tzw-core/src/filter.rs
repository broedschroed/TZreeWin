// SPDX-License-Identifier: GPL-3.0-or-later

//! File filters (spec 1.4): name, date, size and length specs.
//!
//! Layout of this file:
//! 1. public API (`Filter`, `FilterError`)
//! 2. `Date` and civil-calendar arithmetic (no external crates)
//! 3. name-spec compilation and matching
//! 4. numeric specs (date / size / length) and their combination logic
//! 5. parsing of the whole filter string
//! 6. filters suggested from a file

use crate::localtime::Zone;
use crate::tree::FileEntry;
use std::ffi::OsStr;
use std::time::SystemTime;

/// Original option I "Treat trailing '*' & no '.' as '*.*'". The original
/// default is "No" (manual, configuration options), which is used here: `abc*`
/// only matches files without extension. With `true` a spec without a period
/// that ends in `*` gets `.*` appended, so `abc*` also matches `abc.txt`.
/// Available through [`Filter::parse_with_options`].
const TRAILING_STAR_IS_STAR_DOT_STAR: bool = false;

// Original option J '"<" & ">" include specified date/size' defaults to "No":
// `<` and `>` are strict (implemented by the relation sets in `Rel`).
// Original option K 'Trailing ? matches one character' defaults to "Or less":
// a trailing run of `?` matches zero or one character each (`finish_section`).

/// Two-digit years: the manual gives no pivot, so 70-99 -> 1970-1999 and
/// 00-69 -> 2000-2069.
const YEAR_PIVOT: i32 = 70;

// ---------------------------------------------------------------------------
// 1. Public API
// ---------------------------------------------------------------------------

/// Why a filter string was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterError {
    /// An asterisk immediately followed by a question mark (`*?`).
    StarQuestion,
    /// Malformed date spec.
    BadDate,
    /// Malformed size or length spec.
    BadSize,
    /// No spec at all.
    Empty,
}

/// A parsed file filter.
/// Equality compares the parsed specs (and the label), used by caches.
#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    label: Option<String>,
    inverted: bool,
    names: NameSet,
    nums: [NumSet; NUM_KINDS],
    /// Where the calendar date of a file comes from (date specs).
    zone: Zone,
    /// The date `TODAY` was resolved with, if a date spec uses it.
    today: Option<Date>,
    /// The date specs as parsed, in order: [`Filter::rebase_today`] groups
    /// them again, since which of them form a range depends on the values.
    date_specs: Vec<NumSpec>,
}

impl Filter {
    /// Parses a filter string. `today` resolves `TODAY` and `TODAY-n`.
    /// Dates of files are taken in local time ([`Filter::in_zone`]).
    pub fn parse(s: &str, today: Date) -> Result<Filter, FilterError> {
        parse_filter(s, today, TRAILING_STAR_IS_STAR_DOT_STAR, false)
    }

    /// Like [`Filter::parse`] with option I ("Treat trailing '*' & no '.' as
    /// '*.*'") chosen explicitly.
    pub fn parse_with_options(
        s: &str,
        today: Date,
        trailing_star_is_star_dot_star: bool,
    ) -> Result<Filter, FilterError> {
        parse_filter(s, today, trailing_star_is_star_dot_star, false)
    }

    /// The default filter `*.*`.
    pub fn all() -> Filter {
        Filter::parse(
            "*.*",
            Date {
                y: 1970,
                m: 1,
                d: 1,
            },
        )
        .expect("*.* is valid")
    }

    /// Like [`Filter::parse`]; `case_sensitive` makes the name specs tell
    /// capital and small letters apart (the original never does).
    pub fn parse_cased(s: &str, today: Date, case_sensitive: bool) -> Result<Filter, FilterError> {
        let mut f = parse_filter(s, today, TRAILING_STAR_IS_STAR_DOT_STAR, case_sensitive)?;
        f.names.case_sensitive = case_sensitive;
        Ok(f)
    }

    /// The filter with the calendar dates of files taken in `zone`.
    pub fn in_zone(mut self, zone: Zone) -> Filter {
        self.zone = zone;
        self
    }

    /// The date `TODAY` and `TODAY-n` were resolved with; `None` if no
    /// spec uses them.
    pub fn today(&self) -> Option<Date> {
        self.today
    }

    /// Resolves `TODAY` and `TODAY-n` again with `today` (after midnight).
    /// A filter without them stays as it is.
    pub fn rebase_today(&mut self, today: Date) {
        if self.today.is_none() {
            return;
        }
        self.today = Some(today);
        let days = i128::from(today.days_since_epoch());
        for s in &mut self.date_specs {
            if let Some(back) = s.days_back {
                s.value = days - i128::from(back);
            }
        }
        self.nums[Kind::Date as usize] = NumSet::build(&self.date_specs);
    }

    pub fn case_sensitive(&self) -> bool {
        self.names.case_sensitive
    }

    /// Returns the filter with its overall result reversed (toggles).
    pub fn inverted(mut self) -> Filter {
        self.inverted = !self.inverted;
        self
    }

    /// The label given as `Label: specs`, if any.
    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }

    /// True for the plain `*.*` filter (not inverted, no other specs). A
    /// label does not matter, it has no effect on matching.
    pub fn is_default(&self) -> bool {
        !self.inverted
            && self.names.neg.is_empty()
            && self.names.pos.len() == 1
            && self.names.pos[0].is_match_all()
            && self.nums.iter().all(NumSet::is_empty)
    }

    /// True if the filter has `F` or `R` path length specs, i.e. callers
    /// must pass real path lengths to [`Filter::matches_with`]. Otherwise
    /// any lengths (e.g. 0) give the same result.
    pub fn needs_path_lengths(&self) -> bool {
        !self.nums[Kind::FullLen as usize].is_empty()
            || !self.nums[Kind::RelLen as usize].is_empty()
    }

    /// Matches without path context: `F` and `R` length specs both see the
    /// bare file name length.
    pub fn matches(&self, e: &FileEntry) -> bool {
        let n = e.name.to_string_lossy().chars().count();
        self.matches_with(e, n, n)
    }

    /// Matches with the full path length (`F`) and relative path length (`R`)
    /// of the entry, both in characters.
    pub fn matches_with(&self, e: &FileEntry, full_path_len: usize, rel_path_len: usize) -> bool {
        // Invalid UTF-8 must not panic: match against the lossy string.
        // Number specs are tested only if present (the date conversion and
        // the character count cost more than the comparison).
        let num = |k: Kind, v: &dyn Fn() -> i128| {
            let set = &self.nums[k as usize];
            set.is_empty() || set.matches(v())
        };
        let name = e.name.to_string_lossy();
        let ok = self.names.matches(&name)
            && num(Kind::Date, &|| {
                i128::from(self.zone.wall_secs(e.mtime).div_euclid(86_400))
            })
            && self.nums[Kind::Size as usize].matches(e.size as i128)
            && num(Kind::NameLen, &|| name.chars().count() as i128)
            && self.nums[Kind::FullLen as usize].matches(full_path_len as i128)
            && self.nums[Kind::RelLen as usize].matches(rel_path_len as i128);
        ok != self.inverted
    }
}

// ---------------------------------------------------------------------------
// 2. Date
// ---------------------------------------------------------------------------

/// A calendar date. Fields are ordered so the derived `Ord` is chronological.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub y: i32,
    pub m: u8,
    pub d: u8,
}

impl Date {
    /// Calendar date of a file time in UTC. Dates shown to the user or
    /// compared with what they typed use [`Zone::date`] instead.
    pub fn from_system_time(t: SystemTime) -> Date {
        Zone::UTC.date(t)
    }

    /// Days since 1970-01-01 (negative before).
    pub fn days_since_epoch(&self) -> i64 {
        // Howard Hinnant's days_from_civil.
        let y = i64::from(self.y) - i64::from(self.m <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let m = i64::from(self.m);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.d) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// Inverse of [`Date::days_since_epoch`].
    pub fn from_days(days: i64) -> Date {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
        let y = (yoe + era * 400 + i64::from(m <= 2)) as i32;
        Date { y, m, d }
    }
}

fn days_in_month(y: i32, m: u8) -> u8 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

/// Parses `M-D-Y` with separators `/`, `.` or `-`; year has 2 or 4 digits.
/// A first part of four digits means `Y-M-D` instead.
fn parse_date(s: &str) -> Result<Date, FilterError> {
    let parts: Vec<&str> = s.split(['/', '.', '-']).collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(FilterError::BadDate);
    }
    let num = |p: &str| p.parse::<i32>().map_err(|_| FilterError::BadDate);
    let (ms, ds, ys) = if parts[0].len() == 4 {
        (parts[1], parts[2], parts[0])
    } else {
        (parts[0], parts[1], parts[2])
    };
    let (m, d) = (num(ms)?, num(ds)?);
    let y = match ys.len() {
        2 => {
            let yy = num(ys)?;
            if yy >= YEAR_PIVOT {
                1900 + yy
            } else {
                2000 + yy
            }
        }
        4 => num(ys)?,
        _ => return Err(FilterError::BadDate),
    };
    if !(1..=12).contains(&m) || d < 1 || d > i32::from(days_in_month(y, m as u8)) {
        return Err(FilterError::BadDate);
    }
    Ok(Date {
        y,
        m: m as u8,
        d: d as u8,
    })
}

// ---------------------------------------------------------------------------
// 3. Name specs
// ---------------------------------------------------------------------------
//
// A name spec is compiled into two token lists (name section, extension
// section) which are matched separately against the file name split at its
// last period (a leading period never splits).
//
// Rules, each covered by a test in tests/filter.rs:
//   spec          compiled as                       notes
//   abc           name `abc`, ext empty             no period: trailing period added
//   abc.          name `abc`, ext empty             only period at the end: no extension
//   a.b.          name `a`, ext `b`                 trailing period ignored if not the only one
//   .bashrc       name `.bashrc`, ext empty         leading period is an ordinary character
//   abc*          name `abc*`, ext empty            option I off (default); on: ext `*`
//   *.htm*        name `*`, ext `htm*`              period is the extension period
//   ab???         `?` run at section end: 0..n      "exact number or fewer"
//   ???           only `?`: 1..n characters         "fewer, not including zero"
//   ???ab, a?b    `?` elsewhere: exactly one each
//   ???*          `?` then `*`: n or more           naturally from the above
//   *?            error StarQuestion                anywhere in a name spec
//   [a-j] [123]   character group / range           unclosed `[` is a literal
// Matching is case-insensitive: both sides are lowercased per character with
// the Unicode simple mapping (characters whose lowercase is not a single
// character stay unchanged).

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Lit(char),
    /// `?`: exactly one character.
    One,
    /// `?` in a trailing run: zero or one character.
    OptOne,
    Star,
    Class(Vec<(char, char)>),
    /// Period outside a class; only used while splitting the sections.
    Dot,
}

fn lower(c: char) -> char {
    let mut it = c.to_lowercase();
    match (it.next(), it.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

/// The letter as compared: as it is, or without its case.
fn fold(c: char, case_sensitive: bool) -> char {
    if case_sensitive {
        c
    } else {
        lower(c)
    }
}

fn tokenize(spec: &str, case_sensitive: bool) -> Vec<Tok> {
    let cs: Vec<char> = spec.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        match cs[i] {
            '*' => {
                if out.last() != Some(&Tok::Star) {
                    out.push(Tok::Star);
                }
            }
            '?' => out.push(Tok::One),
            '.' => out.push(Tok::Dot),
            '[' => match cs[i + 1..].iter().position(|&c| c == ']') {
                Some(0) | None => out.push(Tok::Lit('[')),
                Some(len) => {
                    let body: Vec<char> = cs[i + 1..i + 1 + len]
                        .iter()
                        .map(|&c| fold(c, case_sensitive))
                        .collect();
                    let mut ranges = Vec::new();
                    let mut j = 0;
                    while j < body.len() {
                        if j + 2 < body.len() && body[j + 1] == '-' {
                            ranges.push((body[j], body[j + 2]));
                            j += 3;
                        } else {
                            ranges.push((body[j], body[j]));
                            j += 1;
                        }
                    }
                    out.push(Tok::Class(ranges));
                    i += len + 1;
                }
            },
            c => out.push(Tok::Lit(fold(c, case_sensitive))),
        }
        i += 1;
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
struct NameSpec {
    name: Vec<Tok>,
    ext: Vec<Tok>,
}

/// Turns the trailing run of `?` into optional characters; a section made of
/// `?` only keeps its first one mandatory.
fn finish_section(mut toks: Vec<Tok>) -> Vec<Tok> {
    let run = toks.iter().rev().take_while(|t| **t == Tok::One).count();
    let start = toks.len() - run;
    let skip = usize::from(run == toks.len() && run > 0);
    for t in &mut toks[start + skip..] {
        *t = Tok::OptOne;
    }
    toks
}

fn dots_to_lits(toks: &mut [Tok]) {
    for t in toks {
        if *t == Tok::Dot {
            *t = Tok::Lit('.');
        }
    }
}

fn compile_name_spec(
    spec: &str,
    trailing_star: bool,
    case_sensitive: bool,
) -> Result<NameSpec, FilterError> {
    let mut toks = tokenize(spec, case_sensitive);
    if toks
        .windows(2)
        .any(|w| w[0] == Tok::Star && w[1] == Tok::One)
    {
        return Err(FilterError::StarQuestion);
    }
    // Last period that is not the leading character.
    let last_dot = |t: &[Tok]| t.iter().rposition(|x| *x == Tok::Dot).filter(|&p| p > 0);
    let dot_count = toks.iter().skip(1).filter(|t| **t == Tok::Dot).count();
    if dot_count > 1 && toks.last() == Some(&Tok::Dot) {
        toks.pop(); // trailing period, not the only one: ignored
    }
    let (mut name, mut ext) = match last_dot(&toks) {
        Some(p) => {
            let ext = toks.split_off(p + 1);
            toks.pop(); // the separating period
            (toks, ext)
        }
        None if trailing_star && toks.last() == Some(&Tok::Star) => (toks, vec![Tok::Star]),
        None => (toks, Vec::new()),
    };
    dots_to_lits(&mut name);
    dots_to_lits(&mut ext);
    Ok(NameSpec {
        name: finish_section(name),
        ext: finish_section(ext),
    })
}

impl NameSpec {
    fn is_match_all(&self) -> bool {
        self.name == [Tok::Star] && self.ext == [Tok::Star]
    }

    fn matches(&self, name: &[char], ext: &[char]) -> bool {
        match_toks(&self.name, name) && match_toks(&self.ext, ext)
    }
}

/// True if the pattern `p` matches all of `s`.
///
/// Without optional `?` the greedy [`match_greedy`]; otherwise a
/// simulation of the pattern as a nondeterministic automaton: `reach[j]`
/// says that the first `j` tokens can match the characters read so far.
/// O(|p| * |s|) time whatever the number of `*` (a backtracking matcher is
/// exponential in it). `*` matches any run, `?` exactly one character, an
/// optional `?` (see `finish_section`) zero or one, `Dot` never matches.
fn match_toks(p: &[Tok], s: &[char]) -> bool {
    if p.contains(&Tok::OptOne) {
        match_nfa(p, s)
    } else {
        match_greedy(p, s)
    }
}

/// The automaton simulation of [`match_toks`] (any pattern).
fn match_nfa(p: &[Tok], s: &[char]) -> bool {
    let n = p.len();
    // Adds what is reachable without reading a character: `*` and an
    // optional `?` may match nothing. Increasing `j` propagates chains.
    let close = |reach: &mut [bool]| {
        for j in 0..n {
            if reach[j] && matches!(p[j], Tok::Star | Tok::OptOne) {
                reach[j + 1] = true;
            }
        }
    };
    let mut reach = vec![false; n + 1];
    reach[0] = true;
    close(&mut reach);
    let mut next = vec![false; n + 1];
    for c in s {
        next.iter_mut().for_each(|x| *x = false);
        let mut any = false;
        for j in 0..n {
            if !reach[j] {
                continue;
            }
            let stay = p[j] == Tok::Star;
            let advance = one_matches(&p[j], *c);
            next[j] |= stay;
            next[j + 1] |= advance;
            any |= stay || advance;
        }
        if !any {
            return false;
        }
        close(&mut next);
        std::mem::swap(&mut reach, &mut next);
    }
    reach[n]
}

/// True if the single-character token `t` (not `*`) matches `c`.
fn one_matches(t: &Tok, c: char) -> bool {
    match t {
        Tok::One | Tok::OptOne => true,
        Tok::Lit(l) => *l == c,
        Tok::Class(r) => r.iter().any(|&(a, b)| a <= c && c <= b),
        Tok::Star | Tok::Dot => false,
    }
}

/// [`match_toks`] for patterns without optional `?`: the classic greedy
/// wildcard match that, on a mismatch, lets the most recent `*` absorb one
/// more character (O(|p| * |s|) at worst, no allocation).
fn match_greedy(p: &[Tok], s: &[char]) -> bool {
    let (mut pi, mut si) = (0, 0);
    // Position after the last `*` and the text position it was tried at.
    let mut star: Option<(usize, usize)> = None;
    while si < s.len() {
        match p.get(pi) {
            Some(Tok::Star) => {
                pi += 1;
                star = Some((pi, si));
            }
            Some(t) if one_matches(t, s[si]) => {
                pi += 1;
                si += 1;
            }
            _ => match star {
                Some((sp, ss)) => {
                    pi = sp;
                    si = ss + 1;
                    star = Some((sp, ss + 1));
                }
                None => return false,
            },
        }
    }
    p[pi..].iter().all(|t| *t == Tok::Star)
}

/// Splits a file name at its last period; a leading period never splits.
fn split_file_name(name: &[char]) -> (&[char], &[char]) {
    match name.iter().rposition(|&c| c == '.').filter(|&p| p > 0) {
        Some(p) => (&name[..p], &name[p + 1..]),
        None => (name, &[]),
    }
}

/// Positive specs are OR-ed, negative specs are AND NOT; with only negative
/// specs `*.*` is assumed. No name specs at all matches everything.
#[derive(Debug, Clone, Default, PartialEq)]
struct NameSet {
    pos: Vec<NameSpec>,
    neg: Vec<NameSpec>,
    case_sensitive: bool,
}

impl NameSet {
    fn matches(&self, file_name: &str) -> bool {
        let cs = self.case_sensitive;
        let chars: Vec<char> = file_name.chars().map(|c| fold(c, cs)).collect();
        let (n, x) = split_file_name(&chars);
        (self.pos.is_empty() || self.pos.iter().any(|s| s.matches(n, x)))
            && !self.neg.iter().any(|s| s.matches(n, x))
    }
}

// ---------------------------------------------------------------------------
// 4. Numeric specs (date, size, lengths)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Date,
    Size,
    NameLen,
    FullLen,
    RelLen,
}
const NUM_KINDS: usize = 5;

/// Set of accepted orderings of file value versus spec value.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rel {
    lt: bool,
    eq: bool,
    gt: bool,
}

impl Rel {
    fn test(self, v: i128, spec: i128) -> bool {
        (self.lt && v < spec) || (self.eq && v == spec) || (self.gt && v > spec)
    }
    fn negated(self) -> Rel {
        Rel {
            lt: !self.lt,
            eq: !self.eq,
            gt: !self.gt,
        }
    }
    /// "-=" and "<>" are the only negative specs.
    fn is_not_equal(self) -> bool {
        self.lt && self.gt && !self.eq
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct NumSpec {
    rel: Rel,
    value: i128,
    /// `TODAY-n`: the `n` (0 for `TODAY`), to resolve it again.
    days_back: Option<i64>,
}

/// Positive specs are OR-ed, except a `>`-type spec immediately followed by a
/// `<`-type spec with a not smaller value: those two form an AND range.
/// ("Immediately" is evaluated among the specs of one kind.) Negative specs
/// (not equal) are AND NOT. A kind without specs accepts everything.
#[derive(Debug, Clone, Default, PartialEq)]
struct NumSet {
    groups: Vec<Vec<NumSpec>>,
    not_equal: Vec<NumSpec>,
}

impl NumSet {
    fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.not_equal.is_empty()
    }

    fn matches(&self, v: i128) -> bool {
        (self.groups.is_empty()
            || self
                .groups
                .iter()
                .any(|g| g.iter().all(|s| s.rel.test(v, s.value))))
            && !self.not_equal.iter().any(|s| s.value == v)
    }

    fn build(specs: &[NumSpec]) -> NumSet {
        let mut set = NumSet::default();
        let mut i = 0;
        while i < specs.len() {
            let s = specs[i];
            if s.rel.is_not_equal() {
                set.not_equal.push(s);
            } else if let Some(next) = specs
                .get(i + 1)
                .filter(|n| s.rel.gt && !s.rel.lt && n.rel.lt && !n.rel.gt && s.value <= n.value)
            {
                set.groups.push(vec![s, *next]);
                i += 1;
            } else {
                set.groups.push(vec![s]);
            }
            i += 1;
        }
        set
    }
}

fn parse_num_spec(text: &str, neg: bool, today: Date) -> Result<(Kind, NumSpec), FilterError> {
    let op_len = text
        .chars()
        .take_while(|c| matches!(c, '<' | '=' | '>'))
        .count();
    let (op, operand) = text.split_at(op_len);
    let kind_char = operand.chars().next().map(|c| c.to_ascii_lowercase());
    let (kind, digits) = match kind_char {
        Some('s') => (Kind::Size, &operand[1..]),
        Some('l') => (Kind::NameLen, &operand[1..]),
        Some('f') => (Kind::FullLen, &operand[1..]),
        Some('r') => (Kind::RelLen, &operand[1..]),
        _ => (Kind::Date, operand),
    };
    let err = if kind == Kind::Date {
        FilterError::BadDate
    } else {
        FilterError::BadSize
    };
    let rel = match op {
        "<" => Rel {
            lt: true,
            eq: false,
            gt: false,
        },
        "=" => Rel {
            lt: false,
            eq: true,
            gt: false,
        },
        ">" => Rel {
            lt: false,
            eq: false,
            gt: true,
        },
        "<>" | "><" => Rel {
            lt: true,
            eq: false,
            gt: true,
        },
        "=>" | ">=" => Rel {
            lt: false,
            eq: true,
            gt: true,
        },
        "=<" | "<=" => Rel {
            lt: true,
            eq: true,
            gt: false,
        },
        _ => return Err(err),
    };
    let rel = if neg { rel.negated() } else { rel };
    let mut days_back = None;
    let value = if kind == Kind::Date {
        let up = digits.to_ascii_uppercase();
        let date = if up == "TODAY" {
            days_back = Some(0);
            today.days_since_epoch()
        } else if let Some(n) = up.strip_prefix("TODAY-") {
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                return Err(err);
            }
            let n = n.parse::<i64>().map_err(|_| err)?;
            days_back = Some(n);
            today.days_since_epoch() - n
        } else {
            parse_date(digits)?.days_since_epoch()
        };
        i128::from(date)
    } else {
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(err);
        }
        digits.parse::<u64>().map_err(|_| err)?.into()
    };
    Ok((
        kind,
        NumSpec {
            rel,
            value,
            days_back,
        },
    ))
}

// ---------------------------------------------------------------------------
// 5. Parsing the filter string
// ---------------------------------------------------------------------------

struct RawSpec {
    neg: bool,
    /// Started with a double quote: always a name spec, never `<`, `=`, `>`.
    quoted: bool,
    text: String,
}

fn is_sep(c: char) -> bool {
    c == ',' || c == ';' || c.is_whitespace()
}

/// Splits on `,` `;` and whitespace outside double quotes. A leading unquoted
/// `-` negates the spec; the quotes themselves are dropped.
fn split_specs(s: &str) -> Vec<RawSpec> {
    let mut out = Vec::new();
    let mut it = s.chars().peekable();
    loop {
        while it.next_if(|&c| is_sep(c)).is_some() {}
        if it.peek().is_none() {
            break;
        }
        let neg = it.next_if_eq(&'-').is_some();
        let quoted = it.peek() == Some(&'"');
        let (mut text, mut in_q) = (String::new(), false);
        while let Some(&c) = it.peek() {
            if c == '"' {
                in_q = !in_q;
            } else if !in_q && is_sep(c) {
                break;
            } else {
                text.push(c);
            }
            it.next();
        }
        if !text.is_empty() {
            out.push(RawSpec { neg, quoted, text });
        }
    }
    out
}

/// `Label: specs`, optionally with the whole filter in quotes. The label is
/// the text before the first colon if it holds no filter characters. (An
/// unquoted name spec containing a colon is therefore read as a label.)
fn split_label(s: &str) -> (Option<String>, &str) {
    let Some(idx) = s.find(':') else {
        return (None, s);
    };
    let head = s[..idx].trim_start();
    let (head, quoted) = match head.strip_prefix('"') {
        Some(h) => (h, true),
        None => (head, false),
    };
    let label = head.trim();
    if label.is_empty()
        || label.starts_with('-')
        || label.contains(['*', '?', '[', ']', '<', '=', '>', ',', ';', '"'])
    {
        return (None, s);
    }
    let rest = s[idx + 1..].trim();
    let rest = if quoted {
        rest.strip_suffix('"').unwrap_or(rest)
    } else {
        rest
    };
    (Some(label.to_string()), rest)
}

fn parse_filter(
    s: &str,
    today: Date,
    trailing_star: bool,
    case_sensitive: bool,
) -> Result<Filter, FilterError> {
    let (label, body) = split_label(s);
    let mut names = NameSet::default();
    let mut by_kind: [Vec<NumSpec>; NUM_KINDS] = Default::default();
    let mut uses_today = false;
    let specs = split_specs(body);
    if specs.is_empty() {
        return Err(FilterError::Empty);
    }
    for sp in specs {
        if !sp.quoted && sp.text.starts_with(['<', '=', '>']) {
            let (kind, n) = parse_num_spec(&sp.text, sp.neg, today)?;
            uses_today |= n.days_back.is_some();
            by_kind[kind as usize].push(n);
        } else {
            let spec = compile_name_spec(&sp.text, trailing_star, case_sensitive)?;
            if sp.neg {
                names.neg.push(spec);
            } else {
                names.pos.push(spec);
            }
        }
    }
    Ok(Filter {
        label,
        inverted: false,
        names,
        date_specs: by_kind[Kind::Date as usize].clone(),
        nums: by_kind.map(|v| NumSet::build(&v)),
        zone: Zone::Local,
        today: uses_today.then_some(today),
    })
}

// ---------------------------------------------------------------------------
// 6. Filters suggested from a file
// ---------------------------------------------------------------------------

/// Filters built from a file (Tab in the filter line): `name.ext`, `name.*`,
/// `*.ext`, `=s<size>` and `=YYYY-MM-DD` (the date in `zone`, as the filter
/// takes it). Each of them matches that file; the name is read literally.
pub fn filter_suggestions(name: &OsStr, size: u64, mtime: SystemTime, zone: Zone) -> [String; 5] {
    let chars: Vec<char> = name.to_string_lossy().chars().collect();
    let (stem, ext) = split_file_name(&chars);
    let has_period = stem.len() < chars.len();
    let (stem_spec, ext_spec) = (literal_spec(stem), literal_spec(ext));
    let mut whole = stem_spec.clone();
    if has_period {
        whole.push('.');
        whole.push_str(&ext_spec);
        // A name ending in a period: of several periods the parser ignores a
        // trailing one, so one more is needed.
        if ext.is_empty() && stem.iter().skip(1).any(|&c| c == '.') {
            whole.push('.');
        }
    }
    let date = zone.date(mtime);
    [
        quote_spec(whole),
        quote_spec(format!("{stem_spec}.*")),
        quote_spec(format!("*.{ext_spec}")),
        format!("=s{size}"),
        format!("={:04}-{:02}-{:02}", date.y, date.m, date.d),
    ]
}

/// A part of a file name as a name spec that means just these characters.
/// Wildcards, `[` and `:` (which would end a label) become one-character
/// groups; what a spec cannot express becomes `?`.
fn literal_spec(part: &[char]) -> String {
    part.iter()
        .map(|&c| match c {
            '*' | '?' | '[' | ':' => format!("[{c}]"),
            // A quote is always dropped; U+FFFD stands for invalid bytes.
            '"' | char::REPLACEMENT_CHARACTER => "?".into(),
            c if c.is_control() => "?".into(),
            c => c.into(),
        })
        .collect()
}

/// Quotes a name spec that would be split, negated or read as a number spec.
fn quote_spec(spec: String) -> String {
    if spec.starts_with(['-', '<', '=', '>']) || spec.contains(is_sep) {
        format!("\"{spec}\"")
    } else {
        spec
    }
}

#[cfg(test)]
mod match_tests {
    use super::*;

    /// The former backtracking matcher (exponential, but obviously right).
    fn reference(p: &[Tok], s: &[char]) -> bool {
        let Some((first, rest)) = p.split_first() else {
            return s.is_empty();
        };
        match first {
            Tok::Star => (0..=s.len()).any(|k| reference(rest, &s[k..])),
            Tok::OptOne => reference(rest, s) || (!s.is_empty() && reference(rest, &s[1..])),
            t => s.first().is_some_and(|c| one_matches(t, *c)) && reference(rest, &s[1..]),
        }
    }

    fn all<T: Clone>(alphabet: &[T], max: usize) -> Vec<Vec<T>> {
        let mut out = vec![Vec::new()];
        let mut level = vec![Vec::new()];
        for _ in 0..max {
            let mut next = Vec::new();
            for v in &level {
                for a in alphabet {
                    let mut w: Vec<T> = v.clone();
                    w.push(a.clone());
                    next.push(w);
                }
            }
            out.extend(next.iter().cloned());
            level = next;
        }
        out
    }

    #[test]
    fn greedy_and_automaton_agree_with_backtracking() {
        let toks = [
            Tok::Star,
            Tok::One,
            Tok::OptOne,
            Tok::Lit('a'),
            Tok::Lit('b'),
            Tok::Class(vec![('a', 'a')]),
            Tok::Dot,
        ];
        let texts = all(&['a', 'b', 'c'], 5);
        for p in all(&toks, 4) {
            for s in &texts {
                let want = reference(&p, s);
                assert_eq!(match_nfa(&p, s), want, "nfa {p:?} {s:?}");
                if !p.contains(&Tok::OptOne) {
                    assert_eq!(match_greedy(&p, s), want, "greedy {p:?} {s:?}");
                }
                assert_eq!(match_toks(&p, s), want);
            }
        }
    }
}
