// SPDX-License-Identifier: GPL-3.0-or-later

//! Starting programs for Open, Edit and Compare. No shell is involved anywhere: file
//! names are passed on as they are, whatever characters they contain.

use crate::manual::Language;
use crate::platform;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use tzw_core::app::{LaunchKind, LaunchRequest};

/// Why the system could not handle a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    NoApplication,
    /// The desktop's application would run the file as a program; nothing
    /// was started ([`Launcher::open_document`]).
    WouldRun,
    Failed(String),
}

/// Why a console editor could not be shown in the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmbeddedError {
    /// This build has no embedded editor.
    Unsupported,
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
    /// Runs the console editor `argv` (program first, as an absolute path)
    /// inside the window, in `dir`; the window shows the editor until it
    /// ends. Without an embedded editor: [`EmbeddedError::Unsupported`].
    fn embedded(&mut self, argv: Vec<OsString>, dir: &Path) -> Result<(), EmbeddedError> {
        let _ = (argv, dir);
        Err(EmbeddedError::Unsupported)
    }
    /// The values of `$VISUAL` and `$EDITOR`.
    fn editor_env(&self) -> (Option<String>, Option<String>) {
        (std::env::var("VISUAL").ok(), std::env::var("EDITOR").ok())
    }
    /// The terminal program and its options: [`resolve_terminal`] with what
    /// this launcher knows of the desktop.
    fn terminal(&mut self, config: &Config) -> Option<Vec<String>> {
        resolve_terminal(config, std::env::var("TERMINAL").ok().as_deref(), None)
    }
    /// Where `name` is installed (searched in `PATH`).
    fn find_program(&self, name: &str) -> Option<PathBuf> {
        find_in_path(name)
    }
    /// The desktop entry id of the default application for PDF files
    /// (`xreader.desktop`); `None` if unknown.
    fn pdf_viewer(&mut self) -> Option<String> {
        None
    }
    /// [`Launcher::open`], unless the application it picks would run
    /// `file` as a program (a desktop entry given to a launcher, a Windows
    /// program to Wine, a script to its interpreter): then nothing starts
    /// and the answer is [`LaunchError::WouldRun`]. The application is
    /// chosen once, for the check and the start.
    fn open_document(&mut self, file: &Path) -> Result<(), LaunchError> {
        self.open(file)
    }
}

