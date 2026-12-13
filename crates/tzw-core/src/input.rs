// SPDX-License-Identifier: GPL-3.0-or-later

//! Input line editing and history lists (manual sections 2.1.3 and 3.6).
//!
//! Pure data operations; key mapping is done by the caller.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

/// Maximum length of an input line in characters (manual 2.1.3).
pub const MAX_INPUT_CHARS: usize = 1024;

/// Maximum number of unmarked entries per history list (manual 3.6); marked
/// ones are not counted and never roll off.
pub const HISTORY_CAP: usize = 64;

/// Word delimiters for Ctrl-Left/Right (manual 2.1.3).
const WORD_DELIMS: &str = " .,_\\/:<>|?*";

fn marks_path(path: &Path) -> std::path::PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(".marks");
    p.into()
}

/// Replaces `path` in one step with a private file holding `text`.
fn replace_file(path: &Path, text: &str) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp{}", std::process::id()));
    let tmp = Path::new(&tmp);
    // A leftover of an earlier crash with the same process id.
    let _ = std::fs::remove_file(tmp);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|()| std::fs::rename(tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    written
}

/// A single-line text editor state.
///
/// `cursor` is a **character index** (0..=`text.chars().count()`), not a
/// byte index, so all operations are safe for multi-byte characters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputLine {
    pub text: String,
    pub cursor: usize,
    /// Overwrite mode (toggled by the Ins key); default is insert mode.
    pub overwrite: bool,
}

impl InputLine {
    fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn byte_at(&self, char_idx: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_idx)
            .map_or(self.text.len(), |(b, _)| b)
    }

    /// Insert a character at the cursor (replace the character under the
    /// cursor in overwrite mode). Ignored beyond [`MAX_INPUT_CHARS`].
    pub fn insert(&mut self, c: char) {
        let at = self.byte_at(self.cursor);
        if self.overwrite && self.cursor < self.len() {
            let end = self.byte_at(self.cursor + 1);
            self.text.replace_range(at..end, c.encode_utf8(&mut [0; 4]));
            self.cursor += 1;
        } else if self.len() < MAX_INPUT_CHARS {
            self.text.insert(at, c);
            self.cursor += 1;
        }
    }

    /// Delete the character left of the cursor.
    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        self.cursor -= 1;
        let at = self.byte_at(self.cursor);
        self.text.remove(at);
    }

    /// Delete the character at the cursor.
    pub fn delete(&mut self) {
        if self.cursor < self.len() {
            let at = self.byte_at(self.cursor);
            self.text.remove(at);
        }
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        if self.cursor < self.len() {
            self.cursor += 1;
        }
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.len();
    }

    /// Move to the start of the next word (Ctrl-Right).
    pub fn word_right(&mut self) {
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = self.cursor;
        while i < chars.len() && !WORD_DELIMS.contains(chars[i]) {
            i += 1;
        }
        while i < chars.len() && WORD_DELIMS.contains(chars[i]) {
            i += 1;
        }
        self.cursor = i;
    }

    /// Move to the start of the current/previous word (Ctrl-Left).
    pub fn word_left(&mut self) {
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = self.cursor.min(chars.len());
        while i > 0 && WORD_DELIMS.contains(chars[i - 1]) {
            i -= 1;
        }
        while i > 0 && !WORD_DELIMS.contains(chars[i - 1]) {
            i -= 1;
        }
        self.cursor = i;
    }

    /// Delete everything right of the cursor (Ctrl-End / Ctrl-Del).
    pub fn kill_to_end(&mut self) {
        let at = self.byte_at(self.cursor);
        self.text.truncate(at);
    }

    /// Delete everything left of the cursor (Ctrl-Home).
    pub fn kill_to_start(&mut self) {
        let at = self.byte_at(self.cursor);
        self.text.drain(..at);
        self.cursor = 0;
    }

    /// Delete the whole line (Ctrl-Backspace).
    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    /// Toggle insert/overwrite mode (Ins).
    pub fn toggle_overwrite(&mut self) {
        self.overwrite = !self.overwrite;
    }

    /// Replace the content (truncated to [`MAX_INPUT_CHARS`]); cursor to end.
    pub fn set(&mut self, s: &str) {
        self.text = s.chars().take(MAX_INPUT_CHARS).collect();
        self.cursor = self.len();
    }
}

/// A history list, oldest entry first.
///
/// Persistence format: plain UTF-8 text, one entry per line. Entries with
/// line breaks are rejected by [`History::push`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    entries: Vec<String>,
    /// The marked entries: with a bookmark letter or digit, or without.
    marks: BTreeMap<String, Option<char>>,
    /// Browse position for `prev`/`next`; `None` = not browsing.
    pos: Option<usize>,
}

impl History {
    /// Entries, oldest first.
    pub fn entries(&self) -> &[String] {
        &self.entries
    }

    /// Add an entry as newest. Empty entries and entries containing line
    /// breaks are ignored; an existing equal entry is moved to the newest
    /// position; the oldest entry rolls off beyond [`HISTORY_CAP`].
    pub fn push(&mut self, s: &str) {
        self.pos = None;
        if s.is_empty() || s.contains(['\n', '\r']) {
            return;
        }
        self.entries.retain(|e| e != s);
        self.entries.push(s.to_string());
        self.roll_off();
    }

