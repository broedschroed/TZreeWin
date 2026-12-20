// SPDX-License-Identifier: GPL-3.0-or-later

//! Open and Edit with the desktop's applications (GIO); a console editor
//! inside the window with the feature `embedded-editor` ([`super::editor`]).

use std::path::{Path, PathBuf};

use gtk4::prelude::*;
use gtk4::{gio, glib};

use super::EditorHost;
#[cfg(feature = "embedded-editor")]
use crate::launch::EmbeddedError;
use crate::launch::{
    child_path, command_runs_files, resolve_terminal, split_command, Config, LaunchError, Launcher,
};

pub(super) struct DesktopLauncher {
    #[cfg(feature = "embedded-editor")]
    editor: EditorHost,
}

impl DesktopLauncher {
    /// A launcher whose console editor runs on the editor page of `editor`.
    pub fn new(editor: &EditorHost) -> DesktopLauncher {
        #[cfg(not(feature = "embedded-editor"))]
        let _ = editor;
        DesktopLauncher {
            #[cfg(feature = "embedded-editor")]
            editor: editor.clone(),
        }
    }
}

/// Content types whose application may start the file as a program: binaries
/// and scripts (`x-executable` and its subtypes), desktop entries, Windows
/// programs (Wine), Java archives, AppImages, scripts of other languages.
const PROGRAM_TYPES: [&str; 14] = [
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
    "text/vbscript",
    "application/x-powershell",
    "application/x-php",
    "text/tcl",
];

/// Wine registers one type per Windows extension under this prefix.
const WINE_TYPE_PREFIX: &str = "application/x-wine-extension-";

/// True if `content_type` is or derives from one of [`PROGRAM_TYPES`].
fn is_program_type(content_type: &str) -> bool {
    content_type.starts_with(WINE_TYPE_PREFIX)
        || PROGRAM_TYPES
            .iter()
            .any(|t| gio::content_type_is_a(content_type, t))
}

/// The command line of `app` (its `Exec`), split into words.
fn command_of(app: &gio::AppInfo) -> Vec<String> {
    app.commandline()
        .and_then(|c| split_command(&c.to_string_lossy()))
        .unwrap_or_else(|| vec![app.executable().to_string_lossy().into_owned()])
}

/// True if `app` would run a file of `content_type` instead of showing it:
/// its program runs files ([`command_runs_files`]), or the type is a
/// program type and the application is not the text editor (a desktop
/// entry or script the editor gets is only shown).
fn runs_file(app: &gio::AppInfo, content_type: &str) -> bool {
    if command_runs_files(&command_of(app)) {
        return true;
    }
    if !is_program_type(content_type) {
        return false;
    }
    let editor = gio::AppInfo::default_for_type("text/plain", false);
    let id = app_id(app);
    id.is_none() || id != editor.as_ref().and_then(app_id)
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

/// Starts `app` with `files`; it gets the clean `PATH` ([`child_path`]) as
/// programs started directly do (set for the child only, not for this
/// process).
fn start(app: &gio::AppInfo, files: &[PathBuf]) -> Result<(), LaunchError> {
    let files: Vec<gio::File> = files.iter().map(gio::File::for_path).collect();
    let context = gio::AppLaunchContext::new();
    context.setenv("PATH", child_path());
    app.launch(&files, Some(&context))
        .map_err(|e| LaunchError::Failed(e.to_string()))
}

impl Launcher for DesktopLauncher {
    fn open(&mut self, file: &Path) -> Result<(), LaunchError> {
        let app = gio::AppInfo::default_for_type(&content_type(file)?, false)
            .ok_or(LaunchError::NoApplication)?;
        start(&app, &[file.to_path_buf()])
    }

    /// One look at the type and the application, then that application
    /// starts (or the answer is `WouldRun`).
    fn open_document(&mut self, file: &Path) -> Result<(), LaunchError> {
        let t = content_type(file)?;
        let app = gio::AppInfo::default_for_type(&t, false).ok_or(LaunchError::NoApplication)?;
        if runs_file(&app, &t) {
            return Err(LaunchError::WouldRun);
        }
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

    #[cfg(feature = "embedded-editor")]
    fn embedded(&mut self, argv: Vec<std::ffi::OsString>, dir: &Path) -> Result<(), EmbeddedError> {
        self.editor.start(argv, dir)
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
            "application/x-wine-extension-vbs",
            "text/vbscript",
            "application/x-powershell",
            "application/x-php",
            "text/tcl",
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