/// The program and arguments that open `file` at the named destination
/// `anchor`, for the PDF viewers known to take `--named-dest`; `None` for
/// any other viewer.
pub fn jump_args(
    viewer_id: &str,
    anchor: &str,
    file: &Path,
) -> Option<(&'static str, Vec<OsString>)> {
    let program = match viewer_id {
        "xreader.desktop" => "xreader",
        "org.gnome.Evince.desktop" | "evince.desktop" => "evince",
        _ => return None,
    };
    let mut dest = OsString::from("--named-dest=");
    dest.push(anchor);
    Some((program, vec![dest, file.as_os_str().to_owned()]))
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

/// The search path when `PATH` is unset or has no absolute entry.
pub const DEFAULT_PATH: &str = "/usr/local/bin:/usr/bin:/bin";

/// The shell for command lines (X, the terminal's waiting script).
const SH: &str = "/bin/sh";

/// The absolute entries of the search path `path`, in order; without any
/// (or unset), [`DEFAULT_PATH`]. Every started program gets this as its
/// `PATH`, so neither it nor what it starts finds programs through an
/// empty, `.` or relative entry in the folder it runs in.
/// An entry `~` or `~/...` is taken in the home directory (`HOME`).
pub fn clean_path(path: Option<&OsStr>) -> OsString {
    clean_path_in(path, std::env::var_os("HOME").as_deref())
}

/// [`clean_path`] with the home directory `home`; without an absolute one
/// `~` entries are dropped like other relative ones.
pub fn clean_path_in(path: Option<&OsStr>, home: Option<&OsStr>) -> OsString {
    let home = home.map(Path::new).filter(|h| h.is_absolute());
    let expand = |d: PathBuf| match (d.strip_prefix("~"), home) {
        (Ok(rest), Some(h)) if rest.as_os_str().is_empty() => h.to_path_buf(),
        (Ok(rest), Some(h)) => h.join(rest),
        _ => d,
    };
    let absolute: Vec<PathBuf> = path
        .map(|p| {
            std::env::split_paths(p)
                .map(expand)
                .filter(|d| d.is_absolute())
                .collect()
        })
        .unwrap_or_default();
    match std::env::join_paths(&absolute) {
        Ok(joined) if !absolute.is_empty() => joined,
        _ => DEFAULT_PATH.into(),
    }
}

/// [`clean_path`] of this process's `PATH`.
pub fn child_path() -> OsString {
    clean_path(std::env::var_os("PATH").as_deref())
}

/// Starts `program` in `dir` (found in this process's `PATH`, see
/// [`start`]) without waiting for it.
pub fn spawn(program: &OsStr, args: &[OsString], dir: &Path) -> io::Result<()> {
    let path = std::env::var_os("PATH");
    let mut child = start(program, args, dir, path.as_deref())?;
    // Collect the exit status so no zombie stays behind.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Starts `program` in `dir`, by the path [`resolve_program`] gives for it
/// with the search path `path`, and with `PATH` = [`clean_path`] of it;
/// its output goes nowhere.
pub fn start(
    program: &OsStr,
    args: &[OsString],
    dir: &Path,
    path: Option<&OsStr>,
) -> io::Result<Child> {
    let path = clean_path(path);
    Command::new(resolve_program(program, Some(&path))?)
        .env("PATH", &path)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

/// The absolute path to start `program` by. An absolute path is kept; a
/// bare name is looked for in the absolute entries of the search path
/// `path` only ([`find_in`]), so an empty, `.` or relative entry cannot
/// start a program from the folder it is started in; not found is
/// `NotFound`. A relative path with a `/` (`./x`, `bin/x`, `~/x`) is
/// refused (`InvalidInput`): it would be taken in that folder.
pub fn resolve_program(program: &OsStr, path: Option<&OsStr>) -> io::Result<PathBuf> {
    let as_path = Path::new(program);
    if as_path.is_absolute() {
        return Ok(as_path.to_path_buf());
    }
    if program.as_bytes().contains(&b'/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a relative path is not started; give the full path",
        ));
    }
    let not_found = || io::Error::from_raw_os_error(ENOENT);
    if program.is_empty() {
        return Err(not_found());
    }
    path.and_then(|p| find_in(p, program)).ok_or_else(not_found)
}

/// "No such file or directory".
const ENOENT: i32 = 2;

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
    /// The program for J and Ctrl-J; the two files are appended. `None` =
    /// look for one ([`resolve_compare`]).
    pub compare: Option<Vec<String>>,
    /// The program for Alt-J; `None` = `compare`.
    pub alt_compare: Option<Vec<String>>,
    /// The language of the manual (`manual = de` or `en`); `None` = by the
    /// locale ([`crate::manual::language`]).
    pub manual: Option<Language>,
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
                "compare" => config.compare = split_command(value),
                "alt_compare" => config.alt_compare = split_command(value),
                "manual" => config.manual = manual_language(value),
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

/// `de` or `en` (any case).
fn manual_language(value: &str) -> Option<Language> {
    match value.trim().to_ascii_lowercase().as_str() {
        "de" => Some(Language::German),
        "en" => Some(Language::English),
        _ => None,
    }
}

/// `yes`, `on`, `true` or `1` (any case).
fn is_yes(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "yes" | "on" | "true" | "1"
    )
}

/// What `editor` / `alt_editor` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorKind {
    /// The desktop's text editor (no setting).
    Desktop,
    /// A program started on its own.
    Command(Vec<String>),
    /// A console editor in the window: `internal` (`None`: look for one) or
    /// `internal:NAME [args]`.
    Internal(Option<Vec<String>>),
}

/// How the setting `command` (as [`Config`] holds it) is to be read.
pub fn editor_kind(command: Option<&[String]>) -> EditorKind {
    let Some(command) = command.filter(|c| !c.is_empty()) else {
        return EditorKind::Desktop;
    };
    if command[0] == "internal" && command.len() == 1 {
        return EditorKind::Internal(None);
    }
    if let Some(name) = command[0].strip_prefix("internal:") {
        let mut argv: Vec<String> = Vec::new();
        if !name.is_empty() {
            argv.push(name.to_string());
        }
        argv.extend(command[1..].iter().cloned());
        return EditorKind::Internal((!argv.is_empty()).then_some(argv));
    }
    EditorKind::Command(command.to_vec())
}

/// Console editors tried after `$VISUAL` and `$EDITOR`.
const CONSOLE_EDITORS: [&str; 3] = ["nano", "vim", "vi"];

