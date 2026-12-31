// SPDX-License-Identifier: GPL-3.0-or-later

//! Prompts and one-key menus: filter (1.4, 2.2, 2.5), prompted spell search
//! (1.3.4), the Invert, Alt-Tag/Untag and Alt-Sort menus and the quit
//! confirmation. Treespec key handling lives in `treespec.rs`.

use super::comparefilter::{FilterChoice, FilterOption};
use super::{beep, redraw, App, Effect};
use crate::filter::{filter_suggestions, Filter};
use crate::input::{History, InputLine};
use crate::keys::{Key, KeyCode, Window};
use crate::ops::Conflict;
use crate::search_tagged::SearchScope;
use crate::tree::DirId;
use crate::view::{Sort, SortKey};
use crate::viewer::Charset;
use crate::viewer::SearchKind;

/// What an open prompt is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    /// F: filter input.
    /// `case` is what F2 shows; it counts once the line is entered.
    Filter { case: bool },
    /// `\`: Treespec input. `origin`/`origin_window` are restored by Esc;
    /// `completed` is set after Tab completed a name (further Tabs move to
    /// siblings).
    Treespec {
        origin: DirId,
        origin_window: Window,
        completed: bool,
        /// Hidden entries were not shown when the prompt opened.
        hidden_off: bool,
    },
    /// `|`: prompted spell search.
    SpellSearch,
    /// Ctrl-S: the string to search the tagged files for. `scope` is the
    /// part of the files, `kb` its size (kept while the whole file is
    /// searched).
    TaggedSearch {
        charset: Charset,
        kind: SearchKind,
        case_insensitive: bool,
        scope: SearchScope,
        kb: u16,
    },
    /// I / Ctrl-I menu: T or I = tags, F = filter.
    Invert { all: bool },
    /// Alt-T / Alt-U menu: U or Up, D or Down.
    TagMenu { tag: bool },
    /// Alt-S menu with the pending sort order.
    Sort { ascending: bool },
    /// Q: Y or Q confirms.
    QuitConfirm,
    /// Copy/Move "as:" optional new name or mask, before "To:".
    OpAs,
    /// Copy/Move "To:" destination input (3.1.1 to 3.1.3).
    OpDest,
    /// "Directory does not exist.  Make new path?" Y / N.
    MakePath,
    /// Alt-Copy/Move "Source: Paths are (full/current/relative)" (3.1.3)
    /// with the choice shown.
    SourcePaths { mode: PathMode },
    /// Alt-C in an archive: "Source: Paths are (CURRENT / relative)" (no
    /// Full: the archive has no path above its top).
    ExtractPaths { mode: PathMode },
    /// Ctrl/Alt-Copy/Move "Automatically replace existing files?" (3.1.2).
    ReplaceMenu,
    /// Single-file Copy/Move "File exists, replace?" Y / N (3.1.1).
    FileExists,
    /// Single-file Copy into the file itself: "Rename Seq" or Esc (3.1.1).
    IntoItself,
    /// Delete / Ctrl-Delete confirmation, Y / N.
    DeleteConfirm,
    /// One question of the per-file questions (`Yes  No  All  Esc`).
    AskEach,
    /// Rename / Ctrl-Rename input: rename mask or `"old"new"O` (3.3).
    Rename,
    /// F5 / Ctrl-F5: path and name of the archive to create (2.5, 2.6).
    PackName,
    /// The archive to create exists: "Replace? (Y/N)".
    ArchiveExists,
    /// `E` / Alt-E in the directory window: the file to edit.
    EditName { alt: bool },
    /// X / Alt-X: a command line to run (`terminal`: in a terminal).
    Execute { terminal: bool },
    /// Directory window M: the directories to create.
    MakeDir,
    /// Directory window R: the new name of the current directory.
    DirRename,
    /// Directory window D: "Delete directory X?" Y / N.
    DirDelete,
    /// Directory window Alt-P: the word "prune" confirms; `unlogged` if
    /// the tree does not show all of the branch.
    Prune { unlogged: bool },
    /// Directory window Alt-G: "Graft X to:".
    GraftDest,
    /// Directory window Alt-M: "Mirror X to:" with the replace option
    /// (F4) and whether parts of the branch are not logged.
    MirrorDest { replace: Conflict, unlogged: bool },
    /// C / Alt-C in the directory window: the second directory (the
    /// label, with the name of the directory, is in [`Prompt::info`]).
    CompareDest,
    /// The criteria of C / Alt-C, as chosen so far.
    CompareOptions { criteria: crate::compare::Criteria },
    /// Alt-D in a Branch, Showall or Global File Window: the Compare
    /// filter menu.
    CompareFilterMenu,
    /// The step after a choice of that menu: the 0-byte question, the size
    /// tolerance line, the scope of the names.
    CompareFilterOptions {
        option: super::comparefilter::FilterOption,
    },
    /// A / Ctrl-A / Alt-A: the new mode.
    Attributes,
    /// N / Ctrl-N: the new date (the label, with mode and times, is in
    /// [`Prompt::info`]).
    NewDate,
    /// J / Alt-J: the second file to compare the highlighted one with
    /// (`alt`: with the alternate compare program).
    CompareFiles { alt: bool },
    /// Command for files no application is known for.
    OpenWith,
    /// Open or edit more than a few tagged files? Y / N.
    ConfirmMany { edit: bool },
    /// Open on programs: "Run X?  Yes  No"; only Y runs them.
    RunConfirm,
    /// L: the directory to log as a drive.
    Log,
    /// Alt-R on a drive with tagged files: Y / N; on a drive that can be
    /// unmounted (`unmount`): Y release and unmount, N release only, Esc.
    ReleaseDrive { unmount: bool },
}

