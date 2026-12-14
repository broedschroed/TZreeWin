// SPDX-License-Identifier: GPL-3.0-or-later

//! Viewer search strings and the chunked byte search (manual 3.8.4).
//!
//! - Text, Hex (pairs of hex digits, spaces optional) or Unicode (the text
//!   as UTF-16LE) strings of at most 255 characters (F4 in the prompt).
//! - Case-insensitive matching (F2) covers every letter with an upper and a
//!   lower form of the same length (umlauts, Greek, Cyrillic), in the
//!   encoding searched (UTF-8 or UTF-16LE); the default is case-insensitive
//!   (ruling: the manual does not say).
//! - Text strings: a `*` with characters on both sides stands for any
//!   run of characters (possibly none) inside one line; a `*` at the start
//!   or end of the string turns all `*` into plain characters.
//! - The search runs in chunks of [`SEARCH_CHUNK`] bytes so the UI can
//!   search a few chunks per key or timer tick and stays responsive.

use super::charset::Charset;
use super::source::Source;

/// Bytes searched per step.
pub const SEARCH_CHUNK: usize = 256 * 1024;

/// Longest search string (characters, manual 3.8.4).
pub const MAX_NEEDLE: usize = 255;

/// How far an embedded `*` may reach (bytes).
const WILDCARD_SPAN: usize = super::layout::LINE_CAP;

/// What the search string means (F4 in the search prompt).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchKind {
    Text,
    Hex,
    /// The text encoded as UTF-16LE.
    Unicode,
}

impl SearchKind {
    pub fn next(self) -> SearchKind {
        match self {
            SearchKind::Text => SearchKind::Hex,
            SearchKind::Hex => SearchKind::Unicode,
            SearchKind::Unicode => SearchKind::Text,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            SearchKind::Text => "text",
            SearchKind::Hex => "hex",
            SearchKind::Unicode => "unicode",
        }
    }
}

/// A parsed search string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSpec {
    /// The string as entered.
    pub text: String,
    pub kind: SearchKind,
    pub case_insensitive: bool,
    /// The character set a text string is encoded in.
    pub charset: Charset,
    /// Byte parts separated by embedded `*` (one part: a plain string),
    /// as entered.
    parts: Vec<Vec<u8>>,
    /// The parts with every letter in its other case, where it has one of
    /// the same length and the search ignores case; byte for byte as long.
    other: Vec<Vec<u8>>,
    /// The lengths of the characters of each part: a character matches in
    /// one case or the other as a whole.
    units: Vec<Vec<usize>>,
}

/// The other case of `c`, if it is one character.
fn other_case(c: char) -> Option<char> {
    let single = |it: &mut dyn Iterator<Item = char>| {
        let first = it.next()?;
        (it.next().is_none() && first != c).then_some(first)
    };
    single(&mut c.to_lowercase()).or_else(|| single(&mut c.to_uppercase()))
}

/// The bytes of one part in the other case, and its character lengths.
fn fold_part(
    part: &[u8],
    kind: SearchKind,
    case_insensitive: bool,
    charset: Charset,
) -> (Vec<u8>, Vec<usize>) {
    let chars: Option<Vec<char>> = match kind {
        SearchKind::Text if charset != Charset::Utf8 => {
            Some(part.iter().map(|&b| charset.decode(b)).collect())
        }
        SearchKind::Text => std::str::from_utf8(part).ok().map(|s| s.chars().collect()),
        SearchKind::Unicode => {
            let units: Vec<u16> = part
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&b| u16::from_le_bytes(b))
                .collect();
            String::from_utf16(&units).ok().map(|s| s.chars().collect())
        }
        SearchKind::Hex => None,
    };
    let Some(chars) = chars else {
        // Raw bytes: ASCII letters only, none for a hex string.
        let other = part
            .iter()
            .map(|&b| match kind {
                SearchKind::Text if case_insensitive && b.is_ascii_lowercase() => b - 32,
                SearchKind::Text if case_insensitive && b.is_ascii_uppercase() => b + 32,
                _ => b,
            })
            .collect();
        return (other, vec![1; part.len()]);
    };
    let encode = |c: char| -> Option<Vec<u8>> {
        match kind {
            SearchKind::Unicode => Some(
                c.encode_utf16(&mut [0; 2])
                    .iter()
                    .flat_map(|u| u.to_le_bytes())
                    .collect(),
            ),
            _ => charset.encode(c),
        }
    };
    let mut other = Vec::with_capacity(part.len());
    let mut units = Vec::with_capacity(chars.len());
    let mut at = 0;
    for c in chars {
        // The bytes as they are in the part: `c` came from them.
        let len = encode(c).map_or(1, |b| b.len());
        let own = &part[at..at + len];
        at += len;
        let folded = case_insensitive
            .then(|| other_case(c))
            .flatten()
            .and_then(encode)
            .filter(|o| o.len() == len);
        units.push(len);
        other.extend_from_slice(folded.as_deref().unwrap_or(own));
    }
    (other, units)
}

