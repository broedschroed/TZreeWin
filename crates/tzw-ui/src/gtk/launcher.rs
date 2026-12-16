// SPDX-License-Identifier: GPL-3.0-or-later

//! Open and Edit with the desktop's applications (GIO).

use std::path::{Path, PathBuf};

use gtk4::prelude::*;
use gtk4::{gio, glib};

use crate::launch::{resolve_terminal, Config, LaunchError, Launcher};

pub(super) struct DesktopLauncher;

/// Content types whose application may start the file as a program: binaries
/// and scripts (`x-executable` and its subtypes), desktop entries, Windows
/// programs (Wine), Java archives, AppImages.
const PROGRAM_TYPES: [&str; 10] = [
    "application/x-executable",
    "application/x-desktop",
    "application/x-ms-dos-executable",
    "application/x-msdownload",
    "application/x-msi",
    "application/x-ms-shortcut",
    "application/x-bat",
    "application/x-java-archive",
    "application/x-java-jnlp-file",
    "application/vnd.appimage",
];

/// True if `content_type` is or derives from one of [`PROGRAM_TYPES`].
fn is_program_type(content_type: &str) -> bool {
    PROGRAM_TYPES
        .iter()
        .any(|t| gio::content_type_is_a(content_type, t))
}

/// The content type of `file` (following links).
fn content_type(file: &Path) -> Result<glib::GString, LaunchError> {
    let info = gio::File::for_path(file)
        .query_info(
            gio::FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE,
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .map_err(|e| LaunchError::Failed(e.to_string()))?;
    info.content_type()
        .ok_or_else(|| LaunchError::Failed("unknown content type".into()))
}

fn app_id(app: &gio::AppInfo) -> Option<String> {
    app.id().map(|id| id.to_string())
}

fn start(app: &gio::AppInfo, files: &[PathBuf]) -> Result<(), LaunchError> {
    let files: Vec<gio::File> = files.iter().map(gio::File::for_path).collect();
    app.launch(&files, None::<&gio::AppLaunchContext>)
        .map_err(|e| LaunchError::Failed(e.to_string()))
}

impl Launcher for DesktopLauncher {
    fn open(&mut self, file: &Path) -> Result<(), LaunchError> {
        let app = gio::AppInfo::default_for_type(&content_type(file)?, false)
            .ok_or(LaunchError::NoApplication)?;
        start(&app, &[file.to_path_buf()])
    }

    /// A program type whose application is not the text editor (a desktop
    /// entry or script the editor gets is only shown, not run).
    fn runs_when_opened(&mut self, file: &Path) -> bool {
        let Ok(t) = content_type(file) else {
            return false;
        };
        if !is_program_type(&t) {
            return false;
        }
        let Some(app) = gio::AppInfo::default_for_type(&t, false) else {
            return false;
        };
        let editor = gio::AppInfo::default_for_type("text/plain", false);
        let id = app_id(&app);
        id.is_none() || id != editor.as_ref().and_then(app_id)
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

#[cfg(test)]
mod tests {
    use super::is_program_type;

    #[test]
    fn program_types_include_scripts_and_desktop_entries() {
        for t in [
            "application/x-executable",
            "application/x-shellscript",
            "application/x-desktop",
            "application/x-ms-dos-executable",
        ] {
            assert!(is_program_type(t), "{t}");
        }
        for t in [
            "text/plain",
            "image/jpeg",
            "application/pdf",
            "inode/directory",
        ] {
            assert!(!is_program_type(t), "{t}");
        }
    }
}
