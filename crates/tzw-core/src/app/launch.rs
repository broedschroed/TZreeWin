// SPDX-License-Identifier: GPL-3.0-or-later

//! Open and Edit (manual 2.2, 2.5, 2.6, 2.7) and comparing two files (J):
//! which files to hand to which program. Starting it is the front end's job
//! ([`Effect::Launch`]).

use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::prompt::{history_key, is, menu_char};
use super::{beep, redraw, App, Effect, PromptKind};
use crate::keys::{CompareScope, Key, KeyCode, Window};
use crate::tree::{DirId, FileEntry};

/// More tagged files than this need a confirmation (2.6).
const CONFIRM_ABOVE: usize = 5;

/// What to do with the files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchKind {
    /// The application that belongs to the file.
    Open,
    /// The editor.
    Edit,
    /// The alternate editor.
    AltEdit,
    /// This command line, the files appended.
    With(String),
    /// A command line for `sh -c` in `dir`; `terminal`: in a terminal
    /// window (an empty line opens just the terminal). `files` is empty.
    Run {
        command: String,
        dir: PathBuf,
        terminal: bool,
    },
    /// The compare program (`alt`: the alternate one) with the two files.
    Compare { alt: bool },
    /// Open on programs, after Y to the Run question: a program is started
    /// itself, any other file by the desktop's application (which runs it).
    RunPrograms,
}

/// J / Alt-J while its line is open.
#[derive(Debug, Clone)]
pub(super) struct CompareDraft {
    /// The highlighted file.
    first: PathBuf,
    /// What Tab and Shift-Tab put into the line: the default (`None`: an
    /// empty line) first, then the other files that exist, each once.
    ring: Vec<Option<PathBuf>>,
    /// The entry of `ring` the line shows.
    pos: usize,
}

/// `path` as the line shows it: the name alone in `dir`, else the whole
/// path.
fn line_text_of(path: &Path, dir: &Path) -> String {
    match (path.parent(), path.file_name()) {
        (Some(p), Some(n)) if p == dir => n.to_string_lossy().into_owned(),
        _ => path.to_string_lossy().into_owned(),
    }
}

/// True if `path` is a file that exists (following links).
fn is_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file())
}

/// A program to start. The paths are absolute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRequest {
    pub kind: LaunchKind,
    pub files: Vec<PathBuf>,
}

/// `s` as one word for a shell: in single quotes.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn launch(kind: LaunchKind, files: Vec<PathBuf>) -> Vec<Effect> {
    vec![
        Effect::Launch(LaunchRequest { kind, files }),
        Effect::Redraw,
    ]
}

impl App {
    /// `O` / `E` and their Ctrl and Alt forms in a file window.
    pub(super) fn launch_cmd(&mut self, kind: LaunchKind, tagged: bool) -> Vec<Effect> {
        let Some(items) = self.op_items(tagged) else {
            return beep();
        };
        let files: Vec<PathBuf> = items.iter().map(|&r| self.file_path(r)).collect();
        if files.len() <= CONFIRM_ABOVE {
            return launch(kind, files);
        }
        let edit = kind != LaunchKind::Open;
        let verb = if edit { "Edit" } else { "Open" };
        let label = format!("{verb} {} tagged files? (Y/N)", files.len());
        self.pending_launch = files;
        self.open_info(PromptKind::ConfirmMany { edit }, "", label);
        redraw()
    }

    pub(super) fn confirm_many_key(&mut self, k: Key, edit: bool) -> Vec<Effect> {
        self.close_prompt();
        let files = std::mem::take(&mut self.pending_launch);
        if menu_char(k) != Some('y') {
            return redraw();
        }
        let kind = if edit {
            LaunchKind::Edit
        } else {
            LaunchKind::Open
        };
        launch(kind, files)
    }

