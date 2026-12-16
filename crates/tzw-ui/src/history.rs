// SPDX-License-Identifier: GPL-3.0-or-later

//! The input histories on disk (manual 3.6): one file per list in
//! `$XDG_CONFIG_HOME/tzreewin/history/` (default `~/.config/...`).
//!
//! A list is written whenever it changes, so nothing is lost if the program
//! does not end normally. With several instances running, the one that
//! changed a list last wins.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;

use tzw_core::app::Histories;
use tzw_core::input::History;

/// The history directory from the values of `XDG_CONFIG_HOME` and `HOME`
/// (relative or empty values are ignored, XDG base directory rules).
pub fn history_dir(xdg_config_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    Some(config_dir(xdg_config_home, home)?.join("history"))
}

/// The configuration directory, `.../tzreewin` (same rules).
pub fn config_dir(xdg_config_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |v: Option<OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    let base = absolute(xdg_config_home).or_else(|| Some(absolute(home)?.join(".config")))?;
    Some(base.join("tzreewin"))
}

const NAMES: [&str; 13] = [
    "filter",
    "treespec",
    "spell",
    "dest",
    "rename",
    "search",
    "edit",
    "openwith",
    "attributes",
    "log",
    "newdate",
    "compare",
    "comparefiles",
];

fn lists(h: &Histories) -> [&History; 13] {
    [
        &h.filter,
        &h.treespec,
        &h.spell,
        &h.dest,
        &h.rename,
        &h.view_search,
        &h.edit,
        &h.open_with,
        &h.attributes,
        &h.log,
        &h.newdate,
        &h.compare,
        &h.compare_files,
    ]
}

/// What belongs in the file. A text with U+FFFD stands for a name that is
/// not UTF-8; after a restart it would mean another file.
fn storable(h: &History) -> History {
    let mut h = h.clone();
    let lossy: Vec<String> = (h.entries().iter())
        .filter(|e| e.contains('\u{fffd}'))
        .cloned()
        .collect();
    for e in &lossy {
        h.remove(e);
    }
    h.end_browse();
    h
}

/// The history files and what they hold.
#[derive(Debug)]
pub struct HistoryStore {
    dir: PathBuf,
    saved: [History; 13],
}

impl HistoryStore {
    /// Reads the histories in `dir`; missing files give empty lists.
    pub fn load(dir: PathBuf) -> (HistoryStore, Histories) {
        let [filter, treespec, spell, dest, rename, view_search, edit, open_with, attributes, log, newdate, compare, compare_files] =
            NAMES.map(|n| History::load(&dir.join(n)));
        let h = Histories {
            filter,
            treespec,
            spell,
            dest,
            rename,
            view_search,
            edit,
            open_with,
            attributes,
            log,
            newdate,
            compare,
            compare_files,
        };
        let saved = lists(&h).map(storable);
        (HistoryStore { dir, saved }, h)
    }

    /// Writes the lists that changed since the last call. A list that could
    /// not be written is tried again when it next changes.
    pub fn save_changed(&mut self, h: &Histories) -> io::Result<()> {
        let mut result = Ok(());
        for (i, list) in lists(h).into_iter().enumerate() {
            let now = storable(list);
            if now == self.saved[i] {
                continue;
            }
            result = result.and(now.save(&self.dir.join(NAMES[i])));
            self.saved[i] = now;
        }
        result
    }
}