    /// Drops the oldest unmarked entries beyond [`HISTORY_CAP`].
    fn roll_off(&mut self) {
        let unmarked = (self.entries.iter())
            .filter(|e| !self.marks.contains_key(*e))
            .count();
        let mut extra = unmarked.saturating_sub(HISTORY_CAP);
        let marks = &self.marks;
        self.entries.retain(|e| {
            let drop = extra > 0 && !marks.contains_key(e);
            extra -= usize::from(drop);
            !drop
        });
    }

    /// `None` if `s` is not marked, else its bookmark, if it has one.
    pub fn mark_of(&self, s: &str) -> Option<Option<char>> {
        self.marks.get(s).copied()
    }

    /// Ins: marks an entry, or takes mark and bookmark away.
    pub fn toggle_mark(&mut self, s: &str) {
        if !self.entries.iter().any(|e| e == s) {
            return;
        }
        if self.marks.remove(s).is_none() {
            self.marks.insert(s.to_string(), None);
        } else {
            self.roll_off();
        }
    }

    /// The entry bookmarked with `c` (either case).
    pub fn bookmarked(&self, c: char) -> Option<&str> {
        let c = Some(c.to_ascii_lowercase());
        (self.marks.iter())
            .find(|(_, m)| **m == c)
            .map(|(e, _)| e.as_str())
    }

    /// Gives `s` the bookmark `c`, or takes it away if it has it already.
    /// False if another entry has it: bookmarks are unique.
    pub fn toggle_bookmark(&mut self, s: &str, c: char) -> bool {
        let c = c.to_ascii_lowercase();
        if !c.is_ascii_alphanumeric() || !self.entries.iter().any(|e| e == s) {
            return false;
        }
        match self.bookmarked(c) {
            Some(other) if other != s => return false,
            Some(_) => self.marks.insert(s.to_string(), None),
            None => self.marks.insert(s.to_string(), Some(c)),
        };
        true
    }

    /// Remove an entry (Del in the list). Returns whether it existed.
    pub fn remove(&mut self, s: &str) -> bool {
        self.marks.remove(s);
        let before = self.entries.len();
        self.entries.retain(|e| e != s);
        self.pos = None;
        self.entries.len() != before
    }

    /// Newest entry (F3).
    pub fn recent(&self) -> Option<&str> {
        self.entries.last().map(String::as_str)
    }

    /// Step to the next older entry (Up). The first call yields the newest.
    /// Returns `None` (position unchanged) at the oldest entry.
    pub fn prev(&mut self) -> Option<&str> {
        let idx = match self.pos {
            None => self.entries.len().checked_sub(1)?,
            Some(0) => return None,
            Some(i) => i - 1,
        };
        self.pos = Some(idx);
        Some(&self.entries[idx])
    }

    /// Step to the next newer entry (Down). Returns `None` when not
    /// browsing or when stepping past the newest (browsing ends).
    #[allow(clippy::should_implement_trait)] // name fixed by the task interface
    pub fn next(&mut self) -> Option<&str> {
        let i = self.pos?;
        if i + 1 >= self.entries.len() {
            self.pos = None;
            return None;
        }
        self.pos = Some(i + 1);
        Some(&self.entries[i + 1])
    }

    /// Stop browsing: the next [`History::prev`] yields the newest entry
    /// again (used when a new prompt opens).
    pub fn end_browse(&mut self) {
        self.pos = None;
    }

    /// Load from `path`. A missing or unreadable (non-UTF-8) file yields an
    /// empty history; blank lines are skipped, duplicates and overflow are
    /// handled as in [`History::push`].
    pub fn load(path: &Path) -> History {
        let mut h = History::default();
        // The marks first: marked entries must not roll off while loading.
        let marks = std::fs::read_to_string(marks_path(path)).unwrap_or_default();
        for (mark, entry) in marks.lines().filter_map(|l| l.split_once('\t')) {
            let letter = mark.chars().next().filter(char::is_ascii_alphanumeric);
            h.marks.insert(entry.to_string(), letter);
        }
        if let Ok(content) = std::fs::read_to_string(path) {
            for line in content.lines() {
                h.push(line);
            }
        }
        let entries = &h.entries;
        h.marks.retain(|e, _| entries.contains(e));
        h
    }

    /// Save to `path`, creating parent directories. Histories hold paths
    /// and search texts, so they are private to the user; the file is
    /// replaced in one step, never left half written.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        let out: String = self.entries.iter().map(|e| format!("{e}\n")).collect();
        replace_file(path, &out)?;
        // Marks in a file of their own, so the list stays plain lines.
        let marks = marks_path(path);
        if self.marks.is_empty() {
            return match std::fs::remove_file(marks) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let out: String = (self.marks.iter())
            .map(|(e, m)| format!("{}\t{e}\n", m.unwrap_or('*')))
            .collect();
        replace_file(&marks, &out)
    }
}
