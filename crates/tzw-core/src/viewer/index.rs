// SPDX-License-Identifier: GPL-3.0-or-later

//! Lazy line index: the number of line ends before every 64 KiB block,
//! built front to back in bounded steps. A file is never split into
//! lines; line numbers and "go to line" use the block counts plus a scan
//! inside one block. 8 bytes per 64 KiB (a 4 GB file needs 512 KiB).
//!
//! A line end is LF, CR LF, or a CR not followed by LF (manual 3.8.1,
//! Alpha: "observing line termination codes (CR and LF)").

use super::source::Source;

/// Bytes per index block.
pub(crate) const BLOCK: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct LineIndex {
    /// `prefix[i]` = line ends in `0..i * BLOCK`.
    prefix: Vec<u64>,
    /// File length the index covers.
    len: usize,
}

impl LineIndex {
    pub(crate) fn new(len: usize) -> LineIndex {
        LineIndex {
            prefix: vec![0],
            len,
        }
    }

    /// Bytes indexed so far.
    pub(crate) fn indexed_to(&self) -> usize {
        ((self.prefix.len() - 1) * BLOCK).min(self.len)
    }

    pub(crate) fn complete(&self) -> bool {
        self.indexed_to() >= self.len
    }

    /// Indexes at least `budget` more bytes (whole blocks); returns true
    /// if anything was added.
    pub(crate) fn step(&mut self, src: &Source, budget: usize) -> bool {
        let mut done = 0;
        let mut any = false;
        while !self.complete() && done < budget.max(1) {
            let s = self.indexed_to();
            let e = (s + BLOCK).min(self.len);
            let bytes = src.get(s, e);
            if bytes.len() < e - s {
                // The file shrank: index what is there and stop.
                self.len = s + bytes.len();
            }
            let n = count_ends(src, s, bytes);
            let last = *self.prefix.last().unwrap_or(&0);
            self.prefix.push(last + n);
            done += e - s;
            any = true;
        }
        any
    }

    /// Indexes up to at least `off` within `budget` bytes; true if `off`
    /// is covered.
    pub(crate) fn extend_to(&mut self, src: &Source, off: usize, budget: usize) -> bool {
        let need = off.min(self.len);
        if self.indexed_to() < need {
            let missing = need - self.indexed_to();
            self.step(src, missing.min(budget));
        }
        self.indexed_to() >= need
    }

    /// Number of lines, once complete: line ends plus a final unterminated
    /// line.
    pub(crate) fn line_count(&self, src: &Source) -> Option<usize> {
        if !self.complete() {
            return None;
        }
        let ends = *self.prefix.last().unwrap_or(&0) as usize;
        let tail = self.len > 0 && !matches!(src.byte(self.len - 1), Some(b'\n' | b'\r'));
        Some(ends + usize::from(tail))
    }

    /// Line ends before `off`, if indexed that far.
    pub(crate) fn ends_before(&self, src: &Source, off: usize) -> Option<u64> {
        let off = off.min(self.len);
        if off > self.indexed_to() {
            return None;
        }
        let b = off / BLOCK;
        let base = *self.prefix.get(b)?;
        let s = b * BLOCK;
        Some(base + count_ends(src, s, src.get(s, off)))
    }

    /// Offset where line `n` (0-based) starts, if indexed that far and the
    /// line exists.
    pub(crate) fn line_start(&self, src: &Source, n: u64) -> Option<usize> {
        if n == 0 {
            return Some(0);
        }
        // Block holding the n-th line end: last block whose prefix < n.
        let i = self.prefix.partition_point(|&p| p < n);
        if i == 0 || i >= self.prefix.len() {
            return None;
        }
        let b = i - 1;
        let s = b * BLOCK;
        let e = (s + BLOCK).min(self.len);
        let bytes = src.get(s, e);
        let mut count = self.prefix[b];
        let mut j = 0;
        while j < bytes.len() {
            let end = match bytes[j] {
                b'\n' => Some(j + 1),
                b'\r' => {
                    let next = bytes.get(j + 1).copied().or_else(|| src.byte(e));
                    if next == Some(b'\n') {
                        None // the LF ends the line
                    } else {
                        Some(j + 1)
                    }
                }
                _ => None,
            };
            if let Some(end) = end {
                count += 1;
                if count == n {
                    let at = s + end;
                    return (at < self.len).then_some(at);
                }
            }
            j += 1;
        }
        None
    }
}

/// Line ends in `bytes` (which start at file offset `s`); a CR at the end
/// looks at the next byte of the file.
pub(crate) fn count_ends(src: &Source, s: usize, bytes: &[u8]) -> u64 {
    let lf = bytes.iter().filter(|&&b| b == b'\n').count() as u64;
    if !bytes.contains(&b'\r') {
        return lf;
    }
    let mut cr = 0u64;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\r' {
            let next = match bytes.get(i + 1) {
                Some(&n) => Some(n),
                None => src.byte(s + i + 1),
            };
            if next != Some(b'\n') {
                cr += 1;
            }
        }
    }
    lf + cr
}