/// Alt-Copy/Move source path mode (manual 3.1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathMode {
    Full,
    Current,
    Relative,
}

impl PathMode {
    /// The next mode for the P key (full, current, relative, full, ...).
    pub fn next(self) -> PathMode {
        match self {
            PathMode::Full => PathMode::Current,
            PathMode::Current => PathMode::Relative,
            PathMode::Relative => PathMode::Full,
        }
    }
}

/// The keys of an [`PromptKind::AskEach`] question after its text.
pub const ASK_EACH_MENU: &str = "  Yes  No  All  Esc";

/// The keys of a [`PromptKind::RunConfirm`] question after its text.
pub const RUN_MENU: &str = "  Yes  No";

/// An open prompt or menu. Menus have an unused, empty `line`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub kind: PromptKind,
    pub line: InputLine,
    /// Prompt-specific text (the file name, the number of tagged files, the
    /// existing target); part of [`Prompt::label`] for the file operation
    /// prompts, empty otherwise.
    pub info: String,
    /// The highlighted row of the open history window (see `histwin.rs`).
    pub history_row: Option<usize>,
    /// The suggestion Tab last put into the filter line.
    pub suggestion: Option<usize>,
    /// The text of the line is drawn selected: the first printable key
    /// replaces it (see [`App::selects_prefill`]: the `as:` and `To:` prompts
    /// of Copy/Move and the Rename prompt open like this).
    pub selected: bool,
}

