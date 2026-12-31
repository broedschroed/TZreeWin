# Changes

Deutsche Fassung: [CHANGELOG.de.md](CHANGELOG.de.md)

What is new in which version, newest first. The entries up to v0.7.0 are
summarised from the version-control history.

## v0.16.2 (2026-12-31)

- **TAR members over 8 GiB** packed with `tar --format=posix` (the size is
  only in a pax header) are now listed and unpacked completely; before they
  showed size 0 and the members after them were missing. TAR reading steps
  from header to header itself now.
- **Stricter size checks in TAR:** an invalid pax size, a size in a global
  pax header, a second pax header after one with a `size` or `GNU.sparse.*`
  record (otherwise the second replaces the first, as in GNU tar), a size field above `i64::MAX`
  and data shorter than the size are errors, and nothing is written. Links,
  devices, directories and FIFOs with a size in the header but no data count
  as size 0, as in GNU tar.
- **GNU sparse members no longer hide the members after them** (the extension
  blocks of the map are read past). Sparse members, old GNU and pax
  (`tar --format=posix -S`), are listed under their real name and skipped with
  "special file not extracted"; before, a pax sparse file was unpacked with
  wrong content and reported as a success.
- **Not handled (limits):** a pax `linkpath` record (a hard link keeps the
  target of its header), `path` and `mtime` in a global pax header, and
  members of types 1 to 6 that carry data without a pax `size` (usually an
  error; if the data starts with a block of zeros, the following members are
  missing without a message, as with GNU tar).
- **Documentation:** the safety survey references were re-read by content, and
  claims the code or tests do not prove were removed or limited; new entry H19
  (TAR reading); the manuals, the safety pages and the test counts follow.

## v0.16.1 (2026-12-31)

- **Copy and Move ask for an optional new name first** (the "As:" step). `C` /
  `M` show `Copy NAME as:` / `Move NAME as:`, prefilled with the name: Enter
  keeps it, the prefilled text is selected (the first printable key replaces
  it, Backspace clears it, cursor keys end the selection and keep the text), a text without wildcards is
  the new name, a mask works as in `R`
  (`*` `?` `/` `<>`). `Tab` changes the case of a single name, `F3` recalls
  the last entry, Up/Down open the history window (own history `copyas`),
  `Esc` cancels the whole command. `Ctrl-C` / `Ctrl-M` ask `Copy N tagged
  files as:` with the mask `*.*` (for example `*.bak` for every file);
  `Alt-C` / `Alt-M` apply the mask to the file names only, the directory
  structure stays as the path mode makes it. Then the known prompts follow
  (`To:`, "File exists", "Rename seq"); the questions now name the target.
