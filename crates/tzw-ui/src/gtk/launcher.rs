// SPDX-License-Identifier: GPL-3.0-or-later

//! Open and Edit with the desktop's applications (GIO).

use std::path::{Path, PathBuf};

use gtk4::gio;
use gtk4::prelude::*;

use crate::launch::{LaunchError, Launcher};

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

    fn edit(&mut self, files: &[PathBuf]) -> Result<(), LaunchError> {
        let app = gio::AppInfo::default_for_type("text/plain", false)
            .ok_or(LaunchError::NoApplication)?;
        start(&app, files)
    }
}