impl Prompt {
    /// Label for the prompt line.
    pub fn label(&self) -> String {
        match self.kind {
            PromptKind::Filter { case: false } => "Filter:".into(),
            PromptKind::Filter { case: true } => "Filter (case sensitive):".into(),
            PromptKind::Treespec { .. } => "Treespec:".into(),
            PromptKind::SpellSearch => "Spell search:".into(),
            // `info` is the parse error of the last Enter.
            PromptKind::TaggedSearch { .. } if !self.info.is_empty() => {
                format!("{}:", self.info)
            }
            PromptKind::TaggedSearch {
                kind,
                case_insensitive,
                scope,
                charset,
                ..
            } => {
                let case = if case_insensitive {
                    "any case"
                } else {
                    "case sensitive"
                };
                let part = match scope {
                    SearchScope::All => "whole file".into(),
                    SearchScope::First(kb) => format!("first {kb} KB"),
                    SearchScope::Last(kb) => format!("last {kb} KB"),
                };
                let set = match kind {
                    SearchKind::Text => format!(", {}", charset.name()),
                    _ => String::new(),
                };
                format!("Search tagged ({}, {case}, {part}{set}):", kind.name())
            }
            PromptKind::Invert { .. } => "Invert: Tags  Filespec".into(),
            PromptKind::TagMenu { tag: true } => "Tag: Up  Down".into(),
            PromptKind::TagMenu { tag: false } => "Untag: Up  Down".into(),
            PromptKind::Sort { .. } => "Sort: Name  Ext  Date  Size  Path  Order".into(),
            PromptKind::QuitConfirm => "Quit TZreeWin? (Y/N)".into(),
            PromptKind::Log => "Log drive (directory):".into(),
            PromptKind::ReleaseDrive { .. } => self.info.clone(),
            PromptKind::AskEach => format!("{}{ASK_EACH_MENU}", self.info),
            PromptKind::RunConfirm => format!("Run {}?{RUN_MENU}", self.info),
            PromptKind::OpAs
            | PromptKind::OpDest
            | PromptKind::Rename
            | PromptKind::DeleteConfirm
            | PromptKind::PackName
            | PromptKind::OpenWith
            | PromptKind::ConfirmMany { .. }
            | PromptKind::MakeDir
            | PromptKind::DirRename
            | PromptKind::DirDelete
            | PromptKind::Attributes
            | PromptKind::NewDate => self.info.clone(),
            PromptKind::Prune { unlogged } => format!(
                "Prune {}{} - type PRUNE:",
                self.info,
                if unlogged {
                    " (not fully logged: unseen files are deleted too)"
                } else {
                    ""
                }
            ),
            PromptKind::MirrorDest { replace, unlogged } => {
                let option = match replace {
                    Conflict::Diff => "Diff",
                    Conflict::Overwrite => "Always",
                    Conflict::Skip => "neVer",
                    _ => "Older",
                };
                let note = if unlogged { ", not fully logged" } else { "" };
                format!("Mirror {} to [{option}{note}]:", self.info)
            }
            PromptKind::GraftDest => format!("Graft {} to:", self.info),
            PromptKind::CompareDest => format!("Compare {} with:", self.info),
            PromptKind::CompareOptions { criteria } => super::compare::options_label(&criteria),
            PromptKind::CompareFilterMenu => "Compare filter: list only the files with".into(),
            PromptKind::CompareFilterOptions { option } => match option {
                FilterOption::ZeroBytes(_) => "List 0-byte files too? (Y/N)".into(),
                FilterOption::Tolerance { .. } => "Size tolerance (bytes, K or M):".into(),
                FilterOption::Scope(FilterChoice::Unique) => {
                    "Unique names: All  across Drives  matching Paths".into()
                }
                FilterOption::Scope(_) => {
                    "Duplicate names: All  across Drives  matching Paths".into()
                }
            },
            PromptKind::Execute { terminal: false } => "Execute:".into(),
            PromptKind::Execute { terminal: true } => "Execute in terminal:".into(),
            PromptKind::EditName { alt: false } => "Edit file:".into(),
            PromptKind::EditName { alt: true } => "Edit file (alternate editor):".into(),
            PromptKind::CompareFiles { alt: false } => "Compare with:".into(),
            PromptKind::CompareFiles { alt: true } => "Compare with (alternate program):".into(),
            PromptKind::MakePath => {
                format!(
                    "Directory does not exist: {}  Make new path? (Y/N)",
                    self.info
                )
            }
            PromptKind::SourcePaths { mode } => {
                let m = match mode {
                    PathMode::Full => "FULL / current / relative",
                    PathMode::Current => "full / CURRENT / relative",
                    PathMode::Relative => "full / current / RELATIVE",
                };
                format!("Source: Paths are ({m})")
            }
            PromptKind::ExtractPaths { mode } => {
                let m = match mode {
                    PathMode::Relative => "current / RELATIVE",
                    _ => "CURRENT / relative",
                };
                format!("Source: Paths are ({m})")
            }
            PromptKind::ReplaceMenu => {
                "Automatically replace existing files?  Yes  No  Diff  Older  neVer  Rename seq"
                    .into()
            }
            PromptKind::FileExists => format!("File exists: {}  Replace? (Y/N)", self.info),
            PromptKind::ArchiveExists => {
                format!("Archive exists: {}  Replace? (Y/N)", self.info)
            }
            PromptKind::IntoItself => {
                format!("Cannot copy {} into itself.  Rename seq  Esc", self.info)
            }
        }
    }