/// The console editor command for `internal` (`spec` `None`: `$VISUAL`,
/// `$EDITOR`, nano, vim, vi, the first installed) or `internal:NAME`
/// (`spec` given). The program is replaced by its absolute path from
/// `find_program`; arguments are kept. `None` if nothing is found.
pub fn resolve_internal_editor(
    spec: Option<&[String]>,
    env_visual: Option<&str>,
    env_editor: Option<&str>,
    find_program: &dyn Fn(&str) -> Option<PathBuf>,
) -> Option<Vec<String>> {
    let locate = |mut argv: Vec<String>| -> Option<Vec<String>> {
        let program = argv.first()?.clone();
        argv[0] = if program.contains('/') {
            if !Path::new(&program).is_absolute() {
                return None;
            }
            program
        } else {
            find_program(&program)?.to_string_lossy().into_owned()
        };
        Some(argv)
    };
    if let Some(spec) = spec {
        return locate(spec.to_vec());
    }
    [env_visual, env_editor]
        .into_iter()
        .flatten()
        .filter_map(split_command)
        .chain(CONSOLE_EDITORS.iter().map(|n| vec![n.to_string()]))
        .find_map(locate)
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
        && platform::programs::is_executable_magic(&head)
}

/// True if `name` is `runner`, alone or followed by a version
/// (digit, `.` or `-`).
fn is_runner_name(name: &str, runner: &str) -> bool {
    name.strip_prefix(runner).is_some_and(|rest| {
        rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '-')
    })
}

/// True if the command line `argv` of a desktop application (its `Exec`)
/// runs the file it is given rather than showing it: its program is one of
/// [`platform::programs::runner_names`]. `env` is looked through to the program it starts; `flatpak
/// run` by its `--command`, else by its application id. Ordinary
/// applications, a Flatpak viewer among them, do not count.
pub fn command_runs_files(argv: &[String]) -> bool {
    let Some((program, rest)) = argv.split_first() else {
        return false;
    };
    let name = Path::new(program)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(program);
    match name {
        "env" => {
            let mut words = rest.iter();
            while let Some(w) = words.next() {
                match w.as_str() {
                    "-u" | "--unset" | "-C" | "--chdir" => {
                        words.next();
                    }
                    // -S splits a command line of its own: assume the worst.
                    "-S" | "--split-string" => return true,
                    w if w.starts_with('-') || w.contains('=') => {}
                    _ => {
                        let start = argv.len() - words.as_slice().len() - 1;
                        return command_runs_files(&argv[start..]);
                    }
                }
            }
            false
        }
        "flatpak" => {
            let Some(run) = rest.iter().position(|w| w == "run") else {
                return false;
            };
            let after = &rest[run + 1..];
            if let Some(command) = after.iter().find_map(|w| w.strip_prefix("--command=")) {
                return command_runs_files(&[command.to_string()]);
            }
            after
                .iter()
                .find(|w| !w.starts_with('-'))
                .is_some_and(|id| {
                    let id = id.to_ascii_lowercase();
                    platform::programs::flatpak_runner_words()
                        .iter()
                        .any(|r| id.contains(r))
                })
        }
        _ => platform::programs::runner_names()
            .iter()
            .any(|r| is_runner_name(name, r)),
    }
}

fn in_path(program: &str) -> bool {
    find_in_path(program).is_some()
}

/// The first executable `program` in the directories of [`child_path`].
fn find_in_path(program: &str) -> Option<PathBuf> {
    find_in(&child_path(), program)
}

/// The first executable `program` in the directories of the search path
/// `path`. Entries that are not absolute (empty, `.`, relative) are
/// skipped: they would find a program in the working directory.
pub fn find_in(path: &OsStr, program: impl AsRef<Path>) -> Option<PathBuf> {
    let program = program.as_ref();
    std::env::split_paths(path)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(program))
        .find(|p| {
            std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// What J starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Compare {
    /// This program and its options; the two files are appended.
    Program(Vec<String>),
    /// `diff -u` in a terminal that waits for Enter.
    DiffInTerminal,
}

/// The compare program: `alt_compare` (for Alt-J), `compare`, else the
/// first of [`platform::programs::compare_programs`] that `find` locates, else `diff` in the
/// terminal.
pub fn resolve_compare(
    config: &Config,
    alt: bool,
    find: &dyn Fn(&str) -> Option<PathBuf>,
) -> Compare {
    let configured = if alt {
        config.alt_compare.as_ref().or(config.compare.as_ref())
    } else {
        config.compare.as_ref()
    };
    if let Some(command) = configured {
        return Compare::Program(command.clone());
    }
    platform::programs::compare_programs()
        .iter()
        .find_map(|name| find(name))
        .map(|p| Compare::Program(vec![p.to_string_lossy().into_owned()]))
        .unwrap_or(Compare::DiffInTerminal)
}

/// The terminal to use: the config, `$TERMINAL`, the desktop's setting,
/// then the first of [`platform::terminal::terminal_candidates`] that is installed.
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
            platform::terminal::terminal_candidates()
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
    // The command line is its own `sh -c`.
    let run = command.map(|c| ("sh -c \"$1\"", vec![OsString::from(c)]));
    terminal_run_args(terminal, dir, run)
}

