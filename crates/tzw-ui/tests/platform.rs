// SPDX-License-Identifier: GPL-3.0-or-later

//! The Linux variants of `tzw_ui::platform`: directories, language, program recognition and the
//! lists of programs and terminals.

use std::ffi::OsString;
use std::path::PathBuf;

use tzw_ui::manual::{language_of, Language};
use tzw_ui::platform::{dirs, locale, programs, terminal};

fn os(s: &str) -> Option<OsString> {
    Some(OsString::from(s))
}

fn want(s: &str) -> Option<PathBuf> {
    Some(PathBuf::from(s))
}

#[test]
fn directories_follow_the_xdg_rules_with_the_home_fallbacks() {
    assert_eq!(dirs::config_dir(os("/c"), os("/h")), want("/c/tzreewin"));
    assert_eq!(dirs::cache_dir(os("/c"), os("/h")), want("/c/tzreewin"));
    assert_eq!(dirs::state_dir(os("/c"), os("/h")), want("/c/tzreewin"));
    // The fallbacks differ per kind.
    assert_eq!(
        dirs::config_dir(None, os("/h")),
        want("/h/.config/tzreewin")
    );
    assert_eq!(dirs::cache_dir(None, os("/h")), want("/h/.cache/tzreewin"));
    assert_eq!(
        dirs::state_dir(None, os("/h")),
        want("/h/.local/state/tzreewin")
    );
}

#[test]
fn relative_or_empty_values_fall_back_and_without_a_base_there_is_none() {
    for bad in ["", "rel", "./x"] {
        assert_eq!(
            dirs::config_dir(os(bad), os("/h")),
            want("/h/.config/tzreewin"),
            "{bad:?}"
        );
        assert_eq!(
            dirs::cache_dir(os(bad), os("/h")),
            want("/h/.cache/tzreewin")
        );
        assert_eq!(
            dirs::state_dir(os(bad), os("/h")),
            want("/h/.local/state/tzreewin")
        );
    }
    // A relative HOME is no base either.
    assert_eq!(dirs::config_dir(None, os("home")), None);
    assert_eq!(dirs::cache_dir(os("rel"), os("")), None);
    assert_eq!(dirs::state_dir(None, None), None);
}

#[test]
fn language_is_the_first_non_empty_of_the_three_variables() {
    let of = |a, b, c| locale::system_language_of(a, b, c);
    assert_eq!(of(os("de_DE"), os("en_US"), os("fr")), os("de_DE"));
    assert_eq!(of(os(""), os("en_US"), os("de")), os("en_US"));
    assert_eq!(of(None, os(""), os("de_AT")), os("de_AT"));
    assert_eq!(of(os(""), None, os("")), None);
    assert_eq!(of(None, None, None), None);
}

#[test]
fn the_manual_language_comes_from_config_then_system_language() {
    assert_eq!(
        language_of(None, os("de_DE.UTF-8")),
        Language::German,
        "de..."
    );
    assert_eq!(language_of(None, os("en_US.UTF-8")), Language::English);
    assert_eq!(language_of(None, os("C")), Language::English);
    assert_eq!(language_of(None, None), Language::English);
    assert_eq!(
        language_of(Some(Language::English), os("de_DE")),
        Language::English
    );
    assert_eq!(language_of(Some(Language::German), None), Language::German);
}

#[test]
fn the_system_language_reads_the_environment() {
    // Whatever the environment says, it is the choice of its three variables.
    let env = std::env::var_os;
    assert_eq!(
        locale::system_language(),
        locale::system_language_of(env("LC_ALL"), env("LC_MESSAGES"), env("LANG"))
    );
}