    /// True for prompts with an input line (not one-key menus).
    pub fn is_text(&self) -> bool {
        matches!(
            self.kind,
            PromptKind::Filter { .. }
                | PromptKind::Treespec { .. }
                | PromptKind::SpellSearch
                | PromptKind::OpAs
                | PromptKind::OpDest
                | PromptKind::Rename
                | PromptKind::PackName
                | PromptKind::EditName { .. }
                | PromptKind::Execute { .. }
                | PromptKind::CompareFiles { .. }
                | PromptKind::OpenWith
                | PromptKind::Attributes
                | PromptKind::NewDate
                | PromptKind::MakeDir
                | PromptKind::DirRename
                | PromptKind::Prune { .. }
                | PromptKind::GraftDest
                | PromptKind::MirrorDest { .. }
                | PromptKind::CompareDest
                | PromptKind::CompareFilterOptions {
                    option: FilterOption::Tolerance { .. }
                }
                | PromptKind::Log
                | PromptKind::TaggedSearch { .. }
        )
    }
}

/// Plain character of a key (Shift allowed, no Ctrl/Alt).
pub(super) fn plain_char(k: Key) -> Option<char> {
    match k.code {
        KeyCode::Char(c) if !k.mods.ctrl && !k.mods.alt => Some(c),
        _ => None,
    }
}

/// Lower-case menu letter of a key.
pub(super) fn menu_char(k: Key) -> Option<char> {
    plain_char(k).and_then(|c| c.to_lowercase().next())
}

pub(super) fn is(k: Key, code: KeyCode) -> bool {
    k.code == code && !k.mods.ctrl && !k.mods.alt && !k.mods.shift
}

/// Standard input line editing (manual 2.1.3). Returns false if `k` is not
/// an editing key.
pub(crate) fn edit_line(line: &mut InputLine, k: Key) -> bool {
    let ctrl = k.mods.ctrl;
    match k.code {
        KeyCode::Char(c) if !ctrl && !k.mods.alt => line.insert(c),
        KeyCode::Backspace if ctrl => line.clear(),
        KeyCode::Backspace => line.backspace(),
        KeyCode::Delete if ctrl => line.kill_to_end(),
        KeyCode::Delete => line.delete(),
        KeyCode::Left if ctrl => line.word_left(),
        KeyCode::Left => line.left(),
        KeyCode::Right if ctrl => line.word_right(),
        KeyCode::Right => line.right(),
        KeyCode::Home if ctrl => line.kill_to_start(),
        KeyCode::Home => line.home(),
        KeyCode::End if ctrl => line.kill_to_end(),
        KeyCode::End => line.end(),
        KeyCode::Insert => line.toggle_overwrite(),
        _ => return false,
    }
    true
}

/// Up / Down / F3: a history entry for the line, if any.
pub(crate) fn history_key(h: &mut History, k: Key) -> Option<Option<String>> {
    if is(k, KeyCode::Up) {
        Some(h.prev().map(str::to_owned))
    } else if is(k, KeyCode::Down) {
        Some(h.next().map(str::to_owned))
    } else if is(k, KeyCode::F(3)) {
        Some(h.recent().map(str::to_owned))
    } else {
        None
    }
}

