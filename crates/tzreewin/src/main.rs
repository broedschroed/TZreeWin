// SPDX-License-Identifier: GPL-3.0-or-later

//! `tzreewin [--font "Name Size"] [DIR]`: opens the main window on DIR
//! (default: the current directory) and logs it in the background.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tzw_core::app::App;
use tzw_core::tree::Tree;
use tzw_ui::gtk::{run, RunConfig};

/// Parsed command line.
#[derive(Debug, PartialEq, Eq)]
enum Cli {
    Help,
    Version,
    Run { dir: PathBuf, font: Option<String> },
}

const USAGE: &str = "\
Usage: tzreewin [OPTIONS] [DIR]

Opens TZreeWin on DIR (default: the current directory).

Options:
  --font \"NAME SIZE\"  Monospace font, e.g. \"DejaVu Sans Mono 13\"
                     (default: $TZREEWIN_FONT, else \"Monospace 12\")
  -h, --help         Show this help
  -V, --version      Show the version
";

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Cli, String> {
    let mut dir: Option<PathBuf> = None;
    let mut font = None;
    let mut options_done = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let text = arg.to_str();
        if !options_done {
            match text {
                Some("--") => {
                    options_done = true;
                    continue;
                }
                Some("-h" | "--help") => return Ok(Cli::Help),
                Some("-V" | "--version") => return Ok(Cli::Version),
                Some("--font") => {
                    let value = args
                        .next()
                        .ok_or("--font needs a value, e.g. \"Monospace 12\"")?;
                    let value = value.into_string().map_err(|_| "--font: not valid UTF-8")?;
                    font = Some(value);
                    continue;
                }
                Some(t) if t.starts_with("--font=") => {
                    font = Some(t["--font=".len()..].to_string());
                    continue;
                }
                Some(t) if t.starts_with('-') && t.len() > 1 => {
                    return Err(format!("unknown option {t}"));
                }
                _ => {}
            }
        }
        if let Some(first) = &dir {
            return Err(format!(
                "only one directory allowed (got {} and {})",
                first.display(),
                Path::new(&arg).display()
            ));
        }
        dir = Some(PathBuf::from(arg));
    }
    Ok(Cli::Run {
        dir: dir.unwrap_or_else(|| PathBuf::from(".")),
        font,
    })
}

/// The canonical form of the start directory.
fn resolve_dir(dir: &Path) -> Result<PathBuf, String> {
    let canon = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if canon.is_dir() {
        Ok(canon)
    } else {
        Err(format!("{}: not a directory", dir.display()))
    }
}

/// A non-blank `--font`, else a non-blank `TZREEWIN_FONT`, else the
/// default.
fn choose_font(flag: Option<String>, env: Option<String>) -> String {
    let given = |f: &String| !f.trim().is_empty();
    flag.filter(given)
        .or(env.filter(given))
        .unwrap_or_else(|| tzw_ui::gtk::DEFAULT_FONT.to_string())
}

fn main() -> ExitCode {
    let (dir, font) = match parse_args(std::env::args_os().skip(1)) {
        Ok(Cli::Help) => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(Cli::Version) => {
            println!("tzreewin {}", tzw_core::version());
            return ExitCode::SUCCESS;
        }
        Ok(Cli::Run { dir, font }) => (dir, font),
        Err(e) => {
            eprintln!("tzreewin: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let dir = match resolve_dir(&dir) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("tzreewin: {e}");
            return ExitCode::from(2);
        }
    };
    let font = choose_font(font, std::env::var("TZREEWIN_FONT").ok());
    // The window opens at once with the unlogged root; the log runs in the
    // background (see tzw_ui::session).
    let app = App::new(Tree::new(dir));
    let config_dir = tzw_ui::history::config_dir(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    );
    let cfg = RunConfig {
        font,
        log_on_start: true,
        history_dir: config_dir.as_ref().map(|d| d.join("history")),
        settings_file: config_dir.as_ref().map(|d| d.join("settings")),
        colors_file: config_dir.as_ref().map(|d| d.join("colors")),
        config_file: config_dir.map(|d| d.join("config")),
        manual_file: tzw_ui::manual::cache_file(
            std::env::var_os("XDG_CACHE_HOME"),
            std::env::var_os("HOME"),
        ),
    };
    // Every panic is reported on stderr and in the crash log; the UI
    // thread catches its own panics and keeps running.
    tzw_ui::crash::install_panic_hook();
    let code = run(app, cfg);
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, String> {
        parse_args(args.iter().map(OsString::from))
    }

    fn run(dir: &str, font: Option<&str>) -> Cli {
        Cli::Run {
            dir: PathBuf::from(dir),
            font: font.map(String::from),
        }
    }

    #[test]
    fn no_arguments_opens_the_current_directory() {
        assert_eq!(parse(&[]), Ok(run(".", None)));
    }

    #[test]
    fn directory_and_font() {
        assert_eq!(parse(&["/tmp"]), Ok(run("/tmp", None)));
        assert_eq!(
            parse(&["--font", "DejaVu Sans Mono 14", "/tmp"]),
            Ok(run("/tmp", Some("DejaVu Sans Mono 14")))
        );
        assert_eq!(
            parse(&["/tmp", "--font=Mono 10"]),
            Ok(run("/tmp", Some("Mono 10")))
        );
        assert_eq!(parse(&["--", "--font"]), Ok(run("--font", None)));
    }

    #[test]
    fn help_and_version() {
        assert_eq!(parse(&["--help"]), Ok(Cli::Help));
        assert_eq!(parse(&["-h", "/tmp"]), Ok(Cli::Help));
        assert_eq!(parse(&["--version"]), Ok(Cli::Version));
        assert_eq!(parse(&["-V"]), Ok(Cli::Version));
    }

    #[test]
    fn errors() {
        assert!(parse(&["--font"]).unwrap_err().contains("--font"));
        assert!(parse(&["--bogus"]).unwrap_err().contains("--bogus"));
        assert!(parse(&["a", "b"]).unwrap_err().contains("b"));
    }

    #[test]
    fn start_directory_is_canonicalised_and_must_be_a_directory() {
        let tmp = std::env::temp_dir();
        let canon = std::fs::canonicalize(&tmp).unwrap();
        assert_eq!(resolve_dir(&tmp.join(".")), Ok(canon));
        let missing = tmp.join("tzreewin-surely-missing-dir");
        assert!(resolve_dir(&missing)
            .unwrap_err()
            .contains("tzreewin-surely-missing-dir"));
        let file = std::env::current_exe().unwrap();
        assert!(resolve_dir(&file).unwrap_err().contains("not a directory"));
    }

    #[test]
    fn font_flag_beats_environment_beats_default() {
        assert_eq!(choose_font(None, None), "Monospace 12");
        assert_eq!(choose_font(None, Some("Env 9".into())), "Env 9");
        assert_eq!(
            choose_font(Some("Flag 11".into()), Some("Env 9".into())),
            "Flag 11"
        );
        assert_eq!(choose_font(None, Some("  ".into())), "Monospace 12");
        // A blank --font= does not hide the environment.
        assert_eq!(choose_font(Some("".into()), Some("Env 9".into())), "Env 9");
        assert_eq!(choose_font(Some(" ".into()), None), "Monospace 12");
    }
}
