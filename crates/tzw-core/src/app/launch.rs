// SPDX-License-Identifier: GPL-3.0-or-later

//! Open and Edit (manual 2.2, 2.5, 2.6, 2.7): which files to hand to which
//! program. Starting it is the front end's job ([`Effect::Launch`]).

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::SystemTime;

use super::prompt::{history_key, is, menu_char};
use super::{beep, redraw, App, Effect, PromptKind};
use crate::keys::{Key, KeyCode};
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
    pub fn ask_open_with(&mut self, files: Vec<PathBuf>) {
        let name = match files.as_slice() {
            [one] => one
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            many => format!("{} files", many.len()),
        };
        self.pending_launch = files;
        self.histories.open_with.end_browse();
        self.open_info(PromptKind::OpenWith, "", format!("Open {name} with:"));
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

    /// Reads these files again, e.g. after an editor changed them: entries
    /// are updated (tags stay), added or removed. Only logged directories are
    /// touched. True if anything changed.
    pub fn refresh_paths(&mut self, paths: &[PathBuf]) -> bool {
        if self.is_busy() {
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