/// The terminal's arguments; `run`: a script for `sh -c` and its words.
fn terminal_run_args(
    terminal: &[String],
    dir: &Path,
    run: Option<(&str, Vec<OsString>)>,
) -> Vec<OsString> {
    // macOS: `open` launches Terminal.app. Without a command open the
    // directory directly; with a command write a .command file and open it.
    #[cfg(target_os = "macos")]
    if terminal
        .first()
        .and_then(|p| Path::new(p).file_name())
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        == "open"
    {
        if let Some((script, words)) = run {
            if let Some(path) = macos_command_file(dir, script, &words) {
                return vec![path.into()];
            }
        }
        // No command (or failed to write script): open Terminal.app at dir.
        return vec!["-a".into(), "Terminal".into(), dir.into()];
    }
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
    if let Some((script, words)) = run {
        args.extend(exec.iter().map(OsString::from));
        // A `sh` of its own waits after the command, whatever it is.
        let wait = format!(
            "{script}; s=$?; printf '\\n[exit status %s - press Enter to close] ' \"$s\"; read dummy"
        );
        args.extend([SH.into(), "-c".into(), wait.into(), "tzw".into()]);
        args.extend(words);
    }
    args
}

/// Quotes `s` for a POSIX shell single-quoted argument.
#[cfg(target_os = "macos")]
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Writes a macOS `.command` file (chmod +x) that runs `script $words` in
/// `dir` and waits for Enter; returns its path, or `None` on write error.
#[cfg(target_os = "macos")]
fn macos_command_file(dir: &Path, script: &str, words: &[OsString]) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let wait = "; s=$?; printf '\\n[exit status %s - press Enter to close] ' \"$s\"; read dummy";
    let combined = format!("{script}{wait}");
    let dir_q = sh_quote(&dir.to_string_lossy());
    let script_q = sh_quote(&combined);
    let words_q: String = words
        .iter()
        .map(|w| format!(" {}", sh_quote(&w.to_string_lossy())))
        .collect();
    let content = format!("#!/bin/sh\ncd {dir_q}\nsh -c {script_q} tzw{words_q}\n");
    let path = std::env::temp_dir().join("tzw-launch.command");
    std::fs::write(&path, content.as_bytes()).ok()?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).ok()?;
    Some(path)
}

/// [`terminal_args`] for a program and its arguments, each passed on as
/// it is (no shell reads them).
pub fn terminal_argv_args(terminal: &[String], dir: &Path, argv: Vec<OsString>) -> Vec<OsString> {
    terminal_run_args(terminal, dir, Some(("\"$@\"", argv)))
}

/// What is left to do after [`run`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Files to ask an "Open with" command for.
    pub no_application: Vec<PathBuf>,
    /// Programs Open runs only after the Run question.
    pub to_run: Vec<PathBuf>,
    pub message: Option<String>,
}

impl Outcome {
    /// What opening `file` came to.
    fn note(&mut self, file: &Path, result: Result<(), LaunchError>) {
        match result {
            Ok(()) => {}
            Err(LaunchError::NoApplication) => self.no_application.push(file.to_path_buf()),
            Err(LaunchError::WouldRun) => self.to_run.push(file.to_path_buf()),
            Err(LaunchError::Failed(e)) => {
                self.message = Some(format!("Cannot open {}: {e}", file.display()));
            }
        }
    }
}

fn dir_of(file: &Path) -> &Path {
    file.parent().unwrap_or(Path::new("/"))
}

/// `file` as an argument for a console editor: a relative name starting
/// with `-` or `+` (option, `+LINE`) gets a `./` prefix; others are kept.
pub fn editor_file_arg(file: &Path) -> OsString {
    let bytes = file.as_os_str().as_bytes();
    if !file.is_absolute() && matches!(bytes.first(), Some(b'-' | b'+')) {
        Path::new(".").join(file).into_os_string()
    } else {
        file.as_os_str().to_os_string()
    }
}

