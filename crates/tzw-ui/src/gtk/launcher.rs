// SPDX-License-Identifier: GPL-3.0-or-later

//! Open and Edit with the desktop's applications (GIO).

use std::path::{Path, PathBuf};

use gtk4::gio;
use gtk4::prelude::*;

use crate::launch::{resolve_terminal, Config, LaunchError, Launcher};

pub(super) struct DesktopLauncher;

fn start(app: &gio::AppInfo, files: &[PathBuf]) -> Result<(), LaunchError> {
    let files: Vec<gio::File> = files.iter().map(gio::File::for_path).collect();
    app.launch(&files, None::<&gio::AppLaunchContext>)
        .map_err(|e| LaunchError::Failed(e.to_string()))
}

impl Launcher for DesktopLauncher {
    fn open(&mut self, file: &Path) -> Result<(), LaunchError> {
        let info = gio::File::for_path(file)
            .query_info(
                gio::FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE,
                gio::FileQueryInfoFlags::NONE,
                gio::Cancellable::NONE,
            )
            .map_err(|e| LaunchError::Failed(e.to_string()))?;
        let app = info
            .content_type()
            .and_then(|t| gio::AppInfo::default_for_type(&t, false))
            .ok_or(LaunchError::NoApplication)?;
        start(&app, &[file.to_path_buf()])
    }

    fn terminal(&mut self, config: &Config) -> Option<Vec<String>> {
        // The terminal chosen in the desktop's settings (Cinnamon, GNOME).
        let desktop = [
            "org.cinnamon.desktop.default-applications.terminal",
            "org.gnome.desktop.default-applications.terminal",
        ]
        .into_iter()
        .find_map(|schema| {
            let source = gio::SettingsSchemaSource::default()?;
            source.lookup(schema, true)?;
            Some(gio::Settings::new(schema).string("exec").to_string())
        });
        resolve_terminal(
            config,
            std::env::var("TERMINAL").ok().as_deref(),
            desktop.as_deref(),
        )
    }

    fn pdf_viewer(&mut self) -> Option<String> {
        gio::AppInfo::default_for_type("application/pdf", false)
            .and_then(|app| app.id())
            .map(|id| id.to_string())
    }

    fn edit(&mut self, files: &[PathBuf]) -> Result<(), LaunchError> {
        let app = gio::AppInfo::default_for_type("text/plain", false)
            .ok_or(LaunchError::NoApplication)?;
        start(&app, files)
    }
}
