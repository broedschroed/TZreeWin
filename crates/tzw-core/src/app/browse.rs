// SPDX-License-Identifier: GPL-3.0-or-later

//! The Browse Window (manual 1.9): F2 in an input line that wants a
//! directory shows the tree to pick one from.
//!
//! It works on the App's tree. What it logs (`+`, `*`, going above the start
//! of the tree) is really read, but no directory is read twice, so file
//! references and tags stay valid. Collapsing and the choice of showing
//! hidden directories belong to the window alone. A root raised to browse
//! above it is lowered again when the window closes, so the main window is
//! as before.

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::fileops::is_lossy;
use super::hidden::is_hidden_path;
use super::prompt::{is, PromptKind};
use super::{beep, redraw, App, Effect};
use crate::hidden::is_hidden_name;
use crate::keys::{Key, KeyCode};
use crate::tree::{log_dir, CancelToken, DirId, LogOptions};

/// Time [`App::browse_tick`] spends logging before it returns.
const SLICE: Duration = Duration::from_millis(20);

/// The open Browse Window.
#[derive(Debug)]
pub struct Browse {
    /// The highlighted directory.
    pub dir: DirId,
    /// First visible row of [`App::browse_rows`].
    pub scroll: usize,
    show_hidden: bool,
    collapsed: HashSet<DirId>,
    page_rows: usize,
    /// Directories `*` still has to look at.
    pending: VecDeque<DirId>,
    logged: usize,
    /// The tops of the drives when the window opened.
    tops: Vec<DirId>,
    /// The open command was up to date when the window opened.
    fresh_op: bool,
    fresh_dir: bool,
}

/// True for the input lines that take a directory.
fn takes_directory(kind: PromptKind) -> bool {
    matches!(
        kind,
        PromptKind::OpDest
            | PromptKind::Log
            | PromptKind::GraftDest
            | PromptKind::MirrorDest { .. }
            | PromptKind::CompareDest
            | PromptKind::Treespec { .. }
    )
}

impl App {
    /// The Browse Window, while it is open.
    pub fn browse(&self) -> Option<&Browse> {
        self.browse.as_deref()
    }

    /// The directories of the Browse Window in display order.
    pub fn browse_rows(&self) -> Vec<DirId> {
        let Some(b) = self.browse.as_deref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        // The drive of the highlighted directory.
        let mut stack = vec![self.tree.top_of(b.dir)];
        while let Some(d) = stack.pop() {
            out.push(d);
            if !b.collapsed.contains(&d) {
                stack.extend(self.browse_children(b, d).into_iter().rev());
            }
        }
        out
    }

    /// True if the branch characters and lists of the Browse Window include
    /// hidden directories.
    pub fn browse_shows_hidden(&self) -> bool {
        self.browse.as_deref().is_some_and(|b| b.show_hidden)
    }

    /// True if `d` is collapsed in the Browse Window.
    pub fn browse_collapsed(&self, d: DirId) -> bool {
        self.browse
            .as_deref()
            .is_some_and(|b| b.collapsed.contains(&d))
    }

    /// The last subdirectory of `d` the Browse Window knows (hidden ones
    /// only if it shows them), collapsed or not.
    pub fn browse_last_child(&self, d: DirId) -> Option<DirId> {
        let shows_hidden = self.browse_shows_hidden();
        self.tree
            .children(d)
            .iter()
            .rev()
            .copied()
            .find(|&c| shows_hidden || !is_hidden_name(self.tree.dir_name(c)))
    }

    fn browse_children(&self, b: &Browse, d: DirId) -> Vec<DirId> {
        self.tree
            .children(d)
            .iter()
            .copied()
            .filter(|&c| b.show_hidden || !is_hidden_name(self.tree.dir_name(c)))
            .collect()
    }

    /// F2 in an input line: opens the window, if the line takes a directory.
    pub(super) fn open_browse(&mut self) -> Vec<Effect> {
        if !self
            .pane
            .prompt
            .as_ref()
            .is_some_and(|p| takes_directory(p.kind))
        {
            return Vec::new();
        }
        let text = self.line_text();
        // In an archive the window shows the disk: the real tree comes in
        // while it is open.
        let from_archive = self.in_archive();
        if from_archive && !self.extract_draft_open() {
            return Vec::new();
        }
        let typed = (!text.trim().is_empty()).then(|| self.dest_for_text(&text));
        if from_archive {
            self.browse_swap_in();
        }
        let start = if let Some(t) = typed {
            t
        } else {
            self.browse_last
                .clone()
                .filter(|p| self.tree.mounts().is_remote(p) || p.is_dir())
                .unwrap_or_else(|| self.tree.path(self.pane.dir))
        };
        let generation = self.tree.structure_generation();
        self.browse = Some(Box::new(Browse {
            dir: self.pane.dir,
            scroll: 0,
            show_hidden: self.tree.show_hidden(),
            collapsed: HashSet::new(),
            page_rows: self.page_rows,
            pending: VecDeque::new(),
            logged: 0,
            tops: self.tree.drives().to_vec(),
            fresh_op: self.op_draft_generation() == Some(generation),
            fresh_dir: self.dir_draft_generation() == Some(generation),
        }));
        self.browse_to(&start);
        redraw()
    }