impl SearchSpec {
    /// Parses `text`; errors are messages for the user.
    pub fn parse(
        text: &str,
        kind: SearchKind,
        case_insensitive: bool,
    ) -> Result<SearchSpec, String> {
        SearchSpec::parse_in(text, kind, case_insensitive, Charset::Utf8)
    }

    /// [`SearchSpec::parse`] with the character set of a text string.
    pub fn parse_in(
        text: &str,
        kind: SearchKind,
        case_insensitive: bool,
        charset: Charset,
    ) -> Result<SearchSpec, String> {
        if text.is_empty() {
            return Err("Empty search string".into());
        }
        if text.chars().count() > MAX_NEEDLE {
            return Err(format!("Search string longer than {MAX_NEEDLE} characters"));
        }
        let encode = |s: &str| -> Result<Vec<u8>, String> {
            let mut out = Vec::with_capacity(s.len());
            for c in s.chars() {
                let bytes = charset
                    .encode(c)
                    .ok_or_else(|| format!("{} has no `{c}`", charset.name()))?;
                out.extend(bytes);
            }
            Ok(out)
        };
        let raw_parts: Vec<Vec<u8>> = match kind {
            SearchKind::Hex => vec![parse_hex(text)?],
            SearchKind::Unicode => vec![text.encode_utf16().flat_map(u16::to_le_bytes).collect()],
            SearchKind::Text => {
                let literal = text.starts_with('*') || text.ends_with('*') || !text.contains('*');
                if literal {
                    vec![encode(text)?]
                } else {
                    text.split('*')
                        .filter(|p| !p.is_empty())
                        .map(encode)
                        .collect::<Result<_, _>>()?
                }
            }
        };
        Ok(SearchSpec::from_parts(
            text.to_string(),
            raw_parts,
            kind,
            case_insensitive,
            charset,
        ))
    }

    /// A plain byte string.
    /// `needle` must not be empty (the callers check).
    pub(crate) fn bytes(needle: &[u8], case_insensitive: bool) -> SearchSpec {
        SearchSpec::from_parts(
            String::from_utf8_lossy(needle).into_owned(),
            vec![needle.to_vec()],
            SearchKind::Text,
            case_insensitive,
            Charset::Utf8,
        )
    }

    fn from_parts(
        text: String,
        parts: Vec<Vec<u8>>,
        kind: SearchKind,
        case_insensitive: bool,
        charset: Charset,
    ) -> SearchSpec {
        let (other, units) = parts
            .iter()
            .map(|p| fold_part(p, kind, case_insensitive, charset))
            .unzip();
        SearchSpec {
            text,
            kind,
            case_insensitive,
            charset,
            parts,
            other,
            units,
        }
    }

    fn wildcard(&self) -> bool {
        self.parts.len() > 1
    }

    /// Bytes past a match start the matcher may look at.
    fn reach(&self) -> usize {
        if self.wildcard() {
            WILDCARD_SPAN + self.parts.iter().map(Vec::len).sum::<usize>()
        } else {
            self.parts[0].len()
        }
    }

    fn part_at(&self, k: usize, hay: &[u8], at: usize) -> bool {
        let p = &self.parts[k];
        let o = &self.other[k];
        if hay.len() < at + p.len() {
            return false;
        }
        let hay = &hay[at..at + p.len()];
        let mut i = 0;
        self.units[k].iter().all(|&n| {
            let r = i..i + n;
            i += n;
            hay[r.clone()] == p[r.clone()] || hay[r.clone()] == o[r]
        })
    }

