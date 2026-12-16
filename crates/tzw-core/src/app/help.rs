// SPDX-License-Identifier: GPL-3.0-or-later

//! Context help: F1 asks for the manual at the place that describes what is
//! open. Every [`HelpTopic`] is a named destination (`ctx-…`) in the PDF.

use super::archive::ArchiveDraft;
use super::fileops::AskThen;
use super::prompt::PromptKind;
use super::App;
use crate::keys::Window;
use crate::ops::OpKind;
use crate::view::WindowKind;

/// A place in the manual F1 can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HelpTopic {
    // Views.
    Dir,
    File,
    Branch,
    Showall,
    Global,
    Split,
    Viewer,
    Statistics,
    Browse,
    History,
    LogList,
    Job,
    // Marking and finding.
    Filter,
    Treespec,
    SpellSearch,
    TaggedSearch,
    TagMenu,
    Invert,
    Sort,
    // File commands.
    Copy,
    Move,
    Delete,
    FileExists,
    Rename,
    NewDate,
    Attributes,
    Open,
    Edit,
    Execute,
    Pack,
    Extract,
    // Directory commands.
    MakeDir,
    DirRename,
    DirDelete,
    Prune,
    Graft,
    Mirror,
    // Compare and drives.
    CompareDirs,
    CompareFilter,
    CompareFiles,
    Log,
    Release,
    Quit,
}

impl HelpTopic {
    /// Every topic, in the order of the manual.
    pub const ALL: &'static [HelpTopic] = &[
        HelpTopic::Dir,
        HelpTopic::File,
        HelpTopic::Branch,
        HelpTopic::Showall,
        HelpTopic::Global,
        HelpTopic::Split,
        HelpTopic::Viewer,
        HelpTopic::Statistics,
        HelpTopic::Browse,
        HelpTopic::History,
        HelpTopic::LogList,
        HelpTopic::Job,
        HelpTopic::Filter,
        HelpTopic::Treespec,
        HelpTopic::SpellSearch,
        HelpTopic::TaggedSearch,
        HelpTopic::TagMenu,
        HelpTopic::Invert,
        HelpTopic::Sort,
        HelpTopic::Copy,
        HelpTopic::Move,
        HelpTopic::Delete,
        HelpTopic::FileExists,
        HelpTopic::Rename,
        HelpTopic::NewDate,
        HelpTopic::Attributes,
        HelpTopic::Open,
        HelpTopic::Edit,
        HelpTopic::Execute,
        HelpTopic::Pack,
        HelpTopic::Extract,
        HelpTopic::MakeDir,
        HelpTopic::DirRename,
        HelpTopic::DirDelete,
        HelpTopic::Prune,
        HelpTopic::Graft,
        HelpTopic::Mirror,
        HelpTopic::CompareDirs,
        HelpTopic::CompareFilter,
        HelpTopic::CompareFiles,
        HelpTopic::Log,
        HelpTopic::Release,
        HelpTopic::Quit,
    ];

    /// The named destination in the PDF manual.
    pub fn anchor(self) -> &'static str {
        match self {
            HelpTopic::Dir => "ctx-dir",
            HelpTopic::File => "ctx-file",
            HelpTopic::Branch => "ctx-branch",
            HelpTopic::Showall => "ctx-showall",
            HelpTopic::Global => "ctx-global",
            HelpTopic::Split => "ctx-split",
            HelpTopic::Viewer => "ctx-viewer",
            HelpTopic::Statistics => "ctx-statistics",
            HelpTopic::Browse => "ctx-browse",
            HelpTopic::History => "ctx-history",
            HelpTopic::LogList => "ctx-loglist",
            HelpTopic::Job => "ctx-job",
            HelpTopic::Filter => "ctx-filter",
            HelpTopic::Treespec => "ctx-treespec",
            HelpTopic::SpellSearch => "ctx-spell-search",
            HelpTopic::TaggedSearch => "ctx-tagged-search",
            HelpTopic::TagMenu => "ctx-tag-menu",
            HelpTopic::Invert => "ctx-invert",
            HelpTopic::Sort => "ctx-sort",
            HelpTopic::Copy => "ctx-copy",
            HelpTopic::Move => "ctx-move",
            HelpTopic::Delete => "ctx-delete",
            HelpTopic::FileExists => "ctx-file-exists",
            HelpTopic::Rename => "ctx-rename",
            HelpTopic::NewDate => "ctx-new-date",
            HelpTopic::Attributes => "ctx-attributes",
            HelpTopic::Open => "ctx-open",
            HelpTopic::Edit => "ctx-edit",
            HelpTopic::Execute => "ctx-execute",
            HelpTopic::Pack => "ctx-pack",
            HelpTopic::Extract => "ctx-extract",
            HelpTopic::MakeDir => "ctx-make-dir",
            HelpTopic::DirRename => "ctx-dir-rename",
            HelpTopic::DirDelete => "ctx-dir-delete",
            HelpTopic::Prune => "ctx-prune",
            HelpTopic::Graft => "ctx-graft",
            HelpTopic::Mirror => "ctx-mirror",
            HelpTopic::CompareDirs => "ctx-compare-dirs",
            HelpTopic::CompareFilter => "ctx-compare-filter",
            HelpTopic::CompareFiles => "ctx-compare-files",
            HelpTopic::Log => "ctx-log",
            HelpTopic::Release => "ctx-release",
            HelpTopic::Quit => "ctx-quit",
        }
    }
}

