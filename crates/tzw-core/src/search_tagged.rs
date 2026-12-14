// SPDX-License-Identifier: GPL-3.0-or-later

//! Search in tagged files (Ctrl-S in a File Window): files without the
//! string lose their tag. Files that cannot be read stay tagged.
//!
//! The file access is the viewer's: a memory map, only of regular files
//! (following links), and opening never blocks.

use std::io;
use std::path::Path;

use crate::ops::{OpProgress, OpReport, Phase};
use crate::tree::{CancelToken, Tree};
use crate::view::FileRef;
use crate::viewer::{step_forward, SearchSpec, Source, Step};

/// The part of each file that is searched; the sizes are in KB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    All,
    First(u16),
    Last(u16),
}

/// Whether `spec` matches entirely within the `scope` of the file at
/// `path`; `None` if `cancel` was set. An error means that the file could
/// not be read, or not completely.
pub fn contains(
    path: &Path,
    spec: &SearchSpec,
    scope: SearchScope,
    cancel: &CancelToken,
) -> io::Result<Option<bool>> {
    let src = Source::open(path)?;
    if src.has_unsized_content() {
        return Err(io::Error::other("size unknown"));
    }
    let len = src.len();
    let bytes = |kb: u16| usize::from(kb) * 1024;
    let (mut from, end) = match scope {
        SearchScope::All => (0, len),
        SearchScope::First(kb) => (0, len.min(bytes(kb))),
        SearchScope::Last(kb) => (len.saturating_sub(bytes(kb)), len),
    };
    let mut found = false;
    while from < end {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        match step_forward(&src, spec, from) {
            // A later match cannot end before the first one does.
            Step::Found(_, e) => {
                found = e <= end;
                break;
            }
            Step::Continue(next) => from = next,
            Step::NotFound => break,
        }
    }
    if cancel.is_cancelled() {
        return Ok(None);
    }
    // Shrunk, grown or unreadable pages: what was searched is not the file.
    src.safe_len();
    if src.changed() {
        return Err(io::Error::other("file changed while it was read"));
    }
    Ok(Some(found))
}

/// Searches `items` in their order. In the report `done` counts the files
/// with a match, `skipped` those without (their tag is removed) and
/// `failed` the unreadable ones.
pub(crate) fn run(
    tree: &mut Tree,
    items: &[FileRef],
    spec: &SearchSpec,
    scope: SearchScope,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(OpProgress),
) -> OpReport {
    let mut report = OpReport::default();
    for (i, r) in items.iter().enumerate() {
        if cancel.is_cancelled() {
            break;
        }
        let Some(file) = tree.files(r.dir).get(r.idx) else {
            continue;
        };
        let path = tree.path(r.dir).join(&file.name);
        let mut report_phase = |done, phase| {
            progress(OpProgress {
                done,
                total: items.len(),
                path: path.clone(),
                phase,
            })
        };
        report_phase(i, Phase::Start);
        let mut untag = false;
        match contains(&path, spec, scope, cancel) {
            Ok(Some(true)) => report.done += 1,
            Ok(Some(false)) => {
                report.skipped += 1;
                untag = true;
                let side = tree.tag_side();
                tree.tag_files_mut(r.dir)[r.idx].set_tagged_on(side, false);
            }
            Ok(None) => {
                report_phase(i, Phase::End { untag: false });
                break;
            }
            Err(e) => report.failed.push((path.clone(), e)),
        }
        report_phase(i + 1, Phase::End { untag });
    }
    report
}

/// The result line: `12 of 214 contain "text", 1 unreadable`, after an
/// abort `Aborted: ..., N not searched`.
pub(crate) fn summary(text: &str, report: &OpReport, total: usize, cancelled: bool) -> String {
    let unreadable = report.failed.len();
    let left = total.saturating_sub(report.done + report.skipped + unreadable);
    // Refused as a whole (the mounts changed): say why, not a count.
    if let Some((_, e)) = report.failed.first() {
        if !cancelled && left > 0 {
            return format!("Not searched: {e}");
        }
    }
    let mut s = String::new();
    if cancelled {
        s.push_str("Aborted: ");
    }
    s.push_str(&format!("{} of {total} contain \"{text}\"", report.done));
    if unreadable > 0 {
        s.push_str(&format!(", {unreadable} unreadable"));
    }
    if cancelled && left > 0 {
        s.push_str(&format!(", {left} not searched"));
    }
    s
}