    /// Highlights the directory `path`, or the nearest one above it that
    /// exists, reading the levels on the way that were not logged.
    fn browse_to(&mut self, path: &Path) {
        let real = if self.tree.mounts().is_remote(path) {
            // Not looked at on the disk: a dead server would hang.
            Some(path.to_owned())
        } else {
            path.ancestors()
                .filter_map(|p| fs::canonicalize(p).ok())
                .find(|p| p.is_dir())
        };
        let mut dir = self.pane.dir;
        if let Some(target) = real {
            // The drive holding it; else the browsed drive raised, as long
            // as that takes in no other drive.
            let mut top = self
                .browse
                .as_ref()
                .map_or(self.tree.root(), |b| self.tree.top_of(b.dir));
            let below = loop {
                if let Some(found) = self.tree.drive_for(&target) {
                    break Some(found);
                }
                match self.tree.raise_drive(top, false) {
                    Some(t) => top = t,
                    None => break None,
                }
            };
            if let Some((top, rest)) = below {
                dir = top;
                for name in rest.iter() {
                    if self.tree.is_door(dir) {
                        // The mount's content belongs to another drive.
                        break;
                    }
                    self.browse_log(dir);
                    let child = self
                        .tree
                        .children(dir)
                        .iter()
                        .copied()
                        .find(|&c| self.tree.dir_name(c) == name);
                    dir = match child {
                        Some(c) => c,
                        // Made since its parent was read.
                        None => self.tree.add_unlogged_child(dir, name),
                    };
                }
                if let Some(b) = self.browse.as_mut() {
                    b.show_hidden |= is_hidden_path(&rest);
                }
            }
        }
        if let Some(b) = self.browse.as_mut() {
            // Whatever was collapsed on the way opens again.
            let mut d = dir;
            while let Some(p) = self.tree.parent(d) {
                b.collapsed.remove(&p);
                d = p;
            }
            b.dir = dir;
        }
        self.browse_show_cursor();
    }

    /// Reads one level of `d`, unless it is logged already (reading it again
    /// would drop its tags).
    fn browse_log(&mut self, d: DirId) -> bool {
        if self.tree.is_logged(d) {
            return false;
        }
        if self.tree.mounts().is_remote(&self.tree.path(d)) {
            // Read in the background (see App::expand).
            self.expand(d);
            return true;
        }
        let _ = log_dir(
            &mut self.tree,
            d,
            false,
            &LogOptions::default(),
            &CancelToken::default(),
            &mut |_| {},
        );
        self.tree.is_logged(d)
    }

    /// L in the Browse Window: the mount point `dir` as a drive of its own
    /// (logged one level, in the background on a network), browsed at
    /// once. Only for mount points: the window has no input line for
    /// another directory.
    fn browse_log_drive(&mut self, dir: DirId) -> Vec<Effect> {
        if !self.tree.is_door(dir) {
            self.set_message("L here logs a mount point (\u{bb}) as a drive of its own");
            return beep();
        }
        let top = self.door_drive_now(dir);
        if let Some(b) = self.browse.as_mut() {
            b.dir = top;
            b.scroll = 0;
        }
        self.browse_show_cursor();
        redraw()
    }

    /// Puts the highlight on a directory that is listed and scrolls it into
    /// view.
    pub(super) fn browse_show_cursor(&mut self) {
        let Some(mut b) = self.browse.take() else {
            return;
        };
        let mut d = self.tree.nearest_attached(b.dir);
        let mut cur = d;
        while let Some(p) = self.tree.parent(cur) {
            let hidden = !b.show_hidden && is_hidden_name(self.tree.dir_name(cur));
            if hidden || b.collapsed.contains(&p) {
                d = p;
            }
            cur = p;
        }
        b.dir = d;
        self.browse = Some(b);
        let rows = self.browse_rows();
        if let Some(b) = self.browse.as_mut() {
            let row = rows.iter().position(|&r| r == b.dir).unwrap_or(0);
            let page = b.page_rows.max(1);
            let mut s = b.scroll.min(rows.len().saturating_sub(page));
            if row < s {
                s = row;
            } else if row >= s + page {
                s = row + 1 - page;
            }
            b.scroll = s;
        }
    }