- Safety: the new name must be a plain file name (not empty, not `.` or `..`,
  no `/`); with new names, two files that would get the same target path are
  refused before anything is written ("Cannot copy: two files would get the same name
  (PATH)"); an existing target under the new name stays untouched and tagged
  as before. The safety survey has the new entries A12 and B18 to B20.
- The prefilled text of `R`, `Ctrl-R` (recalled entries), the directory `R` and
  the `To:` line of Copy and Move is selected as well: typing replaces it,
  `End` or `Right` first appends (before, typing was appended to the prefill).
  Graft, Mirror, Compare, MakeDir, the filter lines and the extraction's `To:`
  are unchanged.
- `Alt-C` / `Alt-M` into the source branch (the destination equal to or inside
  the source) are now allowed when the files get new names, for example
  `*.bak` copies next to the originals; a target that would be its own source
  is refused ("Cannot copy: PATH is its own target"). With unchanged names
  (`*.*`) the old refusal stays.
- About 1664 tests on Linux (16 ignored by default).

## v0.15.2 (2026-12-24)

- **macOS fix:** The Option key now works as Alt. Alt commands (`Alt-X`,
  `Alt-F`, `Alt-F5`, etc.) were silently ignored before because GTK4 on macOS
  delivers the Unicode character the Option+key combination produces in the
  current keyboard layout (e.g. `≈` for Option+X on a US layout) rather than
  the plain base character. The key normalisation now looks up the unmodified
  keyval via the hardware keycode when Alt is in the modifier state.

## v0.15.1 (2026-12-24)

- **macOS fix:** Mount points and device names with spaces (such as `map auto_home`)
  are now encoded as `\040` in the mount table so the parser handles them
  correctly. In v0.15.0, mount points with a space in the path were silently
  omitted from the list, and a space in the device name could corrupt the entry
  of `/`.

## v0.15.0 (2026-12-23)

- **macOS port:** TZreeWin builds and runs on macOS (Apple Silicon and Intel)
  with GTK4 from Homebrew. Install via the included Homebrew formula
  (`Formula/tzreewin.rb`). A few protections that rely on Linux-only interfaces
  (`O_PATH`, `openat2`, `SIGBUS` on `MAP_PRIVATE`) are weaker or absent; the
  safety survey documents the differences.
- Internal restructuring: the system calls live in a new crate `tzw-sys`, the
  system-specific parts of the user interface in `tzw-ui`'s `platform` module;
  `vte4` (the embedded editor) is now a dependency on Linux only. Keys,
  messages, configuration and the .deb dependencies are unchanged. About 1550
  tests on Linux (16 ignored by default), about 1491 on macOS.
- The file commands no longer build `/proc/self/fd/...` paths: they act on the
  opened directory by descriptor and name. Attributes, dates and saving in the
  hex editor still go through `/proc/self/fd` internally (the hex editor falls
  back to the path without `/proc`, as before).
- Without a readable mount list (`/proc/self/mountinfo`, e.g. `/proc` not
  mounted) every writing command now refuses with "Not done: the mount list
  cannot be read (/proc/self/mountinfo; /proc not mounted?)". In 0.14.0 Copy,
  Move, Delete and Rename refused file by file, but directory commands, Pack
  and Extract ran with an empty mount list, that is without the protection
  against a mount changing under the command (F2).
- A mount list that becomes unreadable during a session keeps the last list
  read (it no longer counts as "all mounts gone"); writing is refused until it
  can be read again.

## v0.14.0 (2026-12-21)

- English manual (70 pages), with the same chapters as the German one.
- Both manuals are built into the program: `F1` opens the German one if the
  system language (`LC_ALL`, `LC_MESSAGES`, `LANG`) is German, otherwise the
  English one.
- New config key `manual = de|en` sets the language of the manual.

## v0.13.0 (2026-12-21)

- Archives open as a tree: `Shift-F5` (also `Alt-F5`, `Alt-Shift-F5`) on an
  archive (zip, tar, tar.gz, tar.xz, tar.bz2, 7z) shows it like a directory
  tree in all windows, with tagging, filter, sort and statistics. `Esc` leaves
  it. Only the commands that make sense in an archive work; everything else
  says "Not available inside an archive". A split screen is parked while an
  archive is open.
- Extract from the tree: `C`, `Ctrl-C` and `Alt-C` (with paths: Current or
  Relative) extract a file, tagged files or, in the directory window, a whole
  branch. Unsafe names are skipped and counted, never written.
- `V` and `O` on a member show or open a private, read-only copy (up to
  256 MiB) that is removed again; the hex editor is not offered for it.
- Removed: unpacking a whole archive at once with `Shift-F5` and `Ctrl-Shift-F5`.
  Extract a whole archive with `C` on the top of its tree, or with `B`, tag
  all and `Alt-C`.
- Safety survey: 9 new entries (102 in all). Manual, website and README
  updated.

## v0.12.0 (2026-12-20)

- An embedded console editor: with `editor = internal` or
  `internal:NAME ARGS` (also `alt_editor`), `E`, `Alt-E` and `Ctrl-E` open
  nano, vim, vi or the editor from `$VISUAL`/`$EDITOR` in the whole window;
  afterwards the file list is back and the edited files are read in again.
  The default (desktop editor) is unchanged.
- A hex editor in the viewer: `E` in Hex mode edits the visible page in
  place (typing over bytes, never inserting or removing; the size does not
  change). `Tab` switches between the hex and the text area, `Enter` saves,
  `PgUp`/`PgDn` save and turn the page, `F8` undoes, `Esc` discards. Saving
  writes only the changed bytes, and only if the file is still the one that
  was read; otherwise nothing is written and the changes stay in the editor.
  Saving changes all hard links of a file. See the manual (viewer chapter).
- The package now needs `libvte-2.91-gtk4-0`; building needs
  `libvte-2.91-gtk4-dev` (Cargo feature `embedded-editor`, on by default;
  `cargo build --no-default-features` builds without it).

## v0.11.1 (2026-12-18)

- The project website in the `site/` folder (open `site/index.html`).
- A Debian package (`bash packaging/deb.sh`) with icon, menu entry and the
  list of built-in libraries with their licences.

## v0.11.0 (2026-12-17)

- A PDF manual in the program: `F1` opens it at the place that matches the
  view or the active command.
- Moving deletes the source only once the copy is on the storage device.
- File commands act only on files that have been read in.
- The date filter works in local time; a filter with `TODAY` follows the
  change of day.
- `O` asks before starting programs; programs are started with an absolute
  path.
- `N` (New date) appears in the menu lines.

## v0.10.1 (2026-12-16)

- Status messages appear at the bottom in the statistics field, and the first
  menu line stays visible (in small windows, in split screen and in
  full-screen views they appear in the menu line as before).

## v0.10.0 (2026-12-16)

- Compare directories and branches (`C`, `Alt-C`); matches are tagged.
- Filter duplicates in Branch, Showall and Global windows (`Alt-D`).
- Compare two files in an external program (`J`, `Ctrl-J`, `Alt-J`;
  configuration `compare`, `alt_compare`).

## v0.9.1 (2026-12-15)

- The single questions when deleting and in the rename preview move the
  highlight along and show the answers in the file list (Yes: alarm colour,
  No: as untagged).

## v0.9.0 (2026-12-15)

- Single question when deleting tagged files (`Ctrl-D`, can be switched off
  with `F4`).
- Preview when renaming (`F4`).
- Upper/lower case in the rename prompt (`Tab`, `Ctrl-Tab`).
- New date for files and directories (`N`, `Ctrl-N`).
- File manager in the highlighted directory (`O`).

## v0.8.2 (2026-12-15)

- Run commands (`X`, `Alt-X`).
- Terminal in the highlighted directory (`Alt-T`).
- Unpack with `Shift-F5`.

## v0.8.1 (2026-12-15)

- Tag a branch (`Ctrl-F7`, `Ctrl-F8`, `Ctrl-F9`).
- Filter suggestions with `Tab`.
- Search in tagged files (`Ctrl-S`).
- The highlight moves along with file actions; no empty file windows.
- Character set in the viewer (`C`).

## v0.8.0 (2026-12-14)

(In the history this state is marked as the commit "version 0.8.0", not as a
tag.)

- The window starts at 110x40 characters.
- `F5` and `F6` collapse and expand the tree.
- Jumps to directories that have and have not been read in, keys for
  scrolling and centring.
- Extensions in a column of their own, movable with `Shift-Left` and
  `Shift-Right`.
- Extended statistics.

## v0.7.0 (2026-12-14)

- Colours per area, adjustable on the colour screen (`Ctrl-F10`).

## v0.6.0 (2026-12-14)

- `F2` in the filter line respects letter case.
- History window with marks and bookmarks.
- Rename with numbering, date and time, directory names and chains.
- `F1` opens a PDF manual (at first as a skeleton), `Shift-F1` shows version
  and licence.

## v0.5.0 (2026-12-13)

- Drive list, mounting and unmounting via GIO, network shares as drives.
- `L` in the Browse window on mount points, less blocking reading on shares.

## v0.4.0 (2026-12-13)

- Several drives with local paths, mount points as boundaries.

## v0.3.0 (2026-12-13)

- `F3` and `Shift-F3` re-read directories, the tags are kept.
- `Ctrl-H` shows and hides dot files.
- `Alt-F`: display formats and file attributes in the windows.
- Change attributes with `A`, `Ctrl-A` and `Alt-A`.
- `F2` selects the directory of an input line in the Browse window.

## v0.2.0 (2026-12-13)

- Open and edit files.
- Create, rename and delete directories.
- Delete a branch (Prune, `Alt-P`), move a branch (Graft, `Alt-G`), mirror a
  branch (Mirror, `Alt-M`).

## v0.1.0 (2026-12-13)

First version: directory tree that is read in, filter, tagging, file and
directory windows, copying, moving, deleting and renaming of tagged files,
statistics, input lines with history, internal viewer, split screen, archives
(packing and unpacking), GTK 4 window with grid display, tree spec, input
histories across restarts.
