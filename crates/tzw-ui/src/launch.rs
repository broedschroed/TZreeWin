// SPDX-License-Identifier: GPL-3.0-or-later

//! Starting programs for Open and Edit. No shell is involved anywhere: file
//! names are passed on as they are, whatever characters they contain.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tzw_core::app::{LaunchKind, LaunchRequest};

/// Why the system could not handle a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    NoApplication,
    Failed(String),
}

/// What actually starts programs (replaced in tests).
pub trait Launcher {
    /// Starts `program` in `dir` without waiting for it.
    fn spawn(&mut self, program: &OsStr, args: &[OsString], dir: &Path) -> io::Result<()> {
        spawn(program, args, dir)
    }
    /// Opens `file` with the application the desktop has for it.
    fn open(&mut self, file: &Path) -> Result<(), LaunchError>;
    /// Opens `files` in the desktop's text editor.
    fn edit(&mut self, files: &[PathBuf]) -> Result<(), LaunchError>;
    /// The terminal program and its options: [`resolve_terminal`] with what
    /// this launcher knows of the desktop.
    fn terminal(&mut self, config: &Config) -> Option<Vec<String>> {
        resolve_terminal(config, std::env::var("TERMINAL").ok().as_deref(), None)
    }
}

/// A launcher without a desktop: it only runs commands.
#[derive(Debug, Default)]
pub struct SystemLauncher;

impl Launcher for SystemLauncher {
    fn open(&mut self, _file: &Path) -> Result<(), LaunchError> {
        Err(LaunchError::NoApplication)
    }

    fn edit(&mut self, _files: &[PathBuf]) -> Result<(), LaunchError> {
        Err(LaunchError::NoApplication)
    }
}

pub fn spawn(program: &OsStr, args: &[OsString], dir: &Path) -> io::Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Collect the exit status so no zombie stays behind.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// The settings of `~/.config/tzreewin/config`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// Command of the editor; `None` = the desktop's text editor.
    pub editor: Option<Vec<String>>,
    /// Command of the alternate editor; `None` = the editor.
    pub alt_editor: Option<Vec<String>>,
    /// The terminal program and options; `None` = look for one.
    pub terminal: Option<Vec<String>>,
    /// Compare (C, Alt-C): a time difference of up to two seconds counts
    /// as none (`compare_ignore_2s = yes`).
    pub compare_ignore_2s: bool,
    /// Compare: a time difference of exactly one hour counts as none
    /// (`compare_ignore_1h = yes`).
    pub compare_ignore_1h: bool,
}

impl Config {
    /// Lines `key = command` (or `key = yes` / `no` for the switches);
    /// `#` starts a comment line, unknown keys are ignored.
    pub fn parse(text: &str) -> Config {
        let mut config = Config::default();
        for line in text.lines().map(str::trim) {
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key.trim() {
                "editor" => config.editor = split_command(value),
                "alt_editor" => config.alt_editor = split_command(value),
                "terminal" => config.terminal = split_command(value),
                "compare_ignore_2s" => config.compare_ignore_2s = is_yes(value),
                "compare_ignore_1h" => config.compare_ignore_1h = is_yes(value),
                _ => {}
            }
        }
        config
    }

    /// The settings in `path`; defaults if it cannot be read.
    pub fn load(path: &Path) -> Config {
        std::fs::read_to_string(path)
            .map(|t| Config::parse(&t))
            .unwrap_or_default()
    }
}

/// `yes`, `on`, `true` or `1` (any case).
fn is_yes(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "yes" | "on" | "true" | "1"
    )
}

/// Splits a command line into program and arguments at blanks; `'...'` and
/// `"..."` keep blanks. Nothing else is special. `None` if empty or a quote
/// stays open.
pub fn split_command(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    (quote.is_none() && !words.is_empty()).then_some(words)
}

/// True for a file Open runs: executable and either a binary or a script.
/// The bit alone is not enough (every file has it on a vfat stick).
fn is_program(path: &Path) -> bool {
    let executable =
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    let mut head = [0; 4];
    executable
        && File::open(path)
            .and_then(|mut f| f.read_exact(&mut head))
            .is_ok()
        && (head == *b"\x7fELF" || head.starts_with(b"#!"))
}

/// Terminals looked for when nothing else says which one to use.
const TERMINALS: [&str; 8] = [
    "x-terminal-emulator",
    "gnome-terminal",
    "konsole",
    "xfce4-terminal",
    "mate-terminal",
    "alacritty",
    "kitty",
    "xterm",
];

fn in_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|d| {
            std::fs::metadata(d.join(program))
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    })
}

/// The terminal to use: the config, `$TERMINAL`, the desktop's setting,
/// then the first of [`TERMINALS`] that is installed.
pub fn resolve_terminal(
    config: &Config,
    env: Option<&str>,
    desktop: Option<&str>,
) -> Option<Vec<String>> {
    config
        .terminal
        .clone()
        .or_else(|| env.and_then(split_command))
        .or_else(|| desktop.and_then(split_command))
        .or_else(|| {
            TERMINALS
                .iter()
                .find(|t| in_path(t))
                .map(|t| vec![t.to_string()])
        })
}

