// SPDX-License-Identifier: GPL-3.0-or-later

//! New date (N, Ctrl-N, N in the directory window): the prompt for the new
//! times of the highlighted file, the tagged files or the highlighted
//! directory. The change itself is [`crate::newdate`].
//!
//! Keys of the line: Enter, Esc, F5 the last accepted line (with its mode),
//! F6 now, Tab the target's own time (the first one's for several), F7
//! which times (written, accessed, all), F8 in a Split Screen the written
//! time of the other side's highlighted file, F9 the mode (set, adjust and,
//! for the tagged files, increment); F6, Tab and F8 only in set mode.

use std::fs;
use std::path::Path;
use std::time::SystemTime;

use super::archive::local_time;
use super::fileops::{plural, STALE_MSG};
use super::prompt::{history_key, is};
use super::{beep, redraw, App, Effect, OpRequest, PromptKind};
use crate::chmod::{self, Target};
use crate::keys::{Key, KeyCode, Window};
use crate::newdate::{parse_input, DatePlan, Mode, Which};
use crate::tree::DirId;

const LINK_MSG: &str = "A symbolic link has no dates of its own to set: not changed";

/// The command between its key and its request.
#[derive(Debug, Clone)]
pub(super) struct DateDraft {
    /// In the order of the list (an increment counts them).
    targets: Vec<Target>,
    tagged: bool,
    /// The name, or "3 tagged files".
    what: String,
    mode: Mode,
    which: Which,
    /// [`crate::tree::Tree::structure_generation`] when the targets were
    /// taken.
    generation: u64,
}

impl DateDraft {
    fn label(&self) -> String {
        let mode = match self.mode {
            Mode::Set => "set",
            Mode::Adjust => "adjust",
            Mode::Increment => "increment",
        };
        let which = match self.which {
            Which::Written => "written",
            Which::Accessed => "accessed",
            Which::Both => "all",
        };
        format!("New date ({mode}, {which}) of {}:", self.what)
    }
}

/// The written (or, for [`Which::Accessed`], accessed) time of `path`
/// itself, never of a link's target.
fn own_time(path: &Path, which: Which) -> Option<SystemTime> {
    let m = fs::symlink_metadata(path).ok()?;
    match which {
        Which::Accessed => m.accessed().ok(),
        _ => m.modified().ok(),
    }
}

fn is_link(mode: u32) -> bool {
    mode & 0o170000 == 0o120000
}

impl App {
    /// The directories of the targets of an open New date command.
    pub(super) fn date_draft_paths(&self) -> Vec<std::path::PathBuf> {
        let Some(d) = self.date_draft.as_ref() else {
            return Vec::new();
        };
        (d.targets.iter())
            .filter(|t| (t.dir.0 as usize) < self.tree.dir_count())
            .map(|t| self.tree.path(t.dir))
            .collect()
    }

    pub(super) fn carry_date_draft(&mut self, before: u64, now: u64) {
        if let Some(d) = self.date_draft.as_mut().filter(|d| d.generation == before) {
            d.generation = now;
        }
    }

    fn date_target(&self, dir: DirId, name: Option<std::ffi::OsString>) -> Target {
        // A file must still be the one listed; a directory what it is now.
        let listed = name.as_ref().and_then(|n| {
            let files = self.tree.files(dir);
            files.iter().find(|f| f.name == *n).map(|f| f.id)
        });
        let ident = listed.or_else(|| chmod::ident_of(&self.tree, dir, name.as_ref()).ok());
        Target { dir, name, ident }
    }

    /// N / Ctrl-N. `true` = the tagged files of a file window; in the
    /// directory window the highlighted directory.
    pub(super) fn new_date_cmd(&mut self, tagged: bool) -> Vec<Effect> {
        if self.pane.window == Window::Dir {
            let dir = self.pane.dir;
            let target = self.date_target(dir, None);
            if target.ident.is_none() {
                self.set_message("Cannot read this directory");
                return beep();
            }
            let what = self.tree.dir_name(dir).to_string_lossy().into_owned();
            return self.open_new_date(vec![target], false, what);
        }
        let Some(items) = self.op_items(tagged) else {
            return beep();
        };
        if !tagged && is_link(self.tree.files(items[0].dir)[items[0].idx].mode) {
            self.set_message(LINK_MSG);
            return beep();
        }
        let targets: Vec<Target> = (items.iter())
            .map(|r| {
                let name = self.tree.files(r.dir)[r.idx].name.clone();
                self.date_target(r.dir, Some(name))
            })
            .collect();
        let what = if tagged {
            plural(items.len(), "tagged file")
        } else {
            self.file_name(items[0])
        };
        self.open_new_date(targets, tagged, what)
    }

    fn open_new_date(&mut self, targets: Vec<Target>, tagged: bool, what: String) -> Vec<Effect> {
        self.histories.newdate.end_browse();
        let d = DateDraft {
            targets,
            tagged,
            what,
            mode: Mode::Set,
            which: Which::Written,
            generation: self.tree.structure_generation(),
        };
        let label = d.label();
        self.date_draft = Some(d);
        let prefill = self.first_time(Which::Written).unwrap_or_default();
        self.open_info(PromptKind::NewDate, &prefill, label);
        redraw()
    }

    /// The own time of the first target, as the line writes it.
    fn first_time(&self, which: Which) -> Option<String> {
        let t = self.date_draft.as_ref()?.targets.first()?;
        if (t.dir.0 as usize) >= self.tree.dir_count() {
            return None;
        }
        own_time(&chmod::path_of(&self.tree, t), which).map(local_time)
    }