    /// `X` / Alt-X: asks for a command line to run in the directory of the
    /// highlighted file, or the highlighted directory. An executable file is
    /// offered as the command.
    pub(super) fn execute_cmd(&mut self, terminal: bool) -> Vec<Effect> {
        let offer = self.current_file().and_then(|r| {
            let f = &self.tree.files(r.dir)[r.idx];
            let program = f.mode & 0o170000 == 0o100000 && f.mode & 0o111 != 0;
            program.then(|| shell_quote(&format!("./{}", f.name.to_string_lossy())))
        });
        self.histories.open_with.end_browse();
        self.open(PromptKind::Execute { terminal }, &offer.unwrap_or_default());
        redraw()
    }

    pub(super) fn execute_key(&mut self, k: Key, terminal: bool) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            return redraw();
        }
        if is(k, KeyCode::Enter) {
            let command = self.line_text();
            let command = command.trim();
            if command.is_empty() && !terminal {
                return beep();
            }
            if !command.is_empty() {
                self.histories.open_with.push(command);
            }
            let dir = self.exec_dir();
            self.close_prompt();
            let kind = LaunchKind::Run {
                command: command.to_string(),
                dir,
                terminal,
            };
            return launch(kind, Vec::new());
        }
        match history_key(&mut self.histories.open_with, k) {
            Some(Some(entry)) => self.set_line(&entry),
            Some(None) => return Vec::new(),
            None if !self.edit(k) => return Vec::new(),
            None => {}
        }
        redraw()
    }

    /// Alt-T in the directory window: a terminal in the highlighted
    /// directory.
    pub(super) fn terminal_here_cmd(&mut self) -> Vec<Effect> {
        let kind = LaunchKind::Run {
            command: String::new(),
            dir: self.tree.path(self.pane.dir),
            terminal: true,
        };
        launch(kind, Vec::new())
    }

    /// `O` / Alt-O in the directory window: the highlighted directory in the
    /// desktop's file manager (the application for directories).
    pub(super) fn open_dir_cmd(&mut self) -> Vec<Effect> {
        let dir = self.tree.path(self.pane.dir);
        if !dir.is_dir() {
            self.set_message("Not a directory on this computer");
            return beep();
        }
        launch(LaunchKind::Open, vec![dir])
    }

    /// Where X runs: the directory of the highlighted file, else the
    /// highlighted directory.
    fn exec_dir(&self) -> PathBuf {
        match self.current_file() {
            Some(r) => self.tree.path(r.dir),
            None => self.tree.path(self.pane.dir),
        }
    }

    /// `E` / Alt-E in the directory window: ask for the file.
    pub(super) fn edit_name_cmd(&mut self, alt: bool) -> Vec<Effect> {
        self.histories.edit.end_browse();
        self.open(PromptKind::EditName { alt }, "");
        redraw()
    }

    pub(super) fn edit_name_key(&mut self, k: Key, alt: bool) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            return redraw();
        }
        if is(k, KeyCode::Enter) {
            let text = self.line_text();
            if text.is_empty() {
                return beep();
            }
            let path = self.resolve_dest(&text);
            if path.is_dir() || !path.parent().is_some_and(|p| p.is_dir()) {
                self.set_message("Not a file name in an existing directory");
                return beep();
            }
            self.histories.edit.push(&text);
            self.close_prompt();
            let kind = if alt {
                LaunchKind::AltEdit
            } else {
                LaunchKind::Edit
            };
            return launch(kind, vec![path]);
        }
        match history_key(&mut self.histories.edit, k) {
            Some(Some(entry)) => self.set_line(&entry),
            Some(None) => return Vec::new(),
            None if !self.edit(k) => return Vec::new(),
            None => {}
        }
        redraw()
    }

    /// Asks for the command to open `files` with (no application is known
    /// for them).
    /// While the question is open, more files join it (the line stays).
    pub fn ask_open_with(&mut self, files: Vec<PathBuf>) {
        let mut files = files;
        let open = self
            .prompt()
            .is_some_and(|p| p.kind == PromptKind::OpenWith);
        if open {
            let mut all = std::mem::take(&mut self.pending_launch);
            for f in files {
                if !all.contains(&f) {
                    all.push(f);
                }
            }
            files = all;
        }
        let name = match files.as_slice() {
            [one] => one
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            many => format!("{} files", many.len()),
        };
        self.pending_launch = files;
        let label = format!("Open {name} with:");
        if open {
            if let Some(p) = self.pane.prompt.as_mut() {
                p.info = label;
            }
            return;
        }
        self.histories.open_with.end_browse();
        self.open_info(PromptKind::OpenWith, "", label);
    }

    /// Asks before Open runs `programs` (one question for all of them);
    /// `no_application`: files of the same Open to ask a command for
    /// afterwards.
    pub fn ask_run(&mut self, programs: Vec<PathBuf>, no_application: Vec<PathBuf>) {
        if programs.is_empty() {
            if !no_application.is_empty() {
                self.ask_open_with(no_application);
            }
            return;
        }
        let what = match programs.as_slice() {
            [one] => one
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            many => format!("{} programs", many.len()),
        };
        self.pending_run = programs;
        self.pending_launch = no_application;
        self.open_info(PromptKind::RunConfirm, "", what);
    }

    /// Y runs the programs, N or Esc does not; any other key beeps.
    pub(super) fn run_confirm_key(&mut self, k: Key) -> Vec<Effect> {
        let yes = match menu_char(k) {
            Some('y') => true,
            Some('n') => false,
            _ if is(k, KeyCode::Esc) => false,
            _ => return beep(),
        };
        self.close_prompt();
        let programs = std::mem::take(&mut self.pending_run);
        let rest = std::mem::take(&mut self.pending_launch);
        if !rest.is_empty() {
            self.ask_open_with(rest);
        }
        if yes {
            launch(LaunchKind::RunPrograms, programs)
        } else {
            redraw()
        }
    }

    pub(super) fn open_with_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            self.pending_launch.clear();
            return redraw();
        }
        if is(k, KeyCode::Enter) {
            let text = self.line_text();
            if text.trim().is_empty() {
                return beep();
            }
            self.histories.open_with.push(&text);
            self.close_prompt();
            let files = std::mem::take(&mut self.pending_launch);
            return launch(LaunchKind::With(text), files);
        }
        match history_key(&mut self.histories.open_with, k) {
            Some(Some(entry)) => self.set_line(&entry),
            Some(None) => return Vec::new(),
            None if !self.edit(k) => return Vec::new(),
            None => {}
        }
        redraw()
    }

    /// J / Ctrl-J / Alt-J in a file window.
    pub(super) fn compare_files_cmd(&mut self, scope: CompareScope) -> Vec<Effect> {
        let Some(current) = self.current_file() else {
            return beep();
        };
        let first = self.file_path(current);
        if scope == CompareScope::Tagged {
            let tagged: Vec<PathBuf> = self
                .pane
                .files
                .iter()
                .filter(|r| {
                    (self.tree.files(r.dir).get(r.idx)).is_some_and(|f| self.tree.is_tagged(f))
                })
                .map(|&r| self.file_path(r))
                .collect();
            let files = match tagged.as_slice() {
                [a, b] => vec![a.clone(), b.clone()],
                [one] if *one != first => vec![first, one.clone()],
                _ => {
                    self.set_message("Ctrl-J: tag two files, or one besides the highlighted");
                    return beep();
                }
            };
            return self.start_files_compare(files);
        }
        let alt = scope == CompareScope::AskAlt;
        let draft = self.compare_draft(first);
        let text = self.ring_text(&draft, 0);
        self.compare_files = Some(draft);
        self.histories.compare_files.end_browse();
        self.open(PromptKind::CompareFiles { alt }, &text);
        redraw()
    }

    /// The default and the other files Tab offers for `first`.
    fn compare_draft(&self, first: PathBuf) -> CompareDraft {
        let dir = first.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = first
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        let mut bak = name.clone();
        bak.push(".bak");
        let bak = dir.join(bak);
        // The other side: its highlighted file and its directory.
        let mut other_file = None;
        let mut other_same = None;
        if let Some(other) = self.inactive_pane().filter(|_| !self.tree_is_away()) {
            if matches!(other.window, Window::File(_)) {
                other_file = other
                    .files
                    .get(other.file_row)
                    .filter(|r| (r.dir.0 as usize) < self.tree.dir_count())
                    .filter(|r| r.idx < self.tree.files(r.dir).len())
                    .map(|&r| self.file_path(r));
            }
            if (other.dir.0 as usize) < self.tree.dir_count() {
                other_same = Some(self.tree.path(other.dir).join(&name));
            }
        }
        let mut tagged = self.pane.files.iter().filter(|r| {
            (self.tree.files(r.dir).get(r.idx)).is_some_and(|f| self.tree.is_tagged(f))
        });
        let other_tagged = match (tagged.next(), tagged.next()) {
            (Some(&r), None) => Some(self.file_path(r)).filter(|p| *p != first),
            (Some(&a), Some(&b)) if tagged.next().is_none() => {
                let (a, b) = (self.file_path(a), self.file_path(b));
                if a == first {
                    Some(b)
                } else if b == first {
                    Some(a)
                } else {
                    None
                }
            }
            _ => None,
        };
        let default = if self.is_split() {
            other_same.clone()
        } else {
            Some(bak.clone())
        }
        .filter(|p| is_file(p));
        let mut ring = vec![default];
        for p in [other_file, Some(bak), other_same, other_tagged]
            .into_iter()
            .flatten()
        {
            if p != first && is_file(&p) && !ring.contains(&Some(p.clone())) {
                ring.push(Some(p));
            }
        }
        CompareDraft {
            first,
            ring,
            pos: 0,
        }
    }

    fn ring_text(&self, draft: &CompareDraft, pos: usize) -> String {
        let dir = draft.first.parent().unwrap_or(Path::new("/"));
        draft.ring[pos]
            .as_ref()
            .map(|p| line_text_of(p, dir))
            .unwrap_or_default()
    }

    pub(super) fn compare_files_key(&mut self, k: Key, alt: bool) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            self.compare_files = None;
            return redraw();
        }
        let Some(draft) = self.compare_files.clone() else {
            self.close_prompt();
            return redraw();
        };
        if k.code == KeyCode::Tab && !k.mods.ctrl && !k.mods.alt {
            let n = draft.ring.len();
            if n < 2 {
                return beep();
            }
            // A line changed by hand counts as the default.
            let pos = if self.line_text() == self.ring_text(&draft, draft.pos) {
                draft.pos
            } else {
                0
            };
            let pos = if k.mods.shift {
                (pos + n - 1) % n
            } else {
                (pos + 1) % n
            };
            let text = self.ring_text(&draft, pos);
            self.set_line(&text);
            if let Some(d) = self.compare_files.as_mut() {
                d.pos = pos;
            }
            return redraw();
        }
        if is(k, KeyCode::Enter) {
            let text = self.line_text();
            if text.is_empty() {
                return beep();
            }
            // The offered file itself, even if its name is not UTF-8.
            let second = match &draft.ring[draft.pos] {
                Some(p) if text == self.ring_text(&draft, draft.pos) => p.clone(),
                _ => self.resolve_compare_name(&draft.first, &text),
            };
            let files = vec![draft.first.clone(), second];
            if let Some(msg) = self.compare_problem(&files) {
                self.set_message(msg);
                return beep();
            }
            self.histories.compare_files.push(&text);
            self.close_prompt();
            self.compare_files = None;
            return launch(LaunchKind::Compare { alt }, files);
        }
        match history_key(&mut self.histories.compare_files, k) {
            Some(Some(entry)) => self.set_line(&entry),
            Some(None) => return Vec::new(),
            None if !self.edit(k) => return Vec::new(),
            None => {}
        }
        redraw()
    }

    /// A typed name: `~` is the home directory, a relative name is in the
    /// directory of the first file.
    fn resolve_compare_name(&self, first: &Path, text: &str) -> PathBuf {
        let home = text == "~" || text.starts_with("~/");
        if Path::new(text).is_relative() && !home {
            return first.parent().unwrap_or(Path::new("/")).join(text);
        }
        self.resolve_dest(text)
    }

    /// Ctrl-J: the two files are known.
    fn start_files_compare(&mut self, files: Vec<PathBuf>) -> Vec<Effect> {
        if let Some(msg) = self.compare_problem(&files) {
            self.set_message(msg);
            return beep();
        }
        launch(LaunchKind::Compare { alt: false }, files)
    }

    /// Why `files` cannot be compared: not both regular files on this
    /// computer, or one file twice (also under two names).
    fn compare_problem(&self, files: &[PathBuf]) -> Option<String> {
        let mut ids = Vec::new();
        for f in files {
            let shown = self.shown_path(f);
            match fs::metadata(f) {
                // A typed address (smb://, sftp://, ...) is no path here.
                Err(_) if f.as_os_str().as_bytes().windows(3).any(|w| w == b"://") => {
                    return Some(format!("Not a file on this computer: {shown}"))
                }
                Err(e) => return Some(format!("Cannot read {shown}: {e}")),
                Ok(m) if m.is_dir() => {
                    return Some(format!("A directory (C compares directories): {shown}"))
                }
                Ok(m) if !m.is_file() => return Some(format!("Not a regular file: {shown}")),
                Ok(m) => ids.push((m.dev(), m.ino())),
            }
        }
        (ids.len() == 2 && ids[0] == ids[1]).then(|| "Same file".to_string())
    }

    /// Reads these files again, e.g. after an editor changed them: entries
    /// are updated (tags stay), added or removed. Only logged directories are
    /// touched. True if anything changed.
    pub fn refresh_paths(&mut self, paths: &[PathBuf]) -> bool {
        if self.is_busy() {
            return false;
        }
        if self.in_archive() {
            // The paths are on the disk: the parked real tree.
            self.with_real_tree(|app| app.refresh_paths(paths));
            return false;
        }
        let mut changed = false;
        for path in paths {
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                continue;
            };
            let Some(dir) = self
                .tree
                .find_dir(parent)
                .filter(|&d| self.tree.is_logged(d))
            else {
                continue;
            };
            let now = match fs::symlink_metadata(path) {
                Ok(m) if m.is_dir() => continue,
                Ok(m) => Some(m),
                Err(e) if e.kind() == ErrorKind::NotFound => None,
                Err(_) => continue,
            };
            changed |= self.update_entry(dir, name, now.as_ref());
        }
        if changed {
            self.cancel_stale_draft();
            self.refresh();
            self.ensure_visible();
        }
        changed
    }

    fn update_entry(
        &mut self,
        dir: DirId,
        name: &std::ffi::OsStr,
        meta: Option<&fs::Metadata>,
    ) -> bool {
        use std::os::unix::fs::MetadataExt;
        let pos = self
            .tree
            .files(dir)
            .binary_search_by(|f| f.name.as_os_str().cmp(name));
        let entry = meta.map(|m| FileEntry {
            name: name.to_owned(),
            size: m.len(),
            mtime: m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            mode: m.mode(),
            id: (m.dev(), m.ino()),
            tags: pos.map_or(0, |i| self.tree.files(dir)[i].tags),
        });
        match (pos, entry) {
            (Ok(i), Some(e)) if self.tree.files(dir)[i] == e => false,
            (Ok(i), Some(e)) => {
                self.tree.files_mut(dir)[i] = e;
                true
            }
            (Ok(i), None) => {
                self.tree.files_mut(dir).remove(i);
                true
            }
            (Err(i), Some(e)) => {
                self.tree.files_mut(dir).insert(i, e);
                true
            }
            (Err(_), None) => false,
        }
    }
}