/// The arguments for `terminal` (program first) to open in `dir` and, if
/// given, run `command` and wait for Enter. Terminals differ in how they
/// take the directory and the command; the common ones are known, any other
/// is given `-e`.
pub fn terminal_args(terminal: &[String], dir: &Path, command: Option<&str>) -> Vec<OsString> {
    let name = terminal
        .first()
        .and_then(|p| Path::new(p).file_name())
        .and_then(OsStr::to_str)
        .unwrap_or_default();
    let dir_opt = |flag: &str, joined: bool| -> Vec<OsString> {
        if joined {
            let mut o = OsString::from(flag);
            o.push("=");
            o.push(dir);
            vec![o]
        } else {
            vec![flag.into(), dir.into()]
        }
    };
    let (dir_args, exec): (Vec<OsString>, &[&str]) = match name {
        "gnome-terminal" => (dir_opt("--working-directory", true), &["--"]),
        "mate-terminal" | "xfce4-terminal" => (dir_opt("--working-directory", true), &["-x"]),
        "tilix" => (dir_opt("--working-directory", true), &["-e"]),
        "konsole" => (dir_opt("--workdir", false), &["-e"]),
        "alacritty" => (dir_opt("--working-directory", false), &["-e"]),
        "kitty" => (dir_opt("--directory", false), &[]),
        "foot" => (dir_opt("--working-directory", true), &[]),
        _ => (Vec::new(), &["-e"]),
    };
    let mut args: Vec<OsString> = terminal.iter().skip(1).map(OsString::from).collect();
    args.extend(dir_args);
    if let Some(command) = command {
        args.extend(exec.iter().map(OsString::from));
        // The command is its own `sh -c`, so that whatever it is the
        // terminal waits afterwards.
        let wait = "sh -c \"$1\"; s=$?; printf '\\n[exit status %s - press Enter to close] ' \"$s\"; read dummy";
        args.extend(["sh", "-c", wait, "tzw", command].map(OsString::from));
    }
    args
}

/// What is left to do after [`run`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Files to ask an "Open with" command for.
    pub no_application: Vec<PathBuf>,
    pub message: Option<String>,
}

fn dir_of(file: &Path) -> &Path {
    file.parent().unwrap_or(Path::new("/"))
}

/// Runs `command` with `files` appended.
fn with_command(
    launcher: &mut dyn Launcher,
    command: &[String],
    files: &[PathBuf],
) -> Option<String> {
    let (program, rest) = command.split_first()?;
    let mut args: Vec<OsString> = rest.iter().map(OsString::from).collect();
    args.extend(files.iter().map(|f| f.clone().into_os_string()));
    let dir = dir_of(files.first()?);
    launcher
        .spawn(OsStr::new(program), &args, dir)
        .err()
        .map(|e| format!("Cannot start {program}: {e}"))
}

/// X, Alt-X and Terminal here.
fn run_line(
    launcher: &mut dyn Launcher,
    config: &Config,
    command: &str,
    dir: &Path,
    terminal: bool,
) -> Option<String> {
    let (program, args) = if terminal {
        let Some(term) = launcher.terminal(config) else {
            return Some("No terminal; set \"terminal = ...\" in ~/.config/tzreewin/config".into());
        };
        let run = (!command.is_empty()).then_some(command);
        (term[0].clone(), terminal_args(&term, dir, run))
    } else {
        ("sh".to_string(), vec!["-c".into(), command.into()])
    };
    launcher
        .spawn(OsStr::new(&program), &args, dir)
        .err()
        .map(|e| format!("Cannot start {program}: {e}"))
}

pub fn run(launcher: &mut dyn Launcher, config: &Config, req: &LaunchRequest) -> Outcome {
    let mut outcome = Outcome::default();
    let files = &req.files;
    let editor = match req.kind {
        LaunchKind::Open => {
            for file in files {
                let result = if is_program(file) {
                    launcher
                        .spawn(file.as_os_str(), &[], dir_of(file))
                        .map_err(|e| LaunchError::Failed(e.to_string()))
                } else {
                    launcher.open(file)
                };
                match result {
                    Ok(()) => {}
                    Err(LaunchError::NoApplication) => outcome.no_application.push(file.clone()),
                    Err(LaunchError::Failed(e)) => {
                        outcome.message = Some(format!("Cannot open {}: {e}", file.display()));
                    }
                }
            }
            return outcome;
        }
        LaunchKind::Run {
            ref command,
            ref dir,
            terminal,
        } => {
            outcome.message = run_line(launcher, config, command, dir, terminal);
            return outcome;
        }
        LaunchKind::With(ref line) => {
            outcome.message = match split_command(line) {
                Some(command) => with_command(launcher, &command, files),
                None => Some("Unbalanced quotes".into()),
            };
            return outcome;
        }
        LaunchKind::Edit => config.editor.as_ref(),
        LaunchKind::AltEdit => config.alt_editor.as_ref().or(config.editor.as_ref()),
    };
    outcome.message = match editor {
        Some(command) => with_command(launcher, command, files),
        None => launcher.edit(files).err().map(|e| match e {
            LaunchError::NoApplication => {
                "No text editor; set \"editor = ...\" in ~/.config/tzreewin/config".into()
            }
            LaunchError::Failed(e) => format!("Cannot start the editor: {e}"),
        }),
    };
    outcome
}
