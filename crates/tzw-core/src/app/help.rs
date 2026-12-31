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

/// Declares [`HelpTopic`], its [`HelpTopic::ALL`] and [`HelpTopic::anchor`]
/// from one list, so none of them can miss a topic.
macro_rules! help_topics {
    ($($(#[$doc:meta])* $topic:ident => $anchor:literal,)*) => {
        /// A place in the manual F1 can open.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum HelpTopic {
            $($(#[$doc])* $topic,)*
        }

        impl HelpTopic {
            /// Every topic, in the order of the manual.
            pub const ALL: &'static [HelpTopic] = &[$(HelpTopic::$topic,)*];

            /// The named destination in the PDF manual.
            pub fn anchor(self) -> &'static str {
                match self {
                    $(HelpTopic::$topic => $anchor,)*
                }
            }
        }
    };
}

help_topics! {
    // Views.
    Dir => "ctx-dir",
    File => "ctx-file",
    Branch => "ctx-branch",
    Showall => "ctx-showall",
    Global => "ctx-global",
    Split => "ctx-split",
    Viewer => "ctx-viewer",
    Statistics => "ctx-statistics",
    Browse => "ctx-browse",
    History => "ctx-history",
    LogList => "ctx-loglist",
    Job => "ctx-job",
    Colors => "ctx-colors",
    // Marking and finding.
    Filter => "ctx-filter",
    Treespec => "ctx-treespec",
    SpellSearch => "ctx-spell-search",
    TaggedSearch => "ctx-tagged-search",
    TagMenu => "ctx-tag-menu",
    Invert => "ctx-invert",
    Sort => "ctx-sort",
    // File commands.
    Copy => "ctx-copy",
    Move => "ctx-move",
    Delete => "ctx-delete",
    FileExists => "ctx-file-exists",
    Rename => "ctx-rename",
    NewDate => "ctx-new-date",
    Attributes => "ctx-attributes",
    Open => "ctx-open",
    Edit => "ctx-edit",
    Execute => "ctx-execute",
    Pack => "ctx-pack",
    Extract => "ctx-extract",
    // Directory commands.
    MakeDir => "ctx-make-dir",
    DirRename => "ctx-dir-rename",
    DirDelete => "ctx-dir-delete",
    Prune => "ctx-prune",
    Graft => "ctx-graft",
    Mirror => "ctx-mirror",
    // Compare and drives.
    CompareDirs => "ctx-compare-dirs",
    CompareFilter => "ctx-compare-filter",
    CompareFiles => "ctx-compare-files",
    Log => "ctx-log",
    Release => "ctx-release",
    Quit => "ctx-quit",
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
        if self.in_archive() && self.viewer.is_none() {
            // The manual's section on archives.
            return HelpTopic::Extract;
        }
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
            PromptKind::OpAs
            | PromptKind::OpDest
            | PromptKind::MakePath
            | PromptKind::SourcePaths { .. }
            | PromptKind::ExtractPaths { .. }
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
            PromptKind::ConfirmMany { edit: false } | PromptKind::RunConfirm => HelpTopic::Open,
            PromptKind::Log => HelpTopic::Log,
            PromptKind::ReleaseDrive { .. } => HelpTopic::Release,
        }
    }

    /// The command behind a prompt that several commands share: the
    /// per-file questions, then the directory command, then the file
    /// operation (in the order the key handlers ask), then New date. Without any of them, the window.
    fn draft_topic(&self, kind: PromptKind) -> HelpTopic {
        if kind == PromptKind::AskEach {
            if let Some(a) = self.ask.as_ref() {
                return match a.then {
                    AskThen::Delete => HelpTopic::Delete,
                    AskThen::Rename(_) => HelpTopic::Rename,
                };
            }
        }
        if let Some(mirror) = self.dir_draft_is_mirror() {
            return if mirror {
                HelpTopic::Mirror
            } else {
                HelpTopic::Graft
            };
        }
        if let Some(d) = self.op_draft.as_ref() {
            return match (&d.archive, d.kind) {
                (Some(ArchiveDraft::Pack { .. }), _) => HelpTopic::Pack,
                (Some(ArchiveDraft::Extract { .. }), _) => HelpTopic::Extract,
                (None, Some(OpKind::Copy)) => HelpTopic::Copy,
                (None, Some(OpKind::Move)) => HelpTopic::Move,
                (None, Some(OpKind::Delete)) => HelpTopic::Delete,
                (None, None) => HelpTopic::Rename,
            };
        }
        if self.date_draft.is_some() {
            return HelpTopic::NewDate;
        }
        self.window_topic()
    }
}