    /// The written time of the highlighted file of the other side.
    fn other_side_time(&self) -> Option<String> {
        let other = self.inactive_pane()?;
        if !matches!(other.window, Window::File(_)) || self.tree_is_away() {
            return None;
        }
        let r = other.files.get(other.file_row)?;
        if (r.dir.0 as usize) >= self.tree.dir_count() {
            return None;
        }
        let f = self.tree.files(r.dir).get(r.idx)?;
        own_time(&self.tree.path(r.dir).join(&f.name), Which::Written).map(local_time)
    }

    fn cancel_new_date(&mut self) -> Vec<Effect> {
        self.close_prompt();
        self.date_draft = None;
        redraw()
    }

    /// Shows the label for the draft's mode and times.
    fn relabel(&mut self) {
        let label = self.date_draft.as_ref().map(DateDraft::label);
        if let (Some(p), Some(label)) = (self.pane.prompt.as_mut(), label) {
            p.info = label;
        }
    }

    /// Puts `text` into the line, in set mode only.
    fn put_time(&mut self, text: Option<String>) -> Vec<Effect> {
        let set = self
            .date_draft
            .as_ref()
            .is_some_and(|d| d.mode == Mode::Set);
        match text {
            Some(t) if set => {
                self.set_line(&t);
                redraw()
            }
            _ => beep(),
        }
    }

    /// Switches to `mode`: the line starts afresh.
    fn set_date_mode(&mut self, mode: Mode) {
        if let Some(d) = self.date_draft.as_mut() {
            d.mode = mode;
        }
        let text = match mode {
            Mode::Set => self.first_time(Which::Written).unwrap_or_default(),
            _ => String::new(),
        };
        self.set_line(&text);
        self.relabel();
    }

    pub(super) fn new_date_key(&mut self, k: Key) -> Vec<Effect> {
        let Some((mode, which, tagged)) =
            (self.date_draft.as_ref()).map(|d| (d.mode, d.which, d.tagged))
        else {
            return self.cancel_new_date();
        };
        if is(k, KeyCode::Esc) {
            return self.cancel_new_date();
        }
        if is(k, KeyCode::Enter) {
            return self.accept_new_date();
        }
        if is(k, KeyCode::F(5)) {
            return match self.last_date.clone() {
                Some((_, Mode::Increment)) if !tagged => beep(),
                Some((text, m)) => {
                    self.set_date_mode(m);
                    self.set_line(&text);
                    redraw()
                }
                None => beep(),
            };
        }
        if is(k, KeyCode::F(6)) {
            return self.put_time(Some(local_time(SystemTime::now())));
        }
        if is(k, KeyCode::Tab) {
            let own = self.first_time(which);
            return self.put_time(own);
        }
        if is(k, KeyCode::F(7)) {
            if let Some(d) = self.date_draft.as_mut() {
                d.which = match which {
                    Which::Written => Which::Accessed,
                    Which::Accessed => Which::Both,
                    Which::Both => Which::Written,
                };
            }
            self.relabel();
            return redraw();
        }
        if is(k, KeyCode::F(8)) {
            let other = self.other_side_time();
            return self.put_time(other);
        }
        if is(k, KeyCode::F(9)) {
            let next = match mode {
                Mode::Set => Mode::Adjust,
                Mode::Adjust if tagged => Mode::Increment,
                _ => Mode::Set,
            };
            self.set_date_mode(next);
            return redraw();
        }
        if let Some(entry) = history_key(&mut self.histories.newdate, k) {
            if let Some(e) = entry {
                self.set_line(&e);
            }
            return redraw();
        }
        if self.edit(k) {
            redraw()
        } else {
            Vec::new()
        }
    }

    /// Set mode, one target, and the line is the time it already has (as
    /// the line writes it): setting it would only lose the part of a
    /// second the line cannot show (or move an hour of a summer time
    /// change). Several targets get the first one's time, as asked.
    fn date_unchanged(&self, d: &DateDraft, text: &str) -> bool {
        let [t] = d.targets.as_slice() else {
            return false;
        };
        if d.mode != Mode::Set || (t.dir.0 as usize) >= self.tree.dir_count() {
            return false;
        }
        let path = chmod::path_of(&self.tree, t);
        let same = |w| own_time(&path, w).map(local_time).as_deref() == Some(text);
        match d.which {
            Which::Both => same(Which::Written) && same(Which::Accessed),
            w => same(w),
        }
    }

    fn accept_new_date(&mut self) -> Vec<Effect> {
        let text = self.line_text();
        let Some(mode) = self.date_draft.as_ref().map(|d| d.mode) else {
            return self.cancel_new_date();
        };
        let spec = match parse_input(&text, mode) {
            Ok(spec) => spec,
            Err(e) => {
                let label = self.date_draft.as_ref().map(DateDraft::label);
                if let (Some(p), Some(label)) = (self.pane.prompt.as_mut(), label) {
                    p.info = format!("Error: {e}.  {label}");
                }
                return beep();
            }
        };
        let unchanged = (self.date_draft.as_ref()).is_some_and(|d| self.date_unchanged(d, &text));
        self.histories.newdate.push(&text);
        self.last_date = Some((text, mode));
        let Some(d) = self.date_draft.take() else {
            return self.cancel_new_date();
        };
        self.close_prompt();
        if d.generation != self.tree.structure_generation() {
            self.set_message(STALE_MSG);
            return beep();
        }
        if unchanged {
            self.set_message("Date unchanged");
            return redraw();
        }
        vec![
            Effect::StartOp(OpRequest::Date(DatePlan {
                targets: d.targets,
                spec,
                which: d.which,
                untag: d.tagged,
            })),
            Effect::Redraw,
        ]
    }
}
