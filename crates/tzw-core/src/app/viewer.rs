// SPDX-License-Identifier: GPL-3.0-or-later

//! The internal viewer as a window of the App (manual 3.8): V in a File
//! Window yields [`Effect::OpenViewer`]; the front end calls
//! [`App::open_viewer`], and until Esc or Q every key goes to the
//! [`Viewer`]. The pane (its file window, highlight, prompt-free state)
//! stays as it was underneath, so leaving the viewer returns to it.
//!
//! Busy rules (ruling): the viewer only reads the viewed file, never the
//! tree; the hex editor writes to the viewed file in place (bytes only,
//! the size stays) and then has the App read its entry again. It can be open while a log runs (the log installs its result in
//! the tree underneath as usual). It cannot be opened while a file
//! operation runs, since the App refuses every key but Quit then; and no
//! operation can be started from inside the viewer.

use std::path::Path;
use std::time::Duration;

use super::{redraw, App, Effect};
use crate::keys::Key;
use crate::viewer::{Outcome, SearchKind, SearchSpec, Viewer};

/// Time spent on pending viewer work (search, goto line, Line mode
/// line number) per timer tick.
const VIEWER_TICK_TIME: Duration = Duration::from_millis(8);

impl App {
    /// Opens the viewer on `path`. On failure the window stays and the
    /// message line says why.
    pub fn open_viewer(&mut self, path: &Path) -> Vec<Effect> {
        if self.is_busy() {
            self.set_message("File operation in progress (Esc aborts)");
            return vec![Effect::Beep, Effect::Redraw];
        }
        // Manual 3.8.7: an archive is shown as its list output.
        let listing = App::archive_listing(path);
        let target = listing.as_ref().map_or(path, |l| l.file.as_path());
        match Viewer::open(target) {
            Ok(mut v) => {
                if listing.is_some() {
                    v.set_shown_path(path.to_path_buf());
                }
                self.listing = listing;
                if let Some(st) = self.viewer_search.clone() {
                    v.set_search_state(st);
                }
                self.viewer = Some(Box::new(v));
                redraw()
            }
            Err(e) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                self.set_message(format!("Cannot view {}: {e}", display(name)));
                vec![Effect::Beep, Effect::Redraw]
            }
        }
    }

    /// Makes `spec` the search string of the next viewer, as if it had
    /// been entered there.
    pub(super) fn set_viewer_search(&mut self, spec: &SearchSpec) {
        let st = self.viewer_search.get_or_insert_with(Default::default);
        if st.spec.as_ref() != Some(spec) {
            st.previous = st.spec.replace(spec.clone());
        }
        st.kind = spec.kind;
        st.case_insensitive = spec.case_insensitive;
        // A text string carries its character set; keep the one before it
        // readable too.
        if spec.kind == SearchKind::Text && st.charset != spec.charset {
            st.charset = spec.charset;
            st.previous = st.previous.take().and_then(|p| {
                SearchSpec::parse_in(&p.text, p.kind, p.case_insensitive, spec.charset).ok()
            });
        }
        st.hit = None;
        st.forward = true;
    }

    /// The open viewer.
    pub fn viewer(&self) -> Option<&Viewer> {
        self.viewer.as_deref()
    }

    pub fn viewer_mut(&mut self) -> Option<&mut Viewer> {
        self.viewer.as_deref_mut()
    }

    /// Leaves the viewer (keeping its search strings for the next one).
    pub fn close_viewer(&mut self) {
        if let Some(mut v) = self.viewer.take() {
            v.stop();
            self.viewer_search = Some(v.search_state().clone());
        }
        self.listing = None;
        // The private copy of an archive member goes with its viewer.
        self.viewed_copy = None;
    }

    pub(super) fn viewer_key(&mut self, k: Key) -> Vec<Effect> {
        if let Some(fx) = self.listing_key(k) {
            return fx;
        }
        let Some(v) = self.viewer.as_deref_mut() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let outcomes = v.handle_key(k, &mut self.histories.view_search);
        if outcomes.contains(&Outcome::Written) {
            // The viewed name and, behind a link, the file written to.
            let path = v.path().to_path_buf();
            let mut paths = vec![path.clone()];
            if let Ok(real) = std::fs::canonicalize(&path) {
                if real != path {
                    paths.push(real);
                }
            }
            self.refresh_paths(&paths);
        }
        for o in outcomes {
            match o {
                Outcome::Redraw => out.push(Effect::Redraw),
                Outcome::Written => {}
                Outcome::Beep => out.push(Effect::Beep),
                Outcome::Close => {
                    self.close_viewer();
                    out.push(Effect::Redraw);
                    break;
                }
                Outcome::Copy { text, append } => {
                    let mut line = text;
                    line.push('\n');
                    if append {
                        self.clipboard.push_str(&line);
                    } else {
                        self.clipboard = line;
                    }
                    out.push(Effect::Clipboard(self.clipboard.clone()));
                }
            }
        }
        out
    }

    /// Continues pending viewer work (a search, a goto line, the line
    /// number in Line mode) for at most 8 ms; true if the display
    /// changed. Call from the UI timer.
    pub fn viewer_tick(&mut self) -> bool {
        match self.viewer.as_deref_mut() {
            Some(v) => v.tick(VIEWER_TICK_TIME),
            None => false,
        }
    }
}

/// Lossy file name for a message (invalid UTF-8 as U+FFFD, controls `?`).
fn display(name: &std::ffi::OsStr) -> String {
    name.to_string_lossy()
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}