    /// The match starting at `at` (relative to `hay`, which starts at file
    /// offset `base`), as an absolute range.
    fn match_at(&self, hay: &[u8], base: usize, at: usize) -> Option<(usize, usize)> {
        if !self.part_at(0, hay, at) {
            return None;
        }
        let mut pos = at + self.parts[0].len();
        if self.wildcard() {
            // The line end from the bytes already fetched (they reach
            // WILDCARD_SPAN past the chunk): no file access per candidate.
            let lim = (pos + WILDCARD_SPAN).min(hay.len());
            let line_end = hay[pos.min(lim)..lim]
                .iter()
                .position(|&b| b == b'\n' || b == b'\r')
                .map_or(lim, |i| pos + i);
            for k in 1..self.parts.len() {
                let len = self.parts[k].len();
                let end = line_end.min(hay.len());
                let found = (pos..=end.saturating_sub(len))
                    .find(|&i| i + len <= end && self.part_at(k, hay, i))?;
                pos = found + len;
            }
        }
        Some((base + at, base + pos))
    }

    /// Candidate starts: positions whose first byte can begin a match.
    fn first_matches(&self, b: u8) -> bool {
        b == self.parts[0][0] || b == self.other[0][0]
    }
}

fn parse_hex(text: &str) -> Result<Vec<u8>, String> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let bad = || "Hex string: pairs of hex digits separated by spaces".to_string();
    if digits.is_empty()
        || !digits.len().is_multiple_of(2)
        || !digits.iter().all(u8::is_ascii_hexdigit)
    {
        return Err(bad());
    }
    for tok in text.split_whitespace() {
        if !tok.len().is_multiple_of(2) {
            return Err(bad());
        }
    }
    digits
        .chunks(2)
        .map(|c| {
            std::str::from_utf8(c)
                .ok()
                .and_then(|s| u8::from_str_radix(s, 16).ok())
                .ok_or_else(bad)
        })
        .collect()
}

/// Result of one search step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Found(usize, usize),
    /// Nothing in the searched range; continue at this position.
    Continue(usize),
    /// Reached the end (forward) or the start (backward).
    NotFound,
}

/// Forward: the first match starting in `from..from + SEARCH_CHUNK`.
pub(crate) fn step_forward(src: &Source, spec: &SearchSpec, from: usize) -> Step {
    let len = src.safe_len();
    if from >= len {
        return Step::NotFound;
    }
    let chunk_end = from.saturating_add(SEARCH_CHUNK).min(len);
    let hay = src.get(from, chunk_end.saturating_add(spec.reach()));
    let limit = (chunk_end - from).min(hay.len());
    let mut i = 0;
    while i < limit {
        let Some(k) = hay[i..limit].iter().position(|&b| spec.first_matches(b)) else {
            break;
        };
        let at = i + k;
        if let Some((s, e)) = spec.match_at(hay, from, at) {
            return Step::Found(s, e);
        }
        i = at + 1;
    }
    if chunk_end >= len {
        Step::NotFound
    } else {
        Step::Continue(chunk_end)
    }
}

/// Backward: the last match starting in `before - SEARCH_CHUNK..before`.
pub(crate) fn step_backward(src: &Source, spec: &SearchSpec, before: usize) -> Step {
    let before = before.min(src.safe_len());
    if before == 0 {
        return Step::NotFound;
    }
    let lo = before.saturating_sub(SEARCH_CHUNK);
    let hay = src.get(lo, before.saturating_add(spec.reach()));
    let limit = (before - lo).min(hay.len());
    let mut j = limit;
    while j > 0 {
        let Some(at) = hay[..j].iter().rposition(|&b| spec.first_matches(b)) else {
            break;
        };
        if let Some((s, e)) = spec.match_at(hay, lo, at) {
            return Step::Found(s, e);
        }
        j = at;
    }
    if lo == 0 {
        Step::NotFound
    } else {
        Step::Continue(lo)
    }
}

/// All matches starting in `from..to` (hits on the visible page), at most
/// `max`.
pub(crate) fn matches_in(
    src: &Source,
    spec: &SearchSpec,
    from: usize,
    to: usize,
    max: usize,
) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let hay = src.get(from, to.saturating_add(spec.reach()));
    let limit = (to.saturating_sub(from)).min(hay.len());
    let mut i = 0;
    while i < limit && out.len() < max {
        let Some(k) = hay[i..limit].iter().position(|&b| spec.first_matches(b)) else {
            break;
        };
        let at = i + k;
        match spec.match_at(hay, from, at) {
            Some(m) => {
                out.push(m);
                i = (m.1 - from).max(at + 1);
            }
            None => i = at + 1,
        }
    }
    out
}
