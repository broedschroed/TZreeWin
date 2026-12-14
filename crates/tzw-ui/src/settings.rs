// SPDX-License-Identifier: GPL-3.0-or-later

//! What the program remembers between runs besides the histories, in
//! `$XDG_CONFIG_HOME/tzreewin/settings` (the user's own `config` file is
//! never written): lines `key = value`.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

use tzw_core::view::EXT_DEFAULT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Files and directories whose names start with `.` are listed.
    pub show_hidden: bool,
    /// File filters tell capital and small letters apart.
    pub filter_case: bool,
    /// Width of the extension column (see [`tzw_core::app::App::ext_width`]).
    pub ext_width: usize,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            show_hidden: true,
            filter_case: false,
            ext_width: EXT_DEFAULT,
        }
    }
}

impl Settings {
    /// The settings in `path`; the defaults for what is missing there.
    pub fn load(path: &Path) -> Settings {
        let mut s = Settings::default();
        let text = fs::read_to_string(path).unwrap_or_default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            match key.trim() {
                "show_hidden" => s.show_hidden = value.trim() != "false",
                "filter_case" => s.filter_case = value.trim() == "true",
                "ext_width" => s.ext_width = value.trim().parse().unwrap_or(EXT_DEFAULT),
                _ => {}
            }
        }
        s
    }

    /// Replaces the file in one step (mode 0600).
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(format!(".tmp{}", std::process::id()));
        let tmp = Path::new(&tmp);
        // A leftover of an earlier crash with the same process id.
        let _ = fs::remove_file(tmp);
        let written = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(tmp)
            .and_then(|mut f| {
                writeln!(f, "show_hidden = {}", self.show_hidden)?;
                writeln!(f, "filter_case = {}", self.filter_case)?;
                writeln!(f, "ext_width = {}", self.ext_width)
            })
            .and_then(|()| fs::rename(tmp, path));
        if written.is_err() {
            let _ = fs::remove_file(tmp);
        }
        written
    }
}
