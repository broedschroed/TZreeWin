# TZreeWin

Deutsche Fassung: [README.de.md](README.de.md)

TZreeWin is a free, keyboard-driven file manager for Linux and macOS with a directory
tree and split screen, written in Rust with GTK 4. It is an independent
reimplementation of the Windows file manager ZTreeWin and is neither supported
nor authorised by the makers of ZTreeWin. It was created as a "Clean-room
implementation based on the manual, a few screenshots and my own experience as
a long-time user, without access to the program and without code or graphics of
the original."

Project website: https://broedschroed.github.io/TZreeWin/en/  
Debian package: [Releases](https://github.com/broedschroed/TZreeWin/releases)

**Status:** v0.15.0. The changes in each version are listed in `CHANGELOG.md`.

## What it can do

- Directory tree, file window for one directory, a branch, a drive or all
  drives, split screen, filters, tagging and searching in tagged files.
- Copy, move, delete, rename (with preview, numbering and switching the
  letter case), change date and attributes. Copy and Move first ask for an
  optional new name or mask (`Copy NAME as:`; the prefilled text is
  selected, so typing replaces it).
- Create, rename and delete directories, delete branches (Prune), move them
  (Graft) and mirror them (Mirror).
- Compare directories, branches and files, find duplicates.
- Pack archives and open them as a tree (`Shift-F5`) to extract single files,
  tagged files or whole branches; internal viewer with hex editor (UTF-8,
  Latin-1, Windows-1252), run commands and programs, mount and unmount drives and network locations,
  set colours (`Ctrl-F10`).
- Safety: deleting only after confirmation, moving deletes the source only
  once the copy is on the storage device, file commands act only on files that
  have been read in (details and limits in `docs/safety-survey.en.md`).
- A manual in German and English, built into the program: `F1` opens the one
  that matches the system language (or `manual = de|en` in the config).

## Building and running

On Linux, the requirements are the Rust toolchain (rustup), a C compiler as linker and
`pkg-config`, plus the system packages
`build-essential pkg-config libgtk-4-dev libglib2.0-dev libpango1.0-dev libcairo2-dev libvte-2.91-gtk4-dev`.
The last one is for the editor in the window (Cargo feature `embedded-editor`,
on by default); `cargo build --no-default-features -p tzreewin` builds without
it and without the library VTE.

```
cargo run -p tzreewin -- DIRECTORY
cargo build --release -p tzreewin
cargo test --workspace
```

For everyday use, `packaging/install.sh` installs the program to
`~/.local/bin/tzreewin` and creates a menu entry. To remove it, delete the
two files, `~/.local/bin/tzreewin` and
`~/.local/share/applications/tzreewin.desktop`.

For Ubuntu 24.04 and newer, Linux Mint 22 and newer and Debian 13 and newer
(amd64), `bash packaging/deb.sh` builds a package
`target/deb/tzreewin_<version>_amd64.deb`; install it with
`sudo apt install ./tzreewin_<version>_amd64.deb` and remove it with
`sudo apt remove tzreewin`. On other systems, build it yourself (see above).

Editor in the window: with `editor = internal` (or `internal:NAME ARGS`, also
for `alt_editor`) in `~/.config/tzreewin/config`, `E` opens a console editor
(`$VISUAL`, `$EDITOR`, nano, vim, vi) in the whole window instead of the
desktop editor; afterwards the file list is back. The package depends on
`libvte-2.91-gtk4-0`. Without the setting nothing changes.

## macOS

TZreeWin also builds and runs on macOS, with GTK 4 from Homebrew. The author
installed it with Homebrew and ran it on two Macs, one with an Intel
processor and one with Apple Silicon. A `cargo test` run on a Mac is
recorded (1491 tests passed, as reported by that run;
it is not recorded on which of the two Macs it ran). There is no macOS CI, because GitHub's macOS
runners were not available for this project; nothing on macOS is tested
automatically. The evidence is the author's own use on the two Macs and the
recorded test run.
Treat macOS as newer and less tested than Linux.

Requirements: the Rust toolchain (rustup), a C compiler as linker (the Xcode
Command Line Tools), and the Homebrew packages `pkg-config` and `gtk4`
(`brew install pkg-config gtk4`). The libraries VTE, libadwaita and librsvg
are not needed.

```
cargo build --release -p tzreewin
./target/release/tzreewin DIRECTORY
```

If `pkg-config` does not find GTK 4, point `PKG_CONFIG_PATH` at
`$(brew --prefix)/lib/pkgconfig`, the place where Homebrew puts the `.pc`
files. Building with cargo is the way that was tried: a
test run is recorded, a `--release` build is not.

Installing with Homebrew: the repository itself is the tap, because it holds
the formula `Formula/tzreewin.rb`, so no separate `homebrew-...` repository
exists. The author used this route on both Macs, an Intel one and an Apple
Silicon one. First install the Xcode Command Line Tools (`xcode-select
--install`), then:

```
brew tap broedschroed/TZreeWin https://github.com/broedschroed/TZreeWin
brew trust broedschroed/TZreeWin
brew install tzreewin
```

The formula builds the tagged release v0.15.0 from source with Rust and cargo
(build dependencies `rust` and `pkg-config`, runtime dependency `gtk4`); the
formula installs those itself. The author used `brew trust`; according to the
Homebrew manual it trusts non-official tap formulae, casks or commands so
that Homebrew may load them (the entries are kept in `~/.homebrew/trust.json`
or under `$XDG_CONFIG_HOME/homebrew/`). These commands were not run again
for this text. The alternative is building with cargo as above.

What differs from Linux:

- No .deb package and no `packaging/install.sh` menu entry.
- No editor in the window (VTE is a Linux-only library): with
  `editor = internal`, `E` answers "This build has no embedded editor". Use
  another editor setting.
- Commands that need a terminal (such as `Alt-X`) run, when no terminal is
  set, through a file `tzw-launch.command` that the program writes in the
  temporary folder and opens; the application registered for `.command`
  files (normally Terminal.app) runs it.
- Several protections are weaker, because macOS lacks `O_PATH`, `openat2`
  and `/proc`: changing permissions and dates, Prune's check for another
  file system and the hex editor's write.
- Other limits have other causes. The question "Run <Name>?" when opening
  (I7) only works for files with a `#!` or Mach-O header: the program types
  and runner names are Linux ones that GLib on macOS does not match, so a
  Java archive or a `.command` file without `#!` may open without the
  question; the cleaned `PATH` (I3) does not reach desktop applications.
  The mount list misses mount points with a space in the path, and a space
  in a device name (such as `map auto_home`) can overwrite the entry of `/`.
  The viewer's protection against a file truncated meanwhile is not tested
  on macOS. `F1` jumps to the right place only in Xreader and Evince.
  The details, with code references, are in the "Limits" of
  `docs/safety-survey.en.md`. These statements come from reading the code
  (and GLib's), not from tests on a Mac.
- Settings stay in `~/.config/tzreewin/` as on Linux. There is no special
  key mapping for the Command and Option keys; how they arrive in GTK was
  not examined (see `docs/keymap-v1.md` for the keys).

## Documentation

- Project website: folder `site/`, open `site/index.html` (German) or
  `site/en/index.html` (English) in a browser.
- Manual: `docs/handbuch/TZreeWin-Manual.pdf` (English) and
  `docs/handbuch/TZreeWin-Handbuch.pdf` (German); in the program, `F1` opens it
  at the matching place and `Shift-F1` shows version and licence. The language
  follows the system (`LC_ALL`, `LC_MESSAGES`, `LANG`) unless `manual = de` or
  `en` is set in the config. The sources are the `.fodt` files next to the PDFs
  (LibreOffice Writer); after changes, run `packaging/handbuch.sh` (needs
  LibreOffice and `python3-uno`). Settings (`~/.config/tzreewin/config`,
  `colors`) are described in the chapter "Configuration".
- `docs/keymap-v1.md`: all keys and their status.
- `docs/safety-survey.en.md`: all protective measures with location and test,
  and their limits.
- `docs/behaviour-notes.md`: where the manual left gaps or TZreeWin
  deliberately differs (written in English).
- `docs/third-party-licenses.md`: licences of the built-in libraries.

## Known gaps

The detailed list is in the manual (chapter "Grenzen" (Limits)) and on the
"Functional safety" page of the website. In short:

- There is no recycle bin; deleting is final.
- RAR archives are not supported (the Rust libraries used do not read RAR).
  An open archive is a read-only tree with a few commands (extract, view and
  open a member); archives inside archives cannot be opened as a tree, and an
  archive cannot take one side of the split screen. Links and special files in
  archives are skipped.
- The viewer is read-only except for the hex editor (no editing with an
  editor, Gather, Autoview);
  `Ctrl-V` (view tagged files) is missing.
- Missing, among other things: the sync modes of Mirror,
  directory bookmarks (`F11`), some split-screen options and, when renaming,
  `%v` and the rename protection.
- Graft to another file system does not carry over owner, extended attributes
  and hard links.
- No mouse; Windows-specific functions are not planned.
- On macOS, several protections are weaker and the embedded editor is missing
  (section "macOS"); macOS is not tested automatically.
- `Alt-F5` is intercepted by GNOME; `Shift-F5` opens an archive everywhere.
- The viewer uses memory mapping with a SIGBUS handler (`unsafe`).

## Licence

GPL-3.0-or-later (see `LICENSE`).
