// SPDX-License-Identifier: GPL-3.0-or-later

//! What counts as a program: the magic numbers of executables, the programs that run the
//! file they are given, the programs that compare files and the content types of programs.

/// True if a file starting with `head` is a program Open runs: an ELF binary or a script
/// (`#!`).
#[cfg(not(target_os = "macos"))]
pub fn is_executable_magic(head: &[u8; 4]) -> bool {
    *head == *b"\x7fELF" || head.starts_with(b"#!")
}

/// True if a file starting with `head` is a program Open runs: a Mach-O
/// binary (32/64-bit, little/big-endian, Universal), or a script (`#!`).
#[cfg(target_os = "macos")]
pub fn is_executable_magic(head: &[u8; 4]) -> bool {
    matches!(
        head,
        b"\xfe\xed\xfa\xce"  // Mach-O 32-bit big-endian
        | b"\xce\xfa\xed\xfe"  // Mach-O 32-bit little-endian
        | b"\xfe\xed\xfa\xcf"  // Mach-O 64-bit big-endian
        | b"\xcf\xfa\xed\xfe"  // Mach-O 64-bit little-endian (ARM64/x86_64)
        | b"\xca\xfe\xba\xbe"  // Universal Binary (fat)
        | b"\xbe\xba\xfe\xca"  // Universal Binary (fat, reverse byte order)
    ) || head.starts_with(b"#!")
}

/// Programs that run the file they are given: interpreters, Wine, Java, .NET, shells, and
/// launchers that hand a file on (desktop entries included). A name also counts with a
/// version after it (`python3.12`, `wine64`, `wine-stable`, `php8.2`).
const RUNNERS: [&str; 40] = [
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
    "bottles-cli",
];

/// The runners, see [`RUNNERS`].
pub fn runner_names() -> &'static [&'static str] {
    &RUNNERS
}

/// Words in a Flatpak application id that mark one that runs programs.
const FLATPAK_RUNNERS: [&str; 5] = ["wine", "bottles", "java", "mono", "dotnet"];

/// The words of [`FLATPAK_RUNNERS`].
pub fn flatpak_runner_words() -> &'static [&'static str] {
    &FLATPAK_RUNNERS
}

/// Compare programs looked for when the config names none.
const COMPARE_PROGRAMS: [&str; 4] = ["meld", "kdiff3", "kompare", "diffuse"];

/// The compare programs, in the order they are tried.
pub fn compare_programs() -> &'static [&'static str] {
    &COMPARE_PROGRAMS
}

/// Content types whose application may start the file as a program: binaries and scripts
/// (`x-executable` and its subtypes), desktop entries, Windows programs (Wine), Java
/// archives, AppImages, scripts of other languages (MIME types on Linux).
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

/// The content types of [`PROGRAM_TYPES`].
pub fn program_types() -> &'static [&'static str] {
    &PROGRAM_TYPES
}

/// Wine registers one type per Windows extension under this prefix.
pub const WINE_TYPE_PREFIX: &str = "application/x-wine-extension-";