/// Spell search pattern match (1.3.4): case-insensitive, anchored at the
/// start of the name, `*` matches any run of characters.
fn spell_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    // Iterative glob with an implicit trailing `*` (prefix match).
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while pi < p.len() {
        if p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if ni < n.len() && p[pi] == n[ni] {
            pi += 1;
            ni += 1;
        } else if let Some((sp, sn)) = star {
            if sn >= n.len() {
                return false;
            }
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    true
}

impl App {
    pub(super) fn open(&mut self, kind: PromptKind, text: &str) {
        self.open_info(kind, text, String::new());
    }

    /// Opens a prompt with [`Prompt::info`].
    pub(super) fn open_info(&mut self, kind: PromptKind, text: &str, info: String) {
        let mut line = InputLine::default();
        line.set(text);
        self.pane.prompt = Some(Prompt {
            kind,
            line,
            info,
            history_row: None,
            suggestion: None,
            selected: false,
        });
    }

    /// Tab / Ctrl-Tab in the rename line: changes the case of the name or
    /// of the extension (nothing for tagged files).
    pub(super) fn case_key(&mut self, k: Key) -> Option<Vec<Effect>> {
        if k.code != KeyCode::Tab || k.mods.alt || k.mods.shift {
            return None;
        }
        let Some(edit) = self.case_edit.as_mut() else {
            return Some(Vec::new());
        };
        if !edit.utf8 {
            return Some(vec![Effect::Beep]);
        }
        let line = self.pane.prompt.as_ref()?.line.text.clone();
        let text = edit.press(&line, k.mods.ctrl);
        self.set_line(&text);
        Some(vec![Effect::Redraw])
    }

    pub(super) fn close_prompt(&mut self) {
        self.case_edit = None;
        self.pane.prompt = None;
    }

    pub(super) fn line_text(&self) -> String {
        self.pane
            .prompt
            .as_ref()
            .map(|p| p.line.text.clone())
            .unwrap_or_default()
    }

    pub(super) fn set_line(&mut self, text: &str) {
        if let Some(p) = self.pane.prompt.as_mut() {
            p.line.set(text);
        }
    }

    pub(super) fn open_menu(&mut self, kind: PromptKind) -> Vec<Effect> {
        self.open(kind, "");
        redraw()
    }

    pub(super) fn prompt_key(&mut self, k: Key) -> Vec<Effect> {
        let Some(kind) = self.pane.prompt.as_ref().map(|p| p.kind) else {
            return Vec::new();
        };
        if let Some(fx) = self.history_window_key(kind, k) {
            return fx;
        }
        // In the filter and search lines F2 is the case option, not the
        // Browse Window.
        let browses = !matches!(
            kind,
            PromptKind::Filter { .. } | PromptKind::TaggedSearch { .. }
        );
        if browses && is(k, KeyCode::F(2)) && !self.is_busy() {
            return self.open_browse();
        }
        match kind {
            PromptKind::Filter { case } => self.filter_key(k, case),
            PromptKind::Treespec { .. } => self.treespec_key(k),
            PromptKind::SpellSearch => self.spell_key(k),
            PromptKind::TaggedSearch { .. } => self.tagged_search_key(k),
            PromptKind::Invert { all } => self.invert_key(k, all),
            PromptKind::TagMenu { tag } => self.tag_menu_key(k, tag),
            PromptKind::Sort { ascending } => self.sort_key(k, ascending),
            PromptKind::QuitConfirm => {
                self.close_prompt();
                match menu_char(k) {
                    Some('y' | 'q') => vec![Effect::Quit],
                    _ => redraw(),
                }
            }
            PromptKind::OpAs => self.opas_key(k),
            PromptKind::OpDest => self.dest_key(k),
            PromptKind::MakePath => self.make_path_key(k),
            PromptKind::SourcePaths { mode } => self.source_paths_key(k, mode),
            PromptKind::ExtractPaths { mode } => self.extract_paths_key(k, mode),
            PromptKind::ReplaceMenu => self.replace_key(k),
            PromptKind::FileExists => self.file_exists_key(k),
            PromptKind::IntoItself => self.itself_key(k),
            PromptKind::DeleteConfirm => self.delete_key(k),
            PromptKind::AskEach => self.ask_each_key(k),
            PromptKind::Rename => self.rename_key(k),
            PromptKind::PackName => self.pack_name_key(k),
            PromptKind::ArchiveExists => self.archive_exists_key(k),
            PromptKind::EditName { alt } => self.edit_name_key(k, alt),
            PromptKind::Execute { terminal } => self.execute_key(k, terminal),
            PromptKind::CompareFiles { alt } => self.compare_files_key(k, alt),
            PromptKind::OpenWith => self.open_with_key(k),
            PromptKind::Attributes => self.attributes_key(k),
            PromptKind::NewDate => self.new_date_key(k),
            PromptKind::ConfirmMany { edit } => self.confirm_many_key(k, edit),
            PromptKind::RunConfirm => self.run_confirm_key(k),
            PromptKind::MakeDir => self.make_dir_key(k),
            PromptKind::DirRename => self.dir_rename_key(k),
            PromptKind::DirDelete => self.dir_delete_key(k),
            PromptKind::Prune { .. } => self.prune_key(k),
            PromptKind::GraftDest | PromptKind::MirrorDest { .. } | PromptKind::CompareDest => {
                self.dir_dest_key(k)
            }
            PromptKind::CompareOptions { criteria } => self.compare_options_key(k, criteria),
            PromptKind::CompareFilterMenu => self.compare_filter_menu_key(k),
            PromptKind::CompareFilterOptions { option } => {
                self.compare_filter_options_key(k, option)
            }
            PromptKind::Log => self.log_key(k),
            PromptKind::ReleaseDrive { unmount } => self.release_drive_key(k, unmount),
        }
    }

    /// Applies an editing key to the open line; false if `k` is not one.
    pub(super) fn edit(&mut self, k: Key) -> bool {
        self.pane
            .prompt
            .as_mut()
            .is_some_and(|p| edit_line(&mut p.line, k))
    }

    // -- menus --------------------------------------------------------------

    fn invert_key(&mut self, k: Key, all: bool) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            return redraw();
        }
        match menu_char(k) {
            Some('t' | 'i') => {
                self.close_prompt();
                self.invert_tags(all)
            }
            Some('f') => {
                self.close_prompt();
                self.pane.filter = self.pane.filter.clone().inverted();
                self.refresh();
                redraw()
            }
            _ => beep(),
        }
    }

    fn tag_menu_key(&mut self, k: Key, tag: bool) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            return redraw();
        }
        let up = if is(k, KeyCode::Up) || menu_char(k) == Some('u') {
            true
        } else if is(k, KeyCode::Down) || menu_char(k) == Some('d') {
            false
        } else {
            return beep();
        };
        self.close_prompt();
        self.tag_range(up, tag);
        redraw()
    }

    fn sort_key(&mut self, k: Key, ascending: bool) -> Vec<Effect> {
        let set_order = |app: &mut App, asc: bool| {
            if let Some(p) = app.pane.prompt.as_mut() {
                p.kind = PromptKind::Sort { ascending: asc };
            }
            redraw()
        };
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            return redraw();
        }
        if is(k, KeyCode::Up) || menu_char(k) == Some('>') {
            return set_order(self, true);
        }
        if is(k, KeyCode::Down) || menu_char(k) == Some('<') {
            return set_order(self, false);
        }
        let key = if is(k, KeyCode::Enter) {
            self.pane.sort.key
        } else {
            match menu_char(k) {
                Some('o') => return set_order(self, !ascending),
                Some('n') => SortKey::Name,
                Some('e') => SortKey::Extension,
                Some('d' | 't') => SortKey::Date,
                Some('s') => SortKey::Size,
                Some('p') => SortKey::Dir,
                _ => return beep(),
            }
        };
        self.close_prompt();
        self.pane.sort = Sort { key, ascending };
        if let Some(st) = self.pane.compare_filter.as_mut() {
            // The sort chosen is the one to come back after the filter.
            st.saved_sort = self.pane.sort;
        }
        self.share_sort();
        self.refresh();
        redraw()
    }

    // -- filter ---------------------------------------------------------------

    pub(super) fn open_filter(&mut self) -> Vec<Effect> {
        self.histories.filter.end_browse();
        self.open(
            PromptKind::Filter {
                case: self.filter_case,
            },
            "",
        );
        redraw()
    }

    fn filter_key(&mut self, k: Key, case: bool) -> Vec<Effect> {
        if is(k, KeyCode::F(2)) {
            if let Some(p) = self.pane.prompt.as_mut() {
                p.kind = PromptKind::Filter { case: !case };
            }
            return redraw();
        }
        if is(k, KeyCode::Esc) {
            self.close_prompt();
            return redraw();
        }
        if is(k, KeyCode::Enter) {
            let text = self.line_text();
            return if self.apply_filter(&text, case) {
                self.filter_case = case;
                self.close_prompt();
                redraw()
            } else {
                beep()
            };
        }
        if k.code == KeyCode::Tab && !k.mods.ctrl && !k.mods.alt {
            return self.suggest_filter(k.mods.shift);
        }
        if is(k, KeyCode::F(4)) {
            let cur = self.pane.filter_text.clone();
            self.set_line(&cur);
            return redraw();
        }
        if let Some(entry) = history_key(&mut self.histories.filter, k) {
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

    /// Tab / Shift-Tab in a file window: the next or previous filter built
    /// from the highlighted file replaces the line. After any other change
    /// of the line it starts over at the first (`back`: the last) one.
    fn suggest_filter(&mut self, back: bool) -> Vec<Effect> {
        if !matches!(self.pane.window, Window::File(_)) {
            return Vec::new();
        }
        let Some(r) = self.current_file() else {
            return Vec::new();
        };
        let e = &self.tree.files(r.dir)[r.idx];
        let all = filter_suggestions(&e.name, e.size, e.mtime, self.zone);
        let Some(p) = self.pane.prompt.as_mut() else {
            return Vec::new();
        };
        let n = all.len();
        let shown = p.suggestion.filter(|&i| all[i] == p.line.text);
        let next = match (shown, back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        };
        p.suggestion = Some(next);
        p.line.set(&all[next]);
        redraw()
    }

    /// Parses and applies a filter (empty = `*.*`); false if invalid.
    fn apply_filter(&mut self, text: &str, case: bool) -> bool {
        let text = text.trim();
        let (filter, text) = if text.is_empty() {
            (Filter::all(), "*.*")
        } else {
            match Filter::parse_cased(text, self.today(), case) {
                Ok(f) => (f.in_zone(self.zone), text),
                Err(_) => return false,
            }
        };
        self.histories.filter.push(text);
        if !filter.is_default() {
            self.recent_filters
                .retain(|(t, c)| (t.as_str(), c.unwrap_or(case)) != (text, case));
            self.recent_filters.insert(0, (text.to_owned(), Some(case)));
            self.recent_filters.truncate(2);
        }
        self.pane.filter = filter;
        self.pane.filter_text = text.to_owned();
        self.refresh();
        true
    }

    /// Ctrl-F: switch to the other of the two most recent filters.
    pub(super) fn previous_filter(&mut self) -> Vec<Effect> {
        let now = (
            self.pane.filter_text.as_str(),
            self.pane.filter.case_sensitive(),
        );
        let preset = self.filter_case;
        let other = (self.recent_filters.iter())
            .map(|(t, c)| (t, c.unwrap_or(preset)))
            .find(|&(t, c)| (t.as_str(), c) != now)
            .map(|(t, c)| (t.clone(), c));
        match other {
            Some((t, case)) if self.apply_filter(&t, case) => redraw(),
            _ => beep(),
        }
    }

    // -- spell search ---------------------------------------------------------

    pub(super) fn open_spell(&mut self) -> Vec<Effect> {
        self.histories.spell.end_browse();
        self.open(PromptKind::SpellSearch, "");
        redraw()
    }

    /// Row of the next match of `pattern`, starting at `row + start` and
    /// stepping forward or backward (wrapping).
    fn spell_find(&self, pattern: &str, start: usize, forward: bool) -> Option<usize> {
        let names = self.active_names();
        let (len, row) = self.active();
        (0..len)
            .map(|off| {
                let off = (start + off) % len;
                if forward {
                    (row + off) % len
                } else {
                    (row + len - off) % len
                }
            })
            .find(|&i| spell_match(pattern, &names[i]))
    }

    fn spell_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) || is(k, KeyCode::Enter) {
            let text = self.line_text();
            self.histories.spell.push(&text);
            self.close_prompt();
            return redraw();
        }
        let pattern = self.line_text();
        let first_last = match k.code {
            KeyCode::Home if k.mods.ctrl => Some(true),
            KeyCode::End if k.mods.ctrl => Some(false),
            _ => None,
        };
        if let Some(first) = first_last {
            let names = self.active_names();
            let mut hits = (0..names.len()).filter(|&i| spell_match(&pattern, &names[i]));
            let hit = if first { hits.next() } else { hits.next_back() };
            return match hit {
                Some(i) => {
                    self.set_row(i);
                    redraw()
                }
                None => beep(),
            };
        }
        let step = if plain_char(k) == Some('"') || is(k, KeyCode::PgDn) {
            Some(true)
        } else if is(k, KeyCode::PgUp) {
            Some(false)
        } else {
            None
        };
        if let Some(forward) = step {
            return match self.spell_find(&pattern, 1, forward) {
                Some(i) => {
                    self.set_row(i);
                    redraw()
                }
                None => beep(),
            };
        }
        let before = self.pane.prompt.as_ref().map(|p| p.line.clone());
        if let Some(entry) = history_key(&mut self.histories.spell, k) {
            match entry {
                Some(e) => self.set_line(&e),
                None => return Vec::new(),
            }
        } else if !self.edit(k) {
            return Vec::new();
        }
        let text = self.line_text();
        if text == pattern {
            return redraw(); // cursor movement only
        }
        if text.is_empty() {
            return redraw();
        }
        match self.spell_find(&text, 0, true) {
            Some(i) => {
                self.set_row(i);
                redraw()
            }
            None => {
                if let (Some(p), Some(b)) = (self.pane.prompt.as_mut(), before) {
                    p.line = b;
                }
                beep()
            }
        }
    }
}