impl App {
    /// The manual topic for what is open now. First match wins: the
    /// history list of a command line, the selected L list, the Browse
    /// Window (it sits on top of its prompt), the prompt (by its command),
    /// the viewer, the statistics, a running job, Split Screen, the
    /// window.
    pub fn help_topic(&self) -> HelpTopic {
        let prompt = self.pane.prompt.as_ref();
        if prompt.is_some_and(|p| p.history_row.is_some()) {
            return HelpTopic::History;
        }
        if self.log_list().is_some_and(|l| l.selected.is_some()) {
            return HelpTopic::LogList;
        }
        if self.browse.is_some() {
            return HelpTopic::Browse;
        }
        if let Some(p) = prompt {
            return self.prompt_topic(p.kind);
        }
        if self.viewer.is_some() {
            return HelpTopic::Viewer;
        }
        if self.statistics.is_some() {
            return HelpTopic::Statistics;
        }
        if self.is_busy() {
            return HelpTopic::Job;
        }
        if self.split.is_some() {
            return HelpTopic::Split;
        }
        self.window_topic()
    }

    fn window_topic(&self) -> HelpTopic {
        match self.pane.window {
            Window::Dir | Window::Dialog => HelpTopic::Dir,
            Window::File(WindowKind::Normal) => HelpTopic::File,
            Window::File(WindowKind::Branch) => HelpTopic::Branch,
            Window::File(WindowKind::Showall) => HelpTopic::Showall,
            Window::File(WindowKind::Global) => HelpTopic::Global,
            Window::Viewer => HelpTopic::Viewer,
        }
    }

    /// No `_` arm: a new prompt kind needs a topic.
    fn prompt_topic(&self, kind: PromptKind) -> HelpTopic {
        match kind {
            PromptKind::Filter { .. } => HelpTopic::Filter,
            PromptKind::Treespec { .. } => HelpTopic::Treespec,
            PromptKind::SpellSearch => HelpTopic::SpellSearch,
            PromptKind::TaggedSearch { .. } => HelpTopic::TaggedSearch,
            PromptKind::Invert { .. } => HelpTopic::Invert,
            PromptKind::TagMenu { .. } => HelpTopic::TagMenu,
            PromptKind::Sort { .. } => HelpTopic::Sort,
            PromptKind::QuitConfirm => HelpTopic::Quit,
            PromptKind::OpDest
            | PromptKind::MakePath
            | PromptKind::SourcePaths { .. }
            | PromptKind::ReplaceMenu
            | PromptKind::IntoItself
            | PromptKind::AskEach => self.draft_topic(kind),
            PromptKind::FileExists | PromptKind::ArchiveExists => HelpTopic::FileExists,
            PromptKind::DeleteConfirm => HelpTopic::Delete,
            PromptKind::Rename => HelpTopic::Rename,
            PromptKind::PackName => HelpTopic::Pack,
            PromptKind::EditName { .. } => HelpTopic::Edit,
            PromptKind::Execute { .. } => HelpTopic::Execute,
            PromptKind::MakeDir => HelpTopic::MakeDir,
            PromptKind::DirRename => HelpTopic::DirRename,
            PromptKind::DirDelete => HelpTopic::DirDelete,
            PromptKind::Prune { .. } => HelpTopic::Prune,
            PromptKind::GraftDest => HelpTopic::Graft,
            PromptKind::MirrorDest { .. } => HelpTopic::Mirror,
            PromptKind::CompareDest | PromptKind::CompareOptions { .. } => HelpTopic::CompareDirs,
            PromptKind::CompareFilterMenu | PromptKind::CompareFilterOptions { .. } => {
                HelpTopic::CompareFilter
            }
            PromptKind::Attributes => HelpTopic::Attributes,
            PromptKind::NewDate => HelpTopic::NewDate,
            PromptKind::CompareFiles { .. } => HelpTopic::CompareFiles,
            PromptKind::OpenWith => HelpTopic::Open,
            PromptKind::ConfirmMany { edit: true } => HelpTopic::Edit,
            PromptKind::ConfirmMany { edit: false } => HelpTopic::Open,
            PromptKind::Log => HelpTopic::Log,
            PromptKind::ReleaseDrive { .. } => HelpTopic::Release,
        }
    }

    /// The command behind a prompt that several commands share: the
    /// per-file questions, then the file operation, then the directory
    /// command, then New date. Without any of them, the window.
    fn draft_topic(&self, kind: PromptKind) -> HelpTopic {
        if kind == PromptKind::AskEach {
            if let Some(a) = self.ask.as_ref() {
                return match a.then {
                    AskThen::Delete => HelpTopic::Delete,
                    AskThen::Rename(_) => HelpTopic::Rename,
                };
            }
        }
        if let Some(d) = self.op_draft.as_ref() {
            return match (&d.archive, d.kind) {
                (Some(ArchiveDraft::Pack { .. }), _) => HelpTopic::Pack,
                (Some(ArchiveDraft::Unpack { .. }), _) => HelpTopic::Extract,
                (None, Some(OpKind::Copy)) => HelpTopic::Copy,
                (None, Some(OpKind::Move)) => HelpTopic::Move,
                (None, Some(OpKind::Delete)) => HelpTopic::Delete,
                (None, None) => HelpTopic::Rename,
            };
        }
        if let Some(mirror) = self.dir_draft_is_mirror() {
            return if mirror {
                HelpTopic::Mirror
            } else {
                HelpTopic::Graft
            };
        }
        if self.date_draft.is_some() {
            return HelpTopic::NewDate;
        }
        self.window_topic()
    }
}
