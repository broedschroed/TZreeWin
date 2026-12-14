// SPDX-License-Identifier: GPL-3.0-or-later

//! The Extended Statistics window (`/`, `?`): figures of one logged drive.
//! `<` `>` look at another drive without moving either side.

use super::prompt::is;
use super::{beep, redraw, App, Effect};
use crate::filter::Filter;
use crate::keys::{Command, Key, KeyCode, Window};
use crate::tree::DirId;
use crate::view::{stats_for, Stats, WindowKind};

/// What the window says about the files of a drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriveStats {
    /// The top of the drive looked at.
    pub drive: DirId,
    /// The files of all its logged directories.
    pub total: Stats,
    /// Those of them matching the filter.
    pub matching: Stats,
    pub logged_dirs: usize,
    /// The list of the current window, whatever drive is looked at.
    pub shown: Stats,
}

/// [`DriveStats`] with the inputs they were computed from.
#[derive(Debug)]
pub(super) struct DriveCache {
    tree_generation: u64,
    list_rebuilds: u64,
    filter: Filter,
    stats: DriveStats,
}

impl App {
    /// The drive the open window looks at: the current one if that drive is
    /// gone. `None` if the window is closed (or the tree is out on a job).
    pub fn statistics_drive(&self) -> Option<DirId> {
        let drive = self.statistics.filter(|_| !self.is_busy())?;
        let logged = self.tree.drives().contains(&drive);
        Some(if logged { drive } else { self.tree.root() })
    }

    /// The figures of the Extended Statistics window while it is open.
    /// Cached, so repaints cost nothing.
    pub fn statistics(&self) -> Option<DriveStats> {
        let drive = self.statistics_drive()?;
        let tree_generation = self.tree.generation();
        let mut cache = self.statistics_cache.borrow_mut();
        if let Some(c) = cache.as_ref() {
            if c.stats.drive == drive
                && c.tree_generation == tree_generation
                && c.list_rebuilds == self.list_rebuilds
                && c.filter == self.pane.filter
            {
                return Some(c.stats);
            }
        }
        // As Showall on that drive.
        let (total, matching) = stats_for(
            &self.tree,
            WindowKind::Showall,
            drive,
            &self.pane.filter,
            false,
        );
        let dirs = self.tree.visible_dirs_of(drive);
        let stats = DriveStats {
            drive,
            total,
            matching,
            logged_dirs: dirs.into_iter().filter(|&d| self.tree.is_logged(d)).count(),
            shown: self.stats(),
        };
        *cache = Some(DriveCache {
            tree_generation,
            list_rebuilds: self.list_rebuilds,
            filter: self.pane.filter.clone(),
            stats,
        });
        Some(stats)
    }

    /// `/` / `?`: opens the window on the drive of the highlighted file or
    /// directory.
    pub(super) fn open_statistics(&mut self) -> Vec<Effect> {
        let d = self.current_file().map_or(self.pane.dir, |f| f.dir);
        self.statistics = Some(self.tree.drive_of(d).unwrap_or(self.tree.root()));
        redraw()
    }

    pub(super) fn close_statistics(&mut self) {
        self.statistics = None;
        *self.statistics_cache.borrow_mut() = None;
    }

    /// A key while the window is open.
    pub(super) fn statistics_key(&mut self, k: Key) -> Vec<Effect> {
        if is(k, KeyCode::Esc) || is(k, KeyCode::Enter) {
            self.close_statistics();
            return redraw();
        }
        if is(k, KeyCode::F(3)) {
            // The front end asks for the disk figures by itself.
            return redraw();
        }
        let next = match self.keymap.lookup(&Window::Dir, k) {
            Some(Command::PrevDrive) => false,
            Some(Command::NextDrive) => true,
            _ => return beep(),
        };
        let other = self
            .statistics_drive()
            .and_then(|d| self.neighbour_drive(d, next));
        match other {
            Some(top) => {
                self.statistics = Some(top);
                redraw()
            }
            None => Vec::new(),
        }
    }
}