/// The message after a console editor in the window ended with exit status
/// `code` (none for 0).
pub fn editor_end_message(code: i32) -> Option<String> {
    (code != 0).then(|| format!("Editor ended with status {code}"))
}

/// E / Alt-E with a console editor in the window.
fn embedded_edit(
    launcher: &mut dyn Launcher,
    spec: Option<&[String]>,
    files: &[PathBuf],
) -> Option<String> {
    let (visual, editor) = launcher.editor_env();
    let found = resolve_internal_editor(spec, visual.as_deref(), editor.as_deref(), &|n| {
        launcher.find_program(n)
    });
    let Some(command) = found else {
        return Some("No console editor found; install nano or set editor = internal:NAME".into());
    };
    let dir = dir_of(files.first()?).to_path_buf();
    let mut argv: Vec<OsString> = command.iter().map(OsString::from).collect();
    argv.extend(files.iter().map(|f| editor_file_arg(f)));
    match launcher.embedded(argv, &dir) {
        Ok(()) => None,
        Err(EmbeddedError::Unsupported) => Some("This build has no embedded editor".into()),
        Err(EmbeddedError::Failed(e)) => Some(format!("Cannot start the editor: {e}")),
    }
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
        (SH.to_string(), vec!["-c".into(), command.into()])
    };
    launcher
        .spawn(OsStr::new(&program), &args, dir)
        .err()
        .map(|e| format!("Cannot start {program}: {e}"))
}

/// J, Ctrl-J, Alt-J: the compare program with the two files, else `diff -u`
/// in the terminal.
fn compare(
    launcher: &mut dyn Launcher,
    config: &Config,
    alt: bool,
    files: &[PathBuf],
) -> Option<String> {
    let chosen = resolve_compare(config, alt, &|name| launcher.find_program(name));
    match chosen {
        Compare::Program(command) => with_command(launcher, &command, files),
        Compare::DiffInTerminal => {
            let dir = dir_of(files.first()?);
            let Some(term) = launcher.terminal(config) else {
                return Some(
                    "No compare program or terminal; set \"compare = ...\" in ~/.config/tzreewin/config"
                        .into(),
                );
            };
            // By its path when known; else the terminal's clean PATH finds it.
            let diff = launcher
                .find_program("diff")
                .map_or_else(|| OsString::from("diff"), PathBuf::into_os_string);
            let mut argv: Vec<OsString> = vec![diff, "-u".into(), "--".into()];
            argv.extend(files.iter().map(|f| f.clone().into_os_string()));
            launcher
                .spawn(
                    OsStr::new(&term[0]),
                    &terminal_argv_args(&term, dir, argv),
                    dir,
                )
                .err()
                .map(|e| format!("Cannot start {}: {e}", term[0]))
        }
    }
}

pub fn run(launcher: &mut dyn Launcher, config: &Config, req: &LaunchRequest) -> Outcome {
    let mut outcome = Outcome::default();
    let files = &req.files;
    let editor = match req.kind {
        LaunchKind::Open => {
            for file in files {
                if is_program(file) {
                    outcome.to_run.push(file.clone());
                    continue;
                }
                let result = launcher.open_document(file);
                outcome.note(file, result);
            }
            return outcome;
        }
        LaunchKind::RunPrograms => {
            for file in files {
                let result = if is_program(file) {
                    launcher
                        .spawn(file.as_os_str(), &[], dir_of(file))
                        .map_err(|e| LaunchError::Failed(e.to_string()))
                } else {
                    launcher.open(file)
                };
                outcome.note(file, result);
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
        LaunchKind::Compare { alt } => {
            outcome.message = compare(launcher, config, alt, files);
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
    if editor.is_some_and(|c| c.len() > 1 && c[0] == "internal") {
        outcome.message = Some("Use editor = internal:NAME ARGS".into());
        return outcome;
    }
    match editor_kind(editor.map(Vec::as_slice)) {
        EditorKind::Internal(spec) => {
            outcome.message = embedded_edit(launcher, spec.as_deref(), files);
            return outcome;
        }
        EditorKind::Command(_) | EditorKind::Desktop => {}
    }
    outcome.message = match editor {
        Some(command) => with_command(launcher, command, files),
        None => launcher.edit(files).err().map(|e| match e {
            LaunchError::NoApplication | LaunchError::WouldRun => {
                "No text editor; set \"editor = ...\" in ~/.config/tzreewin/config".into()
            }
            LaunchError::Failed(e) => format!("Cannot start the editor: {e}"),
        }),
    };
    outcome
}