#[cfg(not(target_os = "macos"))]
#[test]
fn elf_and_shebang_are_programs_and_nothing_else_is() {
    assert!(programs::is_executable_magic(b"\x7fELF"));
    assert!(programs::is_executable_magic(b"#!/b"));
    assert!(programs::is_executable_magic(b"#!\0\0"));
    assert!(programs::is_executable_magic(b"#!pe"));
    for head in [
        b"\x7fELG",
        b"\x7fEL\0",
        b"ELF\x7f",
        b"# !/",
        b"!#/b",
        b"\0\0\0\0",
        b"MZ\x90\0",
        // Mach-O belongs to the macOS variant.
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
        b"\xfe\xed\xfa\xcf",
        b"PK\x03\x04",
    ] {
        assert!(!programs::is_executable_magic(head), "{head:?}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn macho_and_shebang_are_programs_and_nothing_else_is() {
    // All six Mach-O variants are recognised.
    for head in [
        b"\xfe\xed\xfa\xce",
        b"\xce\xfa\xed\xfe",
        b"\xfe\xed\xfa\xcf",
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
        b"\xbe\xba\xfe\xca",
    ] {
        assert!(programs::is_executable_magic(head), "{head:?}");
    }
    // Shebangs work too.
    assert!(programs::is_executable_magic(b"#!/b"));
    assert!(programs::is_executable_magic(b"#!\0\0"));
    assert!(programs::is_executable_magic(b"#!pe"));
    // Non-executables are not recognised.
    for head in [
        b"\x7fELF",  // ELF belongs to the Linux variant.
        b"\x7fELG",
        b"ELF\x7f",
        b"# !/",
        b"!#/b",
        b"\0\0\0\0",
        b"MZ\x90\0",
        b"PK\x03\x04",
    ] {
        assert!(!programs::is_executable_magic(head), "{head:?}");
    }
}

#[test]
fn the_lists_hold_what_the_launcher_relies_on() {
    let runners = programs::runner_names();
    assert_eq!(runners.len(), 40);
    for r in [
        "wine",
        "python",
        "sh",
        "bash",
        "gio",
        "xdg-open",
        "gtk-launch",
    ] {
        assert!(runners.contains(&r), "{r}");
    }
    assert_eq!(
        programs::flatpak_runner_words(),
        ["wine", "bottles", "java", "mono", "dotnet"]
    );
    assert_eq!(
        programs::compare_programs(),
        ["meld", "kdiff3", "kompare", "diffuse"]
    );
    let types = programs::program_types();
    assert_eq!(types.len(), 14);
    assert!(types.contains(&"application/x-executable"));
    assert!(types.contains(&"application/x-desktop"));
    assert_eq!(programs::WINE_TYPE_PREFIX, "application/x-wine-extension-");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn terminals_are_tried_in_the_fixed_order_ending_with_xterm() {
    let t = terminal::terminal_candidates();
    assert_eq!(t.len(), 8);
    assert_eq!(t[0], "x-terminal-emulator");
    assert_eq!(t[1], "gnome-terminal");
    assert_eq!(t[7], "xterm");
}

#[cfg(target_os = "macos")]
#[test]
fn terminal_candidate_is_open_on_macos() {
    let t = terminal::terminal_candidates();
    assert_eq!(t, ["open"]);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn the_lists_are_pinned_in_full_and_in_order() {
    assert_eq!(
        terminal::terminal_candidates(),
        [
            "x-terminal-emulator",
            "gnome-terminal",
            "konsole",
            "xfce4-terminal",
            "mate-terminal",
            "alacritty",
            "kitty",
            "xterm"
        ]
    );
    assert_eq!(
        programs::runner_names(),
        [
            "wine",
            "wine64",
            "wineconsole",
            "java",
            "javaw",
            "javaws",
            "mono",
            "dotnet",
            "python",
            "pypy",
            "perl",
            "ruby",
            "node",
            "nodejs",
            "deno",
            "bun",
            "php",
            "pwsh",
            "powershell",
            "lua",
            "tclsh",
            "wish",
            "sh",
            "bash",
            "dash",
            "zsh",
            "ksh",
            "mksh",
            "fish",
            "csh",
            "tcsh",
            "gio",
            "xdg-open",
            "gtk-launch",
            "dex",
            "exo-open",
            "kioclient",
            "kde-open",
            "appimage-run",
            "bottles-cli"
        ]
    );
    assert_eq!(
        programs::program_types(),
        [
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
            "text/tcl"
        ]
    );
}

#[test]
fn the_environment_variants_read_their_own_variables() {
    let env = std::env::var_os;
    assert_eq!(
        dirs::config_dir_from_env(),
        dirs::config_dir(env("XDG_CONFIG_HOME"), env("HOME"))
    );
    assert_eq!(
        dirs::cache_dir_from_env(),
        dirs::cache_dir(env("XDG_CACHE_HOME"), env("HOME"))
    );
    assert_eq!(
        dirs::state_dir_from_env(),
        dirs::state_dir(env("XDG_STATE_HOME"), env("HOME"))
    );
}

/// The `*_from_env` functions read distinct variables: run them in a child with known
/// values (the test harness shares one environment, so the child is a separate process).
#[test]
fn the_environment_variants_use_distinct_variables_in_a_child() {
    if std::env::var_os("TZW_PLATFORM_CHILD").is_some() {
        assert_eq!(dirs::config_dir_from_env(), want("/xc/tzreewin"));
        assert_eq!(dirs::cache_dir_from_env(), want("/xk/tzreewin"));
        assert_eq!(dirs::state_dir_from_env(), want("/xs/tzreewin"));
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let out = std::process::Command::new(exe)
        .args([
            "--exact",
            "the_environment_variants_use_distinct_variables_in_a_child",
            "--nocapture",
        ])
        .env("TZW_PLATFORM_CHILD", "1")
        .env("XDG_CONFIG_HOME", "/xc")
        .env("XDG_CACHE_HOME", "/xk")
        .env("XDG_STATE_HOME", "/xs")
        .env("HOME", "/h")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn only_a_language_starting_with_de_is_german() {
    for (l, want) in [
        ("da_DK.UTF-8", Language::English),
        ("d", Language::English),
        ("de", Language::German),
        ("de_CH", Language::German),
        ("nl_NL", Language::English),
    ] {
        assert_eq!(language_of(None, os(l)), want, "{l}");
    }
}