impl App {
    /// The prompts whose prefill starts selected, so that the first typed
    /// character replaces it instead of being appended: `as:` and `To:` of
    /// Copy/Move (not the extraction's `To:`, which shares the kind) and
    /// the Rename lines of files and directories. (Up/Down open the history
    /// window first, so they never reach [`App::selection_key`].) The rules, in [`App::selection_key`]: a printable
    /// key replaces, Backspace/Delete clear, other editing keys end the
    /// selection and keep the text; Enter, Esc, Tab and the history keys
    /// keep it. Whatever REPLACES the line afterwards (history, Tab through
    /// the destinations, a directory taken from the Browse Window) selects
    /// the new text again; a history entry appended with `+` ends it.
    pub(super) fn selects_prefill(&self) -> bool {
        match self.pane.prompt.as_ref().map(|p| p.kind) {
            Some(PromptKind::OpAs | PromptKind::Rename | PromptKind::DirRename) => true,
            Some(PromptKind::OpDest) => self.op_draft.as_ref().is_some_and(|d| d.archive.is_none()),
            _ => false,
        }
    }

    /// Selects the text of the line if this prompt does so (and there is
    /// any).
    pub(super) fn select_line(&mut self) {
        let on = self.selects_prefill();
        if let Some(p) = self.pane.prompt.as_mut() {
            p.selected = on && !p.line.text.is_empty();
        }
    }

