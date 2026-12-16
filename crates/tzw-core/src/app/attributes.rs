// SPDX-License-Identifier: GPL-3.0-or-later

//! Attributes (A, Ctrl-A, Alt-A; manual 2.2, 2.5, 2.6): the prompt for the
//! new mode of the highlighted file, the tagged files or the current
//! directory. The change itself is [`crate::chmod`].

use std::ffi::OsString;

use super::fileops::{plural, STALE_MSG};
use super::prompt::{history_key, is};
use super::{beep, redraw, App, Effect, OpRequest, PromptKind};
use crate::attrs::mode_string;
use crate::chmod::{self, ChmodPlan, ModeSpec, Target};
use crate::keys::{Key, KeyCode};
use crate::tree::DirId;

const LINK_MSG: &str = "A symbolic link has no attributes of its own: not changed";

/// The command between its key and its request.
#[derive(Debug, Clone)]
pub(super) struct AttrDraft {
    targets: Vec<Target>,
    tagged: bool,
    label: String,
    /// [`crate::tree::Tree::structure_generation`] when the targets were
    /// taken.
    generation: u64,
}

fn is_link(mode: u32) -> bool {
    mode & 0o170000 == 0o120000
}

fn shown(mode: u32) -> String {
    format!("{} {:03o}", mode_string(mode), mode & 0o7777)
}

impl App {
    /// The directories of the targets of an open attribute command.
    pub(super) fn attr_draft_paths(&self) -> Vec<std::path::PathBuf> {
        let Some(d) = self.attr_draft.as_ref() else {
            return Vec::new();
        };
        (d.targets.iter())
            .filter(|t| (t.dir.0 as usize) < self.tree.dir_count())
            .map(|t| self.tree.path(t.dir))
            .collect()
    }

    pub(super) fn carry_attr_draft(&mut self, before: u64, now: u64) {
        if let Some(d) = self.attr_draft.as_mut().filter(|d| d.generation == before) {
            d.generation = now;
        }
    }

    fn target(&self, dir: DirId, name: Option<OsString>) -> Target {
        // A file must still be the one listed; a directory what it is now.
        let listed = name.as_ref().and_then(|n| {
            let files = self.tree.files(dir);
            files.iter().find(|f| f.name == *n).map(|f| f.id)
        });
        let ident = listed.or_else(|| chmod::ident_of(&self.tree, dir, name.as_ref()).ok());
        Target { dir, name, ident }
    }

    /// A / Ctrl-A in a file window. `true` = the tagged files.
    pub(super) fn attributes_cmd(&mut self, tagged: bool) -> Vec<Effect> {
        let Some(items) = self.op_items(tagged) else {
            return beep();
        };
        let entry = |r: &crate::view::FileRef| &self.tree.files(r.dir)[r.idx];
        let targets: Vec<Target> = items
            .iter()
            .map(|r| self.target(r.dir, Some(entry(r).name.clone())))
            .collect();
        let label = if tagged {
            // The mode, if all files that have one share it.
            let mut modes = items.iter().map(|r| entry(r).mode).filter(|&m| !is_link(m));
            let first = modes.next();
            let common = first.filter(|&m| modes.all(|o| o & 0o7777 == m & 0o7777));
            let what = plural(items.len(), "tagged file");
            match common {
                Some(m) => format!("Attributes of {what} ({}):", shown(m)),
                None => format!("Attributes of {what}:"),
            }
        } else {
            let e = entry(&items[0]);
            if is_link(e.mode) {
                self.set_message(LINK_MSG);
                return beep();
            }
            format!(
                "Attributes of {} ({}):",
                e.name.to_string_lossy(),
                shown(e.mode)
            )
        };
        self.open_attributes(targets, tagged, label)
    }

    /// A / Alt-A in the directory window: the current directory.
    pub(super) fn dir_attributes_cmd(&mut self) -> Vec<Effect> {
        let dir = self.pane.dir;
        let target = self.target(dir, None);
        if target.ident.is_none() {
            self.set_message("Cannot read this directory");
            return beep();
        }
        let label = format!(
            "Attributes of directory {} ({}):",
            self.tree.dir_name(dir).to_string_lossy(),
            shown(self.tree.dir_mode(dir))
        );
        self.open_attributes(vec![target], false, label)
    }

    fn open_attributes(
        &mut self,
        targets: Vec<Target>,
        tagged: bool,
        label: String,
    ) -> Vec<Effect> {
        self.histories.attributes.end_browse();
        self.attr_draft = Some(AttrDraft {
            targets,
            tagged,
            label: label.clone(),
            generation: self.tree.structure_generation(),
        });
        self.open_info(PromptKind::Attributes, "", label);
        redraw()
    }

    fn cancel_attributes(&mut self) -> Vec<Effect> {
        self.close_prompt();
        self.attr_draft = None;
        redraw()
    }

    pub(super) fn attributes_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) {
            return self.cancel_attributes();
        }
        if is(k, KeyCode::Enter) {
            return self.accept_attributes();
        }
        if let Some(entry) = history_key(&mut self.histories.attributes, k) {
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

    fn accept_attributes(&mut self) -> Vec<Effect> {
        let text = self.line_text();
        if text.is_empty() {
            return self.cancel_attributes();
        }
        let Some(spec) = ModeSpec::parse(&text) else {
            let label = self.attr_draft.as_ref().map(|d| d.label.clone());
            if let (Some(p), Some(label)) = (self.pane.prompt.as_mut(), label) {
                p.info = format!("Error: invalid mode.  {label}");
            }
            return beep();
        };
        self.histories.attributes.push(&text);
        let Some(d) = self.attr_draft.take() else {
            return self.cancel_attributes();
        };
        self.close_prompt();
        if d.generation != self.tree.structure_generation() {
            self.set_message(STALE_MSG);
            return beep();
        }
        vec![
            Effect::StartOp(OpRequest::Chmod(ChmodPlan {
                targets: d.targets,
                spec,
                untag: d.tagged,
            })),
            Effect::Redraw,
        ]
    }
}
