# TZreeWin

Deutsche Fassung: [README.de.md](README.de.md)

TZreeWin is a free, keyboard-driven file manager for Linux with a directory
tree and split screen, written in Rust with GTK 4. It is an independent
reimplementation of the Windows file manager ZTreeWin and is neither supported
nor authorised by the makers of ZTreeWin. It was created as a "Clean-room
implementation based on the manual, a few screenshots and my own experience as
a long-time user, without access to the program and without code or graphics of
the original."

Project website: https://broedschroed.github.io/TZreeWin/en/  
Debian package: [Releases](https://github.com/broedschroed/TZreeWin/releases)

**Status:** v0.13.0. The changes in each version are listed in `CHANGELOG.md`.

## What it can do

- Directory tree, file window for one directory, a branch, a drive or all
  drives, split screen, filters, tagging and searching in tagged files.
- Copy, move, delete, rename (with preview, numbering and switching the
  letter case), change date and attributes.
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

Requirements: the Rust toolchain (rustup), a C compiler as linker and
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
- Missing, among other things: the sync modes of Mirror, "As:" when copying,
  directory bookmarks (`F11`), some split-screen options and, when renaming,
  `%v` and the rename protection.
- Graft to another file system does not carry over owner, extended attributes
  and hard links.
- No mouse; Windows-specific functions are not planned.
- `Alt-F5` is intercepted by GNOME; `Shift-F5` opens an archive everywhere.
- The viewer uses memory mapping with a SIGBUS handler (`unsafe`).

## Licence

GPL-3.0-or-later (see `LICENSE`).
