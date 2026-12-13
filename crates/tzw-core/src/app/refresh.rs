// SPDX-License-Identifier: GPL-3.0-or-later

//! F3 / Shift-F3 (manual 2.2, 2.5): what each window reads again. The work
//! itself is [`crate::refresh`], run like a file operation.

use super::{beep, redraw, App, Effect, OpRequest};
use crate::keys::Window;
use crate::refresh::{Branch, RefreshPlan};
use crate::tree::DirId;
use crate::view::{visit_dirs, WindowKind};

impl App {
    pub(super) fn refresh_cmd(&mut self, next_level_only: bool) -> Vec<Effect> {
        self.mounts_now();
        let mut plan = RefreshPlan::default();
        match self.pane.window {
            Window::File(kind) => plan.files = self.listed_dirs(kind, self.pane.dir),
            _ => {
                let dir = self.pane.dir;
                // Not asked of a network directory: the answer may take long.
                let remote = self.tree.mounts().is_remote(&self.tree.path(dir));
                if !self.any_logged(dir) && (remote || self.tree.is_real_dir(dir)) {
                    self.set_message("The directory is not logged (+ logs it)");
                    return beep();
                }
                plan.branches.push(Branch {
                    dir,
                    next_level_only,
                });
            }
        }
        // Both sides of a Split Screen show the disk as it is afterwards.
        if let Some((window, dir)) = self.inactive_scope() {
            let kind = match window {
                Window::File(k) => k,
                _ => {
                    // It shows the tree: subdirectories come and go there.
                    plan.levels = plan.files.clone();
                    plan.branches.push(Branch {
                        dir,
                        next_level_only,
                    });
                    WindowKind::Normal
                }
            };
            for d in self.listed_dirs(kind, dir) {
                if !plan.files.contains(&d) {
                    plan.files.push(d);
                }
            }
        }
        let mut out = redraw();
        out.insert(0, Effect::StartOp(OpRequest::Refresh(plan)));
        out
    }

    /// The directories a file window of `kind` on `dir` lists from.
    fn listed_dirs(&self, kind: WindowKind, dir: DirId) -> Vec<DirId> {
        visit_dirs(&self.tree, kind, self.tree.nearest_attached(dir))
    }

    /// True if anything of the branch of `d` is logged.
    fn any_logged(&self, d: DirId) -> bool {
        self.tree.is_logged(d) || self.tree.children(d).iter().any(|&c| self.any_logged(c))
    }
}