    /// The visible rows the GUI has for the window.
    pub(super) fn set_browse_page_rows(&mut self, rows: usize) {
        if let Some(b) = self.browse.as_mut() {
            b.page_rows = rows.max(1);
        }
        self.browse_show_cursor();
    }

    /// Continues a `*`; true if the display changed. Call it periodically.
    pub fn browse_tick(&mut self) -> bool {
        if self.browse.as_ref().is_none_or(|b| b.pending.is_empty()) {
            return false;
        }
        let start = Instant::now();
        while let Some(d) = self.browse.as_mut().and_then(|b| b.pending.pop_front()) {
            if !self.tree.is_attached(d) {
                continue;
            }
            let read = self.browse_log(d);
            let children = self.tree.children(d).to_vec();
            if let Some(b) = self.browse.as_mut() {
                b.logged += usize::from(read);
                b.collapsed.remove(&d);
                b.pending.extend(children);
            }
            if start.elapsed() >= SLICE {
                break;
            }
        }
        let message = self.browse.as_ref().map(|b| {
            if b.pending.is_empty() {
                format!("Directories logged: {}", b.logged)
            } else {
                format!("Logging ... {} directories (Esc stops)", b.logged)
            }
        });
        self.message = message;
        self.browse_show_cursor();
        true
    }

    /// Closes the window: a raised root is lowered again and the open
    /// command stays valid (only unread directories were read).
    pub(super) fn close_browse(&mut self) {
        let Some(b) = self.browse.take() else {
            return;
        };
        for t in b.tops {
            if self.tree.parent(t).is_some() {
                self.tree.lower_root(t);
            }
        }
        if self.browse_swap_out() {
            // The draft belongs to the archive's tree, which did not change.
            self.refresh();
            return;
        }
        let generation = self.tree.structure_generation();
        self.keep_drafts_fresh(b.fresh_op, b.fresh_dir, generation);
        self.refresh();
    }

    /// Enter: the path of the highlighted directory goes into the line.
    fn browse_select(&mut self) -> Vec<Effect> {
        let Some(path) = self.browse.as_ref().map(|b| self.tree.path(b.dir)) else {
            return Vec::new();
        };
        self.close_browse();
        self.browse_last = Some(path.clone());
        let text = path.display().to_string();
        if matches!(
            self.pane.prompt.as_ref().map(|p| p.kind),
            Some(PromptKind::Treespec { .. })
        ) {
            self.treespec_take(&path);
            return redraw();
        }
        if is_lossy(&text, &path) {
            self.raw_dests.insert(text.clone(), path);
        }
        self.set_line(&text);
        self.select_line();
        redraw()
    }

    pub(super) fn browse_key(&mut self, k: Key) -> Vec<Effect> {
        let ctrl = k.mods.ctrl && !k.mods.alt;
        if is(k, KeyCode::Esc) {
            if let Some(b) = self.browse.as_mut() {
                if !b.pending.is_empty() {
                    b.pending.clear();
                    self.set_message("Logging stopped");
                    return redraw();
                }
            }
            self.close_browse();
            return redraw();
        }
        if is(k, KeyCode::Enter) {
            return self.browse_select();
        }
        if is(k, KeyCode::F(4)) {
            let current = self.tree.path(self.pane.dir);
            self.browse_to(&current);
            return redraw();
        }
        if ctrl && matches!(k.code, KeyCode::Char('h' | 'H')) {
            if let Some(b) = self.browse.as_mut() {
                b.show_hidden = !b.show_hidden;
            }
            self.browse_show_cursor();
            return redraw();
        }
        let Some(dir) = self.browse.as_ref().map(|b| b.dir) else {
            return Vec::new();
        };
        let plain = !k.mods.ctrl && !k.mods.alt;
        match k.code {
            KeyCode::Char('+' | '=') if plain => {
                if let Some(b) = self.browse.as_mut() {
                    b.collapsed.remove(&dir);
                }
                if self.tree.is_door(dir) {
                    self.set_message("A mount point: L logs it as a drive of its own");
                } else if !self.tree.is_logged(dir) && !self.browse_log(dir) {
                    self.set_message("Cannot read this directory");
                }
                self.browse_show_cursor();
                return redraw();
            }
            KeyCode::Char('-' | '_') if plain => {
                if let Some(b) = self.browse.as_mut() {
                    b.collapsed.insert(dir);
                }
                self.browse_show_cursor();
                return redraw();
            }
            KeyCode::Char('*') if plain => {
                if let Some(b) = self.browse.as_mut() {
                    b.logged = 0;
                    b.pending = VecDeque::from([dir]);
                }
                self.set_message("Logging ... (Esc stops)");
                return redraw();
            }
            KeyCode::Char('l' | 'L') if plain => return self.browse_log_drive(dir),
            _ => {}
        }
        match self.browse_target(dir, k) {
            Some(d) => {
                if let Some(b) = self.browse.as_mut() {
                    b.dir = d;
                }
                self.browse_show_cursor();
                redraw()
            }
            None => beep(),
        }
    }