    pub(super) fn set_selected(&mut self, on: bool) {
        if let Some(p) = self.pane.prompt.as_mut() {
            p.selected = on;
        }
    }

    /// Key handling while the text is selected; `Some` when the key is done.
    pub(super) fn selection_key(&mut self, k: Key) -> Option<Vec<Effect>> {
        if !self.prompt_selected() {
            return None;
        }
        let plain = !k.mods.ctrl && !k.mods.alt;
        match k.code {
            KeyCode::Char(_) if plain => {
                self.set_line("");
                self.set_selected(false);
            }
            KeyCode::Backspace | KeyCode::Delete if plain => {
                self.set_line("");
                self.set_selected(false);
                return Some(redraw());
            }
            KeyCode::Esc | KeyCode::Enter | KeyCode::Tab | KeyCode::F(3 | 4) => {}
            _ => self.set_selected(false),
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::spell_match;

    #[test]
    fn spell_match_is_prefix_glob_ignoring_case() {
        assert!(spell_match("ab", "ABC.txt"));
        assert!(!spell_match("bc", "abc"));
        assert!(spell_match("*bc", "abc"));
        assert!(spell_match("*.b", "c.bin"));
        assert!(spell_match("a*t", "abc.txt"));
        assert!(!spell_match("*.b", "a.txt"));
        assert!(spell_match("", "x"));
        assert!(spell_match("*", ""));
        assert!(!spell_match("x", ""));
    }
}