    /// Where a movement key leads from `dir` (as in the Directory Window);
    /// `None` for no movement.
    fn browse_target(&mut self, dir: DirId, k: Key) -> Option<DirId> {
        let (ctrl, shift) = (k.mods.ctrl, k.mods.shift);
        if k.mods.alt {
            return None;
        }
        if k.code == KeyCode::Backspace && !ctrl {
            if self.tree.parent(dir).is_none() {
                return self.tree.raise_drive(dir, false);
            }
            return self.tree.parent(dir);
        }
        if let KeyCode::Char(c @ ('<' | ',' | '>' | '.')) = k.code {
            let top = self.neighbour_drive(dir, matches!(c, '>' | '.'))?;
            let place = if self.tree.drive_of(self.pane.dir) == Some(top) {
                self.pane.dir
            } else {
                self.place_on(top)
            };
            if let Some(b) = self.browse.as_mut() {
                b.scroll = 0;
            }
            return Some(place);
        }
        let rows = self.browse_rows();
        let row = rows.iter().position(|&r| r == dir)?;
        let (page, top) = self
            .browse
            .as_ref()
            .map(|b| (b.page_rows.max(1), b.scroll))?;
        let last = rows.len() - 1;
        let siblings = || -> Vec<DirId> {
            match (self.tree.parent(dir), self.browse.as_deref()) {
                (Some(p), Some(b)) => self.browse_children(b, p),
                _ => vec![dir],
            }
        };
        let first_level = |mut d: DirId| {
            while let Some(p) = self.tree.parent(d) {
                if self.tree.parent(p).is_none() {
                    break;
                }
                d = p;
            }
            d
        };
        let target = match k.code {
            KeyCode::Up if !ctrl => rows[row.saturating_sub(1)],
            KeyCode::Down | KeyCode::Char(' ') if !ctrl => rows[(row + 1).min(last)],
            KeyCode::Home if !ctrl => rows[0],
            KeyCode::End if !ctrl => rows[last],
            KeyCode::Home => siblings()[0],
            KeyCode::End => *siblings().last()?,
            KeyCode::PgUp if !ctrl => {
                let t = if row > top {
                    top
                } else {
                    row.saturating_sub(page)
                };
                rows[t]
            }
            KeyCode::PgDn if !ctrl => {
                let bottom = (top + page - 1).min(last);
                let t = if row < bottom { bottom } else { row + page };
                rows[t.min(last)]
            }
            KeyCode::Left if !ctrl => {
                (self.tree.parent(dir)).filter(|&p| self.tree.parent(p).is_some())?
            }
            KeyCode::Right if !ctrl => {
                let next = *rows.get(row + 1)?;
                let same = self.tree.parent(dir).is_none() || first_level(next) == first_level(dir);
                same.then_some(next)?
            }
            KeyCode::Tab => {
                let s = siblings();
                let i = s.iter().position(|&d| d == dir)?;
                let j = if shift { i.checked_sub(1)? } else { i + 1 };
                *s.get(j)?
            }
            // Spell search jumps: Shift-letter and digits.
            KeyCode::Char(c) if !ctrl && (shift && c.is_alphabetic() || c.is_ascii_digit()) => {
                let want: String = c.to_lowercase().collect();
                (1..=rows.len())
                    .map(|off| rows[(row + off) % rows.len()])
                    .find(|&d| {
                        let name = self.tree.dir_name(d).to_string_lossy();
                        name.to_lowercase().starts_with(&want)
                    })?
            }
            _ => return None,
        };
        Some(target)
    }

    /// The path shown for the highlighted directory.
    pub fn browse_path(&self) -> Option<PathBuf> {
        self.browse.as_ref().map(|b| self.tree.path(b.dir))
    }
}
