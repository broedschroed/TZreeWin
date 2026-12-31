# TZreeWin v1 keymap

Reference for all v1 tasks. Source of behaviour: the original manual,
sections 1.3 (control keys and navigation), 1.7.1 (Tags-Only), 2.2 to 2.7
(Directory and File Window commands) and 4 (Quick Command Table). Only the
behaviour is reproduced, not the original text.

Notation: `Ctrl-x`, `Alt-x`, `Shift-x`. Letters are written in upper case as
in the manual's menus but mean the plain (unshifted) key; `Shift-A..Z` means
the shifted letter. Shift is authoritative on letters: a key event carries
the character as typed (case preserved, so prompts get exactly what was
typed, Caps Lock included) plus the Shift flag; the command table compares
letters case-insensitively and only the Shift flag selects `Shift-A..Z`
commands. With Caps Lock on, `T` still tags and `Shift-T` still spell-jumps.
Status column:

- A number (**6**, **11**, **11b**, **12**, **13**, **14**) names the
  development task that implemented the key; all of them are in v0.1.0.
- **later** not implemented in v0.1.0 (deliberately deferred)
- **extras** added after v0.1.0, without a task number
- **Not planned** decided against; it will not be built
- **8b** directory operations: added in v0.2.0
- **9b** rename extras: not implemented, see `docs/behaviour-notes.md`
- **drives** several drives with local paths (stage 1 of the drives design)
- **drives2** volume list, SMB and sftp through GIO/GVfs, unmounting
  (stage 2 of the drives design)

The key table itself lives in `crates/tzw-core/src/keys.rs` (`BINDINGS`);
this document and that table must stay in sync.

While Ctrl or Alt is held, the two bottom lines show the commands available
with that modifier in the current window. At start only the first level below
the start directory is logged; unlogged directories carry a `+`.

## Both Directory and File Windows

| Key | Command | Status |
|---|---|---|
| Up / Down | Highlight up / down one line | 6 |
| Space | Down one line (same as Down) | 6 |
| Home / End | First / last entry | 6 |
| PgUp / PgDn | Directory Window: highlight to top / bottom of the window, then a page. File Windows (default): the highlighted file scrolls to the bottom (PgUp) / top (PgDn) of the window and the highlight moves to the top / bottom. The original option "File window paging like the Directory Window" is the constant `FILE_PAGING_LIKE_DIR` (default false) in `app/nav.rs` | 6 |
| F | Filter prompt (empty Enter resets to `*.*`; F4 recalls the current filter; Up/Down/F3 history). **TZreeWin extension**: F2 switches between matching with and without regard to case (the original only without; default without; the label says "Filter (case sensitive):"). It counts when the line is entered, is kept across runs, and the FILE box then shows `Aa` before the filter. Ctrl-F brings a filter of this run back with its own setting. In a File Window Tab (added after v0.1.0, **extras**) replaces the line with filters built from the highlighted file, in turn: `name.ext`, `name.*`, `*.ext`, `=s<size>`, `=YYYY-MM-DD` (Shift-Tab backwards; names are quoted or escaped so that they are read literally, characters a filter cannot express become `?`; after any other change of the line it starts over, Shift-Tab with the date). Dates are read as `M-D-Y` and, **TZreeWin extension**, as `YYYY-MM-DD`. Every date (also `TODAY`, `TODAY-n` and the Tab suggestion) is the local date, as the file list shows it; a `TODAY` filter follows midnight by itself ("New day: TODAY in the filter is now ..."), and a key that would act on the old list is dropped once | 6 / extras |
| Ctrl-F | Toggle between the two most recent filters (not `*.*`) | 6 |
| Q | Quit, after confirmation with Y or Q (any other key cancels) | 6 |
| Shift-A..Z, 0..9 | Jump to the next entry starting with that character (spell search, Active mode off) | 6 |
| `\|` | Prompted spell search (`*` wildcard; `"` or PgDn next, PgUp previous, Ctrl-Home/End first/last, Enter or Esc ends) | 6 |
| `\` or `;` | Treespec (see below) | 6 |
| Ctrl-`\` or Ctrl-`;` | Toggle between the two most recent Treespecs | 6 |
| Ctrl-H | **TZreeWin extension**: show or not show hidden files and directories (names starting with `.`; shown by default, the choice is kept in `~/.config/tzreewin/settings`). While off, the bottom border says `hidden off`; hidden entries are in no list or count, are not tagged with the others and no command on listed files touches them; their tags stay. Prune, Graft, Mirror and renaming a directory take them along, and a directory with only hidden files is not empty. A highlight on something that disappears goes to the next visible file or the nearest visible directory. Going to a hidden directory by name (start directory, Treespec) shows them again without changing the stored choice | extras |
| Alt-F | Next display format of the file window (also of the small file window): name, size, date and time - name, attributes, size, date and time - the name alone. Where the width is short the time of day goes first, then (with attributes) the size column gets narrower, then the date goes. Kept per side of a Split Screen, not across runs. The statistics box shows the attributes of the highlighted file or directory (`ls -l` style) | extras |
| Shift-Left / Shift-Right | Extension column of the file windows (also the small one, both sides of a split): extensions start under each other. Shift-Left moves the column left (one cell more extension, up to 24), Shift-Right moves it right (more name); past the narrowest column (2 cells) there is none and names are shown whole. Default 6 cells including the dot; a leading dot does not start an extension; the width is kept in `~/.config/tzreewin/settings` | extras |
| A | Attributes: File Windows of the highlighted file, Directory Window of the current directory (also Alt-A). The prompt shows the present mode and takes octal (`644`, three or four digits keep the set-id bits of a directory, five with a leading `0` (`00755`) or `g-s` clear them) or chmod notation (`[ugoa]` `+ - =` `r w x X s t`, clauses separated by `,`; without `ugoa` for everybody, the umask plays no part). Anything else changes nothing; an empty Enter closes. Own history. Symbolic links are never followed or changed; not recursive (use Branch and Ctrl-A) | extras |
| N | New date: File Windows of the highlighted file, Directory Window of the highlighted directory. The line `New date (set, written) of <name>:` shows the mode and the times changed. Set mode (default) starts with the target's own written time and takes `[date] [time]` in local time (`YYYY-MM-DD` or `MM-DD-YYYY`, separators `-` `/` `.`; `hh:mm[:ss]`; a part left out keeps the file's own); adjust mode (starts empty) takes `[+/-n y|m|d|h|n|s]...[e]` from the file's own time (`e` rounds up to the next even second). Keys: F5 the last accepted line with its mode, F6 now, Tab the target's own time (of the time F7 chose; for several the first), F8 in a Split Screen the written time of the other side's highlighted file (F6, Tab and F8 in set mode only), F7 written / accessed / all, F9 set / adjust (/ increment for Ctrl-N; the line starts afresh), Up/Down/F3 history (own). An invalid line beeps with the error in the label and stays; Enter on the single target's own time (as the line shows it) closes with "Date unchanged". Runs as a job like Attributes; symbolic links are never followed or changed (N on a link beeps); the creation time cannot be set on Linux | extras |
| F8 | Split / unsplit (1.8). Splitting puts a copy of the current state (window, directory, filter, highlight, tags) on the right; the highlight stays on the left. Unsplitting keeps the active side full width; tags unique to the other side are lost. Refused while a file operation runs | 13 |
| Tab (Split Screen) | Move the highlight to the opposite side; that side is brought up to date (the side left behind is frozen, with a highlighted `►` or tag marking its current entry). Each side has its own directory, window, filter, Tags-Only state, highlight and tags (one tag bit per side on each file entry: a tag stays with its file through a rename on either side and goes with it when it is moved or deleted; an overwritten file loses the other side's tag). The sort order is common to both (original default 'Same'); the spell search strings are shared too in v1 (the manual keeps them per side). A Tags-Only list on the inactive side is rebuilt when Tab returns to it. Prompts and menus are modal: Tab goes to them | 13 |
| Shift-F8 (statistics panels None/Current/Both in a Split Screen, 102/122 columns; also the "Swap" of the sides named in the first paragraph of manual 1.8), F8 in the menu line, per-side spell search strings, the Alt-Sort F8 'Same/Diff' setting, the Alt-F10 "Swap Tab & Ctrl-Tab" option, Ctrl-F6 Merge tags | Split Screen extras | later |
| V | View file (File Window: highlighted file, emits `OpenViewer`; the internal viewer, see below). Directory Window V (view an entered file name) | 12 / later |
| R | Rename: File Windows see below (11b); Directory Window: rename the directory, see below (8b) | 11b / 8b |
| Ctrl-Up / Ctrl-Down | Scroll one line: Ctrl-Up moves the list up, Ctrl-Down moves it down. The highlight stays on its entry until that reaches the edge of the window, then stays at the edge | extras |
| Ctrl-PgUp / Ctrl-PgDn | Scroll the highlighted entry to the bottom (PgUp) / top (PgDn) of the window; if it is there already, or an end of the list stops it from getting there, highlight and list move a page | extras |
| Numpad-5 | The highlighted entry to the middle of the window, without blank lines before the start or after the end of the list | extras |
| Shift-Numpad-1..9 (NumLock off) | Highlight to 10 % .. 90 % of the list. It arrives as Shift + digit, so on keyboard layouts whose top-row digits need Shift (AZERTY) those digits jump too instead of spell-jumping | extras |
| Esc while a log runs (Directory Window, no prompt or menu open) | Abort the background log (`*` relog or the start-up log). Elsewhere Esc keeps its normal meaning (close a file window, cancel a prompt); other keys keep working on the tree as it was before the log | 11 |
| Keys while a file operation runs (started in a File Window on files, also the search: the list stays on the screen, the highlight is on the file being handled, its ◆ goes as soon as it is done and stays if it failed, was skipped or conflicted, or after a Rename or `A` on one file; packing removes the marks at the end; moved and deleted files stay listed until the end. Directory commands and F3 show a busy screen) | Esc aborts the operation before the next file (files done stay done, the rest stay tagged), in any window, unless the quit confirmation is open. Q opens the quit confirmation; Y/Q aborts and quits as soon as the current file is finished (closing the window does the same). Every other key beeps with "File operation in progress". A log cannot start during an operation, and an operation requested while a log runs is refused with a message | 11b |
| `[` `]` Alt-Left Alt-Right, Ctrl-`[` Ctrl-`]`, F11 | Bookmarks (1.3.5) | later |
| Ctrl-F10 | Color screen (manual 3.7.8; the original reaches it with Alt-F10, F4, which Cinnamon takes). Up/Down area, F5/F6 text / background color (Shift backwards), Enter or Space on "Tagged files" switches between coloring the mark and the whole line, F3 saves to `~/.config/tzreewin/colors`, Esc leaves (asks if something changed), Alt-F3 delivered colors. In the file `#rrggbb` allows any color, `-` inherits | extras |
| F1 | **TZreeWin**: opens the manual (PDFs from `docs/handbuch/`, both built into the program; German is written to `~/.cache/tzreewin/TZreeWin-Handbuch.pdf`, English to `~/.cache/tzreewin/TZreeWin-Manual.pdf`) in the desktop's PDF viewer. Language: `manual = de` or `en` in the config, else German if the first non-empty of `LC_ALL`, `LC_MESSAGES`, `LANG` starts with `de`, else English. It opens from everywhere including the viewer. Context sensitive: it opens the manual at the section for what is open (the window, an open question or command line, the viewer, the color screen); Xreader and Evince jump there (`--named-dest`), any other viewer opens the manual at its start | extras |
| Shift-F1 | About: name, version and licence on the message line (the original uses Alt-F1, which Cinnamon takes for itself) | extras |
| F3 | Directory Window: read the current directory and the logged part of its branch again. Tags of files still there stay; new subdirectories appear unlogged, vanished ones go (if the current directory is gone, the nearest one still there is read and highlighted). An unlogged directory is left alone. File Windows: read the directories the window lists (Branch, Showall, Global: all logged ones of its scope) again, without adding or removing subdirectories; tags and the highlighted file stay. In a Split Screen the directories of the other side are read too. Runs as a job (Esc aborts between directories); refused while a log runs | extras |
| Shift-F3 | Directory Window: read only the current directory and its subdirectories | extras |
| Alt-F3 | Relog: covered by Shift-F3 (and F3) | Not planned |
| F4 | Cycle menus (GUI concern) | later |
| `/` `?` | Extended statistics: a window over the drive of the highlighted directory or file with its path, file system, mount point, size, used and free space; the filter; total, matching and tagged files (count and bytes) and the logged directories of the drive; the number of files the current window lists and their average size (`-` without files; unknown values too). `<` `,` / `>` `.` look at the previous / next logged drive without moving either side; a drive that is gone gives way to the current one. Esc or Enter close, F3 redraws (the disk figures are asked for every second, never blocking), F1 opens the manual, every other key beeps. The original's Windows figures (clusters, sectors, system, display, login) and Ctrl-F3 are left out | extras |
| L | Log a drive (2.8): a prompt for a local directory (`~` is the home directory, a relative path starts at the current directory; own history, kept in `~/.config/tzreewin/history/log`; F2 browses). A new drive is logged one level deep in the background (Esc aborts in the Directory Window, what was read stays) and becomes the current drive, after the others in the order of logging. A path inside a logged drive just goes there, reading the levels on the way; a path containing logged drives makes one drive of them, keeping what was logged and tagged in them. Real paths are compared, so a symbolically linked spelling is no second copy. Something that is not a directory changes nothing (message and beep). Inside a mounted area see "Mount points" below | drives |
| L (list) | Above the L input line a list of the logged drives, the mounted disks and sticks, the disks and sticks that are not mounted yet, the mounted network shares (also those mounted by another program, e.g. a file manager) and the last 8 entries of the L history not listed otherwise. Up moves into the list from the line (the entry next to it first) and up the list, Down down and from the last entry back to the line; the line shows the selected entry, editing it (or typing) leaves the list. Enter on an entry: a drive is switched to, a disk or share is logged as a drive, a disk that is not mounted is mounted and then logged. F3 puts the newest history entry into the line. The list comes from the system asynchronously: it fills in when it arrives | drives2 |
| L `smb://…`, `sftp://…` | The L line also takes `smb://[domain;][user[:password]@]server[/share[/path]]` and `sftp://[user[:password]@]host[:port][/path]`. An address inside a share that is mounted already is logged at once; otherwise it is mounted through GVfs (like Nemo) without blocking the window, then logged one level as a drive and gone to (if nothing else is open by then; else a message). The system's password dialog appears when the server asks (a window of its own: Tab, Enter, Esc; Esc cancels); whether it remembers the password is chosen there and kept by the keyring. A password typed into the address answers the first question and is never kept: the history keeps the address without it, messages and headers never show it. Esc in the Directory Window (nothing else open) cancels a running mount; only one mount runs at a time. Other schemes are refused with a message | drives2 |
| `<` or `,` / `>` or `.` | Previous / next logged drive, in the order they were logged, wrapping; nothing happens with one drive. Each drive keeps where its highlight was, its logged directories and its tags; the window kind stays (a Showall then lists the other drive) | drives |
| Alt-R | Release the current drive: it leaves memory with its tags; the next drive becomes current. Asks Y/N first if files of the drive are tagged (on either side of a Split Screen). The last drive stays. A side of a split screen that showed it goes to the top of the drive now current | drives |
| Alt-R on a removable disk or a network share | Asks "Release X [with n tagged files] - unmount Y too? (Y/N)": Y releases and unmounts, N releases only, Esc cancels (other keys beep). Never unmounts without that Y and never by force: if something still uses it, the message says it is busy (the drive is released all the same). Other drives on the same mount are dropped once it is gone, as for any mount change. Disks the system does not let the user unmount are released without the question | drives2 |
| Ctrl-L, Alt-L, the Log options (methods, all drives, marking several volumes) | Log extras | later |
| P, Y, H, W, Z, Alt-Z, F7, F9, F12, Alt-F10 | Print, ZAAP, sHortcut, sWitch, Zlist, Autoview, Menu, Macros, Configuration | later |
| Shift-Esc | Clear spell search display | later |

### Drives and mount points

A drive is a logged directory tree with its own top; the start directory is
the first. All drives are part of one tree, so tags, both sides of a Split
Screen and file operations work across them. The title line and the DISK box
name the current drive; the Directory Window shows the current drive only,
and each side of a split screen shows its own. Showall lists the current
drive, Global all drives (files of another drive than the side's show their
full path). Treespec, `\` from a file window, F2 and a start by name lead into
another drive by switching to it.

Every mount point (as `/proc/self/mountinfo` lists it; a btrfs subvolume is
none, a bind mount is) is a boundary between drives. Inside a drive it is
shown as a directory marked `»` in the logged-state column, but its content
is never read there (not by `+`, `*`, F3, Treespec, Browse or the file
windows). `+`, `*` or Enter on it log it as a drive of its own, or switch to
that drive if it is logged, as L does; Treespec continues there. A drive is
never raised (Treespec, Backspace in Browse) above a mount point and never
takes in a drive beyond one; a Treespec line leading out of the mounted
area switches to the drive of the area it leads to, logging it one level
if there is none. Rename and delete of a mount point, and rename, prune and
graft of it or of a branch holding one, are refused with a message before
anything happens; the mount list is read again before each of these
commands and once more when the job runs. Mirror leaves mount points out.

A mount is known by what is mounted, not only by its path, so another
filesystem mounted at the same place counts as a change. When a mount
appears, goes or is replaced, everything read at, below or above it is
dropped with its tags (a message says what), drives whose top lies there
are released, and the last drive stays, read again. Every file and
directory operation reads the mount list once more when it runs and does
nothing if a mount at, below or above its sources or destination changed;
an open question is cancelled when a change concerning what it refers to
is seen (other changes leave it, and Treespec and L stay open). A
background log during which a mount at, above or below its directory
changed is discarded with a message instead of being shown.

Network shares mounted through GVfs (Nemo, the L list, `smb://…`,
`sftp://…`) all lie below one FUSE mount (`/run/user/UID/gvfs`); each share
directory there counts as a mount point of its own, with its own identity
(a share mounted again is another mount), so a share is a drive of its own
and a share that goes or is mounted again drops what was read of it, as
above. Headers (title, path line, DISK box, the top of the tree, Browse)
show a share by its address (`smb://server/share/dir`), not by its GVfs
directory. On network filesystems (GVfs, NFS, CIFS, sshfs) nothing is read
on the spot: `+`, Enter and the levels L passes are read one level at a
time in the background (one job at a time, the others wait their turn),
and paths there are taken as they are instead of being resolved, so a
server that stopped answering cannot freeze the window. A new network
drive is read one level deep.

## Directory Window

| Key | Command | Status |
|---|---|---|
| Enter | Enter the Normal File Window; on an unlogged (`+`) directory: log one level first, like `+`. Without a file to list the Directory Window stays, with "No files" or "No files match the filter" | 6 / extras |
| Ctrl-Enter | Normal File Window in Tags-Only mode (only if matching tagged files exist) | 6 |
| Ctrl-Enter, "log the directory if not logged" half (2.3) | Not done | later |
| B / S / G | Branch / Showall / Global File Window; without a file to list the Directory Window stays, with the same messages as Enter | 6 / extras |
| Ctrl-B / Ctrl-S / Ctrl-G | Same in Tags-Only mode | 6 |
| Left | Parent directory, but stops at the first level under the root | 6 |
| Backspace | Parent directory, can reach the root | 6 |
| Right | Next directory down, within the current first-level branch | 6 |
| Tab / Shift-Tab | Next / previous directory at the same level (Tab only outside split mode; in a Split Screen Tab switches sides, Shift-Tab is unchanged) | 6 / 13 |
| Ctrl-Tab / Ctrl-Shift-Tab | Same as Tab / Shift-Tab, also in a Split Screen | 6 |
| Ctrl-Home / Ctrl-End | First / last directory at the same level | 6 |
| T / U | Tag / untag matching files of the current directory, then next directory | 6 |
| Ctrl-T / Ctrl-U | Tag / untag all matching files of the whole tree ("disk") | 6 |
| I | Invert menu: T or I = tags of matching files in the directory, F = filter | 6 |
| Ctrl-I | Invert menu: tags of all matching files of the tree, or filter | 6 |
| `*` | Log the entire branch (emits `StartLog(dir)`) | 6 |
| E, Alt-E | Ask for a file name and edit it (new or existing) with the editor / alternate editor | 2.2 |
| X | eXecute: `Execute:` asks for a command line and runs it with `/bin/sh -c` (with a `PATH` of the absolute entries only) in the highlighted directory, without a terminal and without waiting (programs with their own window). History shared with Open with. An empty line beeps | extras |
| Alt-X | `Execute in terminal:` the same in a terminal window; the command runs, then the terminal waits for Enter and shows the exit status. An empty line opens just the terminal. Which terminal: `terminal = ...` in the config, `$TERMINAL`, the desktop's setting (Cinnamon, GNOME), `x-terminal-emulator`, then the first installed of gnome-terminal, konsole, xfce4-terminal, mate-terminal, alacritty, kitty, xterm. The directory and command options of the common ones are known, any other gets `-e` | extras |
| Alt-T | Terminal here: a terminal in the highlighted directory (File Windows: Alt-T is the Tag menu) | extras |
| O / Alt-O | Open the highlighted directory in the desktop's file manager (Nemo, Nautilus, ... whatever the desktop has for directories; File Windows: O opens the file). Beeps with a message on a directory that is not on this computer (archive, smb://, sftp://); without a desktop application the "Open with:" line asks for a command | extras |
| `+`, `=` | Log one level: the files and the subdirectory names (again: relog; deeper logged levels stay) | 1.1 |
| `-`, `_` | Release (unlog) the files and the whole branch below; tags there are lost | 1.1 |
| Shift-Up / Shift-Down | Previous / next logged directory of the current drive; no wrap (beeps at the end). Directories hidden in a collapsed branch are skipped | extras |
| Shift-PgUp / Shift-PgDn | The same for unlogged directories | extras |
| Ctrl-Left / Ctrl-Right, Ctrl-Backspace | Log / unlog while navigating | Not planned |
| F6 | Collapse all subdirectories of the current directory, or expand them again. Nothing is released: tags, Branch, Showall and Global are as without it. The mark in the logged-state column is `·` (collapsed, logged) or `:` (collapsed, not logged). Without subdirectories it beeps. `+`, `=`, `*` and M open a collapsed directory, and so does going somewhere inside it (Treespec, `\`, drive switch, start by name) | extras |
| F5 | The same below the first level: the subdirectories stay shown, their subdirectories are collapsed. If the current directory or one of its subdirectories is collapsed already, F5 expands those instead | extras |
| M | Make directory: a name relative to the current directory; `/` and `\` separate levels, missing ones are created. Absolute paths (also `~`) and `..` are refused; an existing name is an error. The new directory is shown at once, logged; the highlight stays | 8b |
| R | Rename the current directory (line prefilled with its name and selected as for the file Rename; an unchanged prefill means unchanged). Plain names only; never replaces anything. Not the root of the tree. Tags, logged state and subdirectories stay | 8b |
| D, Del | Delete the current directory if it is empty on disk, after "Delete directory X? (Y/N)"; otherwise beeps and points to Alt-P. Not the root. The highlight goes to the next, else previous sibling, else the parent | 8b |
| Alt-P | Prune: delete the current directory with everything in it. Confirmed by typing `prune` (any case) and Enter; anything else cancels. The prompt shows the path and warns if the branch is not fully logged. Refused for the tree root, `/`, the home directory and its ancestors. Symbolic links are removed as links; other mounted file systems are not entered. Runs as a job, Esc aborts between files | 8b |
| Alt-G | Graft: move the branch (logged or not). "Graft X to:" takes the new parent directory (history, Tab, `~`, relative paths as for Copy; "Make new path?"). Same file system: one rename that replaces nothing. Other file system: copy everything, check, flush, then delete only what was copied and is unchanged; the source is kept if anything could not be copied or on Esc (the partial copy stays). Refused: tree root, home directory and its ancestors, a destination inside the branch or equal to the current parent, an existing name there | 8b |
| Alt-M | Mirror: copy the logged directories and files of the branch into the destination (empty logged directories included). "Mirror X to [Older]:", F4 cycles Older (replace only older files), Diff (size or time differ), Always, neVer. Then, unless the source is `/`, "Source: Paths are full/current/relative" (default Current, which makes a directory named like the source in the destination; Relative puts the contents directly into the destination). Files only in the destination are never deleted or changed; files and directories are never exchanged; nothing of the source is written to. Not planned: the F8 sync modes, F5/F6 attributes, the "Prompt" (per-file) replace option | 8b |
| C / Alt-C | Compare the files of the current directory (Alt-C: the logged files of the branch, by their path in it) with a second directory and tag those that match: "Compare X with:" (history, Tab, F2 browse, `~`, relative paths; default the other side's directory in a Split Screen, else the last one), then the options I(dentical name/+size/+date/+both), U(nique), N(ewer), O(lder), S(ize smaller/larger/differs), B(inary same/different), C(ase), F12 reset. Only regular files, links are not followed. The first side is the files the filter shows (hidden ones only while they are shown); the second side ignores the filter and includes hidden files, and Alt-C does not enter other file systems there. The second directory is read by the job; tags are only added; Esc while it runs changes no tag. Time tolerances: `compare_ignore_2s` / `compare_ignore_1h` in the config | D |
| Ctrl-F7 / Ctrl-F8 / Ctrl-F9 | Tag / untag / invert the matching files of the current directory and everything below (collapsed directories included, unlogged and hidden ones not); the highlight stays | extras |
| Alt-T / Alt-U | Tag / untag by attribute | later |
| Alt-S | Sort menu as in the File Window (sorts the small file window) | 6 |
| Alt-K, Alt-I, Alt-R | Other directory commands | later |

## File Window (Normal, Branch, Showall, Global)

| Key | Command | Status |
|---|---|---|
| Enter, Esc | Back to the Directory Window | 6 |
| Left / Right | Scroll one page up / down, the highlight keeps its screen row | 6 |
| Backspace | Normal File Window of the parent directory (inactive in Branch/Showall/Global) | 6 |
| T / U | Tag / untag the highlighted file, then next file | 6 |
| Ctrl-T / Ctrl-U | Tag / untag all files listed in the window | 6 |
| I | Invert menu: T or I = tag of the highlighted file, F = filter | 6 |
| Ctrl-I | Invert menu: tags of all listed files, or filter | 6 |
| Alt-T / Alt-U | Tag / untag menu: U or Up = this file and all above, D or Down = this file and all below | 6 (Up/Down only) |
| Ctrl-A | Attributes of all tagged files listed. Changed files are untagged; skipped (symbolic links) and failed ones stay tagged | extras |
| Ctrl-N | New date of all tagged files listed, as N; F9 also offers increment: `[date] [time] [step]` (step written like an adjustment), the k-th tagged file in list order (from 0) gets start + k × step, a blank start is the file's own time. Changed files are untagged; skipped (symbolic links) and failed ones stay tagged | extras |
| Ctrl-Enter, Ctrl-F4 | Tags-Only mode toggle / reduce (rule 1.7.1) | 6 |
| Alt-S | Sort menu: N name, E ext, D or T date, S size, P path, O toggles order (also Up = ascending, Down = descending) | 6 |
| `\` | Normal: Treespec; Branch/Showall/Global: Normal File Window of the highlighted file's directory | 6 |
| V | View the highlighted file in the internal viewer (`OpenViewer(path)`, see Internal Viewer). A supported archive (detected by signature, else by extension) is shown as its member list (3.8.7: size, date, time, name, totals; generated into a private temporary file, mode 0700 directory under `$XDG_RUNTIME_DIR`, removed when the viewer closes; listing stops after 2 s, checked inside members too, and says so; at most 100,000 entries and 16 MiB of lines are shown, the rest is counted and the listing is marked incomplete; names over 4096 bytes or 128 levels end the listing with an error; a 7z header needing more than 64 MiB to parse, e.g. far over a million entries, is refused with a message); A, D, H, J or W then show the archive file itself in that mode | 12 / 14 |
| C / M | Copy / Move the highlighted file (3.1.1). First the line `Copy NAME as:` / `Move NAME as:`, prefilled with the name, the text selected (drawn inverse): the first printable key replaces it, Backspace/Delete clear it, Left/Right/Home/End and other editing keys end the selection and keep the text, Enter keeps it (the same selection rules hold for R, Ctrl-R, the directory Rename and the Copy/Move `To:` line); a text without wildcards is the new name (a mask without wildcards: a trailing period is dropped); a mask works as for R (`*` `?` `/` `<>`; `:` `"` `|` are invalid); a source name that already has a colon is taken as typed unless the text holds mask characters. Tab changes the case (ALL UPPER, lower, Word Caps, original) and keeps the selection; F3 recalls the last entry and a history entry is selected too (own history `copyas`); Esc cancels the whole command; an invalid mask beeps with the error in the prompt line. Then `To:`, then "Make new path?" (Y/N) if the directory is missing, "File exists, replace?" (Y/N) if a file of that name (the new name) exists, and for Copy onto the file itself "Rename seq" (R makes `name(2).ext`; Move refuses with a message); both messages name the target. Copy under a new name into the same directory is allowed | 11b |
| O, Alt-O | Open the file. A program asks first, `Run <name>?  Yes  No`: only Y runs it (no terminal, in its directory), N or Esc do not, other keys beep. A program is a binary or script with the executable bit (`#!` or ELF), or a file the desktop would run instead of show (desktop entries, scripts, Windows programs, Java archives, AppImages, or any file whose application is an interpreter or launcher such as Wine, Java, Python or a shell). Anything else goes to the desktop's application; without one, "Open with:" asks for a command (the file is appended; a relative program path with `/` is refused) | 2.5 |
| Ctrl-S | Search the tagged files listed in the window; files without the string are untagged, the list and the highlight follow. Input line `Search tagged (text, any case, whole file):`; F2 case (default any case), F4 text / hex / unicode, F5 whole file / first / last piece, F6 size of the piece (4, 8, 16, 32, 64 KB), F7 character set of a text string (starts with the one chosen in the viewer, and sets it), the line shares the search history of the viewer (Up/Down open the history window, F3 takes the newest entry); an empty or invalid string beeps with the error. A match must lie entirely within the piece. "Any case" covers umlauts and other letters with two cases, as in the viewer. Only regular files (links are followed) are read; unreadable ones stay tagged and are counted: among them files that cannot be memory-mapped, files whose size changes while they are read and files that report no size but have content (as in `/proc`). There is no error dialog. Archives are searched as the bytes on disk. Result: `12 of 214 contain "text", 1 unreadable`; after Esc `Aborted: ..., N not searched` (those stay tagged). The viewer then has the string, kind and case (`+` finds it). The original's search of ZIP directories is left out | extras |
| Ctrl-O | Open all tagged files listed; asks first for more than five. Programs among them wait for one question, `Run <n> programs?  Yes  No` (one program: `Run <name>?`); the other files open at once | 2.6 |
| E, Alt-E | Edit the file with the editor / alternate editor | 2.5, 2.7 |
| X, Alt-X | As in the Directory Window, run in the directory of the highlighted file; a highlighted program (regular file with an executable bit) is offered as `'./name'` | extras |
| Ctrl-E | Edit all tagged files listed; asks first for more than five | 2.6 |
| Ctrl-C / Ctrl-M | Copy / Move the tagged files listed in the window (i.e. matching the filter) into one directory (3.1.2): first `Copy N tagged files as:` prefilled and selected `*.*` (a mask applied to every file name: typing `*.bak` replaces the selection; Tab does nothing here), then `To:`, Make new path?, then "Automatically replace existing files?": Y yes, N or Enter no (existing targets are left alone, stay tagged and are counted as conflicts), D diff, O older, V never, R rename seq, Esc cancels | 11b |
| Alt-C / Alt-M | Same keeping the directory structure (3.1.3): first `Copy N tagged files with paths as:` (mask for the file names only; the directories stay as the path mode makes them), after `To:` "Source: Paths are full/current/relative" (F, C, R choose, P cycles, Enter accepts, default Full); always Full from Showall/Global or at `/`. A destination equal to or inside the source branch is refused ("Cannot copy: destination is inside the source") unless the names are changed (a mask other than `*.*`); then it is allowed (e.g. `*.bak` next to the originals, or into a subdirectory) unless some target would be its own source ("Cannot copy: PATH is its own target", checked only when the destination is in the source branch); an existing target under the new name stays a conflict. Ctrl-C/Ctrl-M (flat) were always allowed | 11b |
| Alt-D | Compare filter (manual 1.7.2, Alt-F4 there): in a Branch, Showall or Global window a menu reduces the list to D(uplicate names), si(Z)e (0-byte files Y/N, then a tolerance in bytes, `4K`, `2M`), C(ontent: 0-byte files Y/N, a job that reads the first 4 KiB of files of one size, then a hash, then compares byte by byte; Esc leaves the list), U(nique names), I(dentical dates: same name and date), N(ewest) / O(ldest) copy of each repeated name (all copies of that date), A(ll files). In a Global window Duplicate and Unique ask the scope: A(ll), across D(rives), matching P(aths) (other drive, same path below its top). Names compare as bytes; dates with the compare time tolerances. Only narrows; Duplicate/Unique sort by name, siZe/Content by size for the time being. `#` in the filter indicator; any rebuild of the list (F3, a relog, leaving the window, another sort, Tags-Only) ends it and brings the sort back; so do file operations, except Delete: after a Delete the files still there stay listed with the filter on (the window closes when none is left). Tags are not changed. In a Normal File Window Alt-D is C of the Directory Window for the current directory | extras |
| D, Del / Ctrl-D, Ctrl-Del | Delete the highlighted / the tagged files after a confirmation (Y deletes, N or Esc cancels, other keys beep). Permanent, no trash. For the tagged files the prompt ends with `F4 ask each: on/off` (on by default, kept for the session): F4 toggles it, and with it on Y starts one question per file, `Delete <path>?` with Y (this file), N (not this one), A (this and all the rest) and Esc (cancel everything; nothing is deleted before the last answer). While the questions run, the highlight follows the file asked about (and goes back at the end), files answered with yes are drawn in the alert color (bold), files answered with no like untagged ones; the tags stay | 11b |
| J / Ctrl-J / Alt-J | Compare two files in an external program (File Window). `J`: prompt `Compare with:` for the second file (history, `~`; a relative name is read from the directory of the highlighted file; default: in a Split Screen the same-named file in the other side's directory, without Split Screen `<Name>.bak`; empty if that file does not exist); Tab / Shift-Tab cycle through the other files that exist (the default first), a hand-edited line counts as the default. `Ctrl-J`: the two tagged files, or one tagged file plus the highlighted one, without a prompt. `Alt-J`: like `J` with the alternate program (`Compare with (alternate program):`). Only files on this computer (GVfs / sshfs paths count); a directory, a special file or the same file twice gives a message and a beep. Program: config `compare` / `alt_compare` (a command line with options; the two files are appended, no shell); without the key the first of meld, kdiff3, kompare, diffuse found in PATH, else `diff -u` in the terminal, which waits for Enter. Unbalanced quotes in the key are ignored. `J compare` appears in the menu line only in wide windows (about 86 / 107 columns) | D |
| R / Ctrl-R | Rename the highlighted file (line prefilled with its name, the text selected: the first printable key replaces it, Backspace/Delete clear it, Left/Right/Home/End and other editing keys end the selection and keep the text, Tab/Ctrl-Tab (case change) keep it; press End or Right first to append) / the tagged files (empty line; a recalled history entry is selected). Input: a rename mask (3.3.1, `*` `?` `/` `<>`; a plain name is a mask without wildcards) or `"old"new"codes` find-and-replace (3.3.2). Invalid input beeps and shows the error in the prompt. Prompt keys: Tab / Ctrl-Tab change the case of the name / of the extension in turn (ALL UPPER, lower, Word Caps, original; single file or directory only, nothing for tagged files); F4 turns the preview on or off (`Preview` in the label): Enter then asks `old -> new` per file whose name changes (Y, N, A, Esc as for Ctrl-D) | 11b |
| `To:` prompt keys | Default on an unsplit screen: the previous destination, else the current directory. Default in a Split Screen: always the opposite side's current directory, or, if that side is in a Branch, Showall or Global File Window, the directory of its current file (1.8, 2.1.2). The text is used exactly as typed (not trimmed; an all-blank line beeps); relative paths are relative to the current directory, a leading `~/` (or `~` alone) is the home directory. An unchanged prefill, Tab or history entry keeps its exact (also non-UTF-8) path; histories are saved across runs (non-UTF-8 entries excepted). The prefilled text is selected (reverse colours; Copy/Move incl. Alt-C/Alt-M, not Graft, Mirror, Compare, MakeDir or the archive extraction): the first printable key replaces it, Backspace/Delete clear it, Left/Right/Home/End and other editing keys end the selection and keep the text, Tab keeps it (End or Right first to append a subdirectory); F3/history picks, Tab through the destinations and a directory taken from the Browse Window (F2) replace the line and select again. Up/Down/F3 history, Tab / Shift-Tab cycle current directory, previous destination, the opposite side's current directory (Split Screen), directory of the highlighted file | 11b / 13 |
| Relog during a prompt | A log that finishes while a Copy/Move/Delete/Rename/New date prompt is open cancels the command with "Directory list changed - operation cancelled" (file references could be stale); every confirming step also re-checks the references | 11b |
| Files changed since the listing | D/Ctrl-D, Ctrl-M/Alt-M and R/Ctrl-R leave a file alone that is not what the list shows (other device, inode, type, size or modification time, also after the per-file answer of Ctrl-D): it stays tagged, the message says "changed since it was logged, left alone (F3 reads it again)". Copy takes the file as it is now. A directory on the way that became a symbolic link is not followed | 11b / extras |
| Move by copy | A Move to another file system (or where neither renames without replacing nor hard links work) removes each source only after its copy is on the disk; the status line shows `Writing to disk: <dir> ...` while that happens (every 1000 files or 256 MiB and at the end, also after Esc). A failed write keeps the sources tagged | 11b / extras |
| After an operation | The result on the message line, e.g. `3 copied, 1 skipped, 2 failed, 1 conflict - <first error>`; `Aborted:` in front and `, N not done` if Esc stopped it. If the operation fails internally the whole tree is relogged at once. Failed, skipped, conflicting and unprocessed files stay tagged; the highlight is back on the file it was on before the operation (its new name after Rename) or on the same row. A File Window (either side of a Split Screen) whose list the operation left empty becomes the Directory Window | 11b |
| F2 force RSH, JFC in the "file exists" prompt, TFC parameters, Rename Src/Tgt, F8 opposite panel, F5 previous name, rename protection | Deferred | later / 9b |
| F5/F6 attributes, per-file "File exists" prompt with All/Older/neVer | Copy/Move extras | Not planned |
| Ctrl-V, Alt-V, F7 | View tagged files (Next/Prev/Untag), alternate viewer, Autoview | later |
| F5 | Archive the highlighted file (2.5): one line `Archive <name> as:` with path and name of the new archive, prefilled with `<current directory>/<name without extension>.zip` (in a Split Screen the opposite side's directory). The type follows the extension: `.zip`, `.tar`, `.tar.gz`/`.tgz`, `.tar.xz`/`.txz`, `.tar.bz2`/`.tbz2`, `.7z`; Tab / Shift-Tab cycle it (ruling: replaces the original "A"/Shift-A archiver keys, which would type into the line). An unknown type or `.rar` beeps with an error in the label; a missing directory ends the command with a message; an existing archive asks "Archive exists: Replace? (Y/N)" (replaced atomically at the end, never appended to). Runs as a background job like Copy (progress, Esc aborts and removes the partial archive); afterwards the archive is listed and the archived files are untagged | 14 |
| Ctrl-F5 | Archive the tagged files listed in the window (2.6). Default name: the highlighted file's name if it is an archive name, else its name with `.zip`. Names in the archive are relative to the current directory (files of Branch/Showall/Global windows keep their subdirectories, files outside it are stored relative to the tree root). Symbolic links and special files are not stored (they stay tagged), nor are names that cannot be stored; the result message counts the reasons (e.g. `2 archived, 1 skipped (1 symbolic link not stored)`). Replacing an archive keeps its permission bits; packing into a source (also through a link) is refused | 14 |
| Shift-F5, Alt-F5, Alt-Shift-F5 | Open the highlighted archive as a tree (original Alt-F5; see "Archive tree" below). Under GNOME/Mutter and Cinnamon Alt-F5 never reaches the program: use Shift-F5 (same function; Alt-Shift-F5 also works). Formats: zip, tar, tar.gz, tar.xz, tar.bz2, 7z (by signature, else extension). A highlighted non-archive is opened in the viewer; a RAR archive beeps with "Cannot open <name>: RAR archives are not supported (no free RAR library)"; an unreadable or damaged archive with "Cannot open <name>: ...". Not available inside an archive (nested archives are not opened as a tree). The immediate extraction that Shift-F5 did before is gone: extract a whole archive with C on the top of the tree (Directory Window), or B, Ctrl-T and Alt-C | 14 |
| RAR | Not supported in v1 (no free RAR library): recognised by name and signature, refused with "RAR archives are not supported" (extra text "Cannot open <name>: ..." when opening as a tree) | 14 |
| Archive extras: archiver choice A/Shift-A, path options P/R/C/F/N and Full, B background, D display output, E encryption, appending to or changing an existing archive, a nested archive as a tree, an archive on one side of a Split Screen | Archive extras | later |
| Tab | Switch split sides (Split Screen only; otherwise unbound in file windows) | 13 |
| Alt-T/U Attributes, Branch, Current dir, Name, Extension, Filter | Other tag menu entries | later |
| Shift-Home | Return the extension column to its default position (move it with Shift-Left / Shift-Right) | later |
| Ctrl-B, Alt-B, Ctrl-F6, Ctrl-F7, Ctrl-F8, Alt-G, Alt-`\` | Batch, Merge tags, Megaview, Partial untag, Goto, Ordinal | later |

## Archive tree (Shift-F5, Alt-F5, Alt-Shift-F5 on an archive, original Alt-F5)

The archive replaces the tree of the disk for as long as it is open: the Directory Window and the File Windows (Normal, Branch, Showall, Global) work on it, with tagging, filter, sort, display, spell search and the Extended Statistics. Title and path line show the archive file and, below it, the member path; the box in the right column (where DISK is elsewhere) says `ARCHIVE <name>` with the format, the statistics `ARCHIVE Statistics`. Opening shows `pack.zip: 6 files, 2 directories` plus the counts below.

| Key / topic | Behaviour | Status |
|---|---|---|
| Tree | Top = the archive's file name. Directories that only occur in member names are made (implicit). Names that would not be extracted (empty, NUL, absolute, drive letters, any `..`, over 4096 bytes or 128 levels, as in the Extract safety rules) are not shown and counted: `; N unsafe names not shown`. A path that several members have: the last member wins, its kind included (TAR semantics), counted `; N duplicate names (the last ones are shown)`. A file whose path a directory also has: the directory wins, counted `; N files not shown (a directory has their name)`. Names compare as bytes (`A` and `a` are two entries). Links are shown as links, other specials as FIFOs, never extracted. Encrypted members are shown, not extractable | 14 |
| Limits | 100,000 entries (directories count too), 16 MiB of names, 2 s; beyond that the tree is incomplete and the message says `; listing incomplete: more than 100000 entries` (also `more than 16 MiB of member names`, `stopped after 2 s`, or the read error). An archive that cannot be read at all is refused with "Cannot open <name>: ..." | 14 |
| Esc | Directory Window: leaves the archive from any directory. File Window: closes the window first (Esc Esc leaves). The real tree returns exactly as it was (tags, window, highlight on the archive, Split Screen). Only Ctrl-H carries over to the real tree; filter, sort and display start as those of the pane before and stay in the archive. Esc during a job stops the job | 14 |
| F3, Shift-F3 | Read the archive again, keeping tags, directory and highlight by member path; if it cannot be read: "Cannot read ... again: ..." and the old tree stays | 14 |
| Split Screen | An archive cannot be one side. Opening from a Split Screen parks it (it returns on leaving); F8 and Tab as the side switch are refused inside (plain Tab in the Directory Window is the sibling move and works). The opposite side's directory is the default extraction destination | 14 |
| Allowed commands | Moving and scrolling, spell search and jumps, Enter / B / S / G and Ctrl-Enter / Ctrl-B / Ctrl-S / Ctrl-G in the Directory Window, Esc, Collapse (F5, F6), tag commands (T, U, Ctrl-T, Ctrl-U, Alt-T and Alt-U in a File Window, I, Ctrl-I, Ctrl-F7..F9, Ctrl-Enter), filter (F, Ctrl-F), sort (Alt-S), display (Alt-F), extension column, Ctrl-H, F3 / Shift-F3, `/` and `?` (statistics), F1, Q, and C / Ctrl-C / Alt-C, V, O / Alt-O as below. The guard is an exhaustive match with no `_` arm: a new command is refused until it is decided | 14 |
| Everything else | Beeps with "Not available inside an archive": e.g. M, D, R, N, A, E, X, Alt-T in the Directory Window (terminal), Ctrl-O, Ctrl-S in a File Window (search tagged), J, Alt-D, F5 / Ctrl-F5 (pack), Shift-F5 (nested archive), F8, Treespec, L, Alt-R, `<` `>`, MD / R / D, Prune, Graft, Mirror (C and Alt-C no longer compare: they extract) | 14 |
| C (File Window) | Extract the highlighted member: `Extract <name> to:` (history, Tab, `~`, F2 Browse as for Copy; relative paths are relative to the archive's directory). Default: the opposite side's directory if the archive was opened from a Split Screen, else the previous destination, else the archive's directory; Tab cycles through these. A missing directory asks "Make new path?"; a file as destination fails with "Cannot extract: X is not a directory". An existing target asks `File exists: X  Replace? (Y/N)`; Y overwrites, N or Esc cancels. A link or special member: "Cannot extract X: links and special files are not extracted" | 14 |
| Ctrl-C (File Window) | Extract the tagged files listed in the window into the destination itself (flat): `Extract N tagged files to:`, then `Automatically replace existing files?` (Y, N/Enter, D, O, V, R as for Ctrl-Copy; N keeps the existing file and counts a conflict, its tag stays). Two tagged files of one name: the first is extracted, the other is skipped ("another tagged file has its name") | 14 |
| Alt-C (File Window) | The tagged files with their directories: `Extract N tagged files with paths to:`, then `Source: Paths are (CURRENT / relative)` (C, R, P cycles, Enter accepts, Esc cancels; Full is not offered), then the replace menu. Current keeps the current directory's name as first level (at the top: the archive's name without its archive extension, `.d` appended if it has none); Relative starts below it. The base is the current directory, in a Showall or Global window the top | 14 |
| C, Alt-C (Directory Window) | C: the highlighted directory with its branch under its own name (`Extract <dir> with its branch to:`, on the top `Extract all of <archive> to:`), then the replace menu. Alt-C: the same after the Paths question. Unsafe names inside the branch are skipped and counted in the result (`unsafe name not extracted`) | 14 |
| The job | Background job on the real tree (progress highlights the member in the archive window, first `<archive> (checking the names: N)`; Esc stops: "Aborted: ..."). Extracted members lose their tag, others stay tagged. The destination is made if missing and read again keeping its tags. Result as for Copy, e.g. `3 extracted, 2 skipped (1 symbolic link not extracted, 1 unsafe name not extracted), 1 conflict - exists: <path>`; a damaged archive: `0 extracted, 1 failed - <archive>: ...`. Refused before the job: a target that is the open archive ("Cannot extract X over the archive itself"), a first-level name that exists as a file ("Cannot extract: X exists and is not a directory"). The archive file's device, inode, type, size and mtime are recorded at opening and after each F3 and checked before C / Ctrl-C / Alt-C (at the start and again before the job) and V / O; a mismatch or a missing file extracts nothing: "The archive changed since it was opened; press F3 to read it again". A change during the job: "the archive changed during the extraction". Same safety rules and free-space reserve as Extract (links and special files not created, no setuid, no following of links in the destination) | 14 |
| V, O, Alt-O (File Window) | A private, read-only copy of the member (regular file, not encrypted, at most 256 MiB, enough free space; else `Cannot view|open <name>: links and special files are not extracted / encrypted (not supported) / larger than 256 MiB / not enough free space in <dir> / no private directory: ...`) made by a job into a new mode 0700 directory under `$XDG_RUNTIME_DIR` (else the temp dir); the copy loses its write bits, execute bits stay. V: the viewer shows it as `<archive>/<member path>`; removed when the viewer closes; a member that is itself an archive is shown as its listing and stays a read-only member in every mode (A, D, H, J, W). The hex editor is refused: "Edit: not available for a member of an archive". O: `Opening a read-only copy of <name> (removed when the archive is left)`; the program question `Run <name>?  Yes  No` applies as usual; the copy stays until the archive is left or the program ends. A failed or stopped extraction removes the copy at once. Ctrl-O is refused | 14 |
| Help | F1 inside an archive and at the extraction prompts opens the manual at section 7.2 (anchor `ctx-extract`) | 14 |

## Editors (`~/.config/tzreewin/config`)

By default E and Alt-E use the desktop's text editor. To change it:

```
editor = code --wait
alt_editor = x-terminal-emulator -e nano
```

The file names are appended to the command; no shell is involved. Read at
start. Back in the window, edited files show their new size and date.

The same file sets the compare programs (J / Alt-J) and the time
tolerance of the compare commands:

```
compare = meld
alt_compare = kdiff3
compare_ignore_2s = yes
compare_ignore_1h = yes
```

- `compare`: the program J starts, a command line with options; the two
  files are appended, no shell.
- `alt_compare`: the program Alt-J starts; without it Alt-J uses
  `compare`. Without either key the first of meld, kdiff3, kompare and
  diffuse found in PATH is used, else `diff -u` in the terminal.
- `compare_ignore_2s`: times up to 2 seconds apart count as equal.
- `compare_ignore_1h`: times exactly one hour apart count as equal (with
  `compare_ignore_2s` also on: one hour +/- 2 seconds).
- The two switches are on with `yes`, `on`, `true` or `1` (any case);
  anything else means off. Both are off by default.

`manual = de` or `manual = en` (any case) sets the language of the manual
F1 opens; any other value counts as not set. Without it: German if the
first non-empty of `LC_ALL`, `LC_MESSAGES`, `LANG` starts with `de`, else
English.

## Internal Viewer (manual 3.8)

Opened by V in a File Window. Read-only apart from the hex editor (below): the
file is memory mapped, never read as a whole; a file of any size opens at once. Display mode detection
starts binary files (NUL bytes or many control characters in the first
4 KiB) in Hex, everything else in Alpha. Letters work with or without Shift
(Caps Lock), as in the main windows.

| Key | Command | Status |
|---|---|---|
| A / D / H / J / W | Alpha / Dump / Hex / Junk / Wrap mode; the key of the active mode switches back to the previous mode (3.8.1) | 12 |
| Up / Down | One row; in Line mode the highlight moves to the edge first | 12 |
| PgUp / PgDn | One page; in Line mode the highlight goes to the top / bottom first | 12 |
| Home / End | Start / last page of the file | 12 |
| Left / Right, Ctrl-Left / Ctrl-Right | Scroll 2 / 20 columns (Alpha, Hex), at most to the widest row of the page | 12 |
| Ctrl-Home / Ctrl-End | Leftmost / rightmost character of the page visible | 12 |
| Ctrl-Up / Ctrl-Down, Ctrl-PgUp / Ctrl-PgDn | Line mode only: scroll keeping the highlighted line until it reaches the edge | 12 |
| Numpad-5 | Line mode: highlighted line to the middle; otherwise to 50 % of the file | 12 |
| Shift-Numpad-1..9 (NumLock off) | To 10 % .. 90 % of the file (arrives as Shift + digit) | 12 |
| O, 0..9 | Offset prompt (a digit starts it with that digit). Alpha/Wrap: decimal line number, or a hex offset written `0x..` / `$..`; Dump/Hex/Junk: hex offset (`0x`, `$`, trailing `h` allowed). Enter goes, Esc cancels | 12 |
| Ctrl-0..9 / Alt-0..9 | Set / go to bookmark 0..9 (per viewed file) | 12 |
| L | Line mode (Alpha, Wrap): highlight bar, line number in the top border | 12 |
| M | Mask (3.8.2) | 12 |
| R | Ruler in the top border | 12 |
| Tab | Tab width 2, 3, 4, 6, 8 (Alpha, Wrap; default 8) | 12 |
| F | Find: search forward from the start of the file | 12 |
| B | Backward: search backward from the end of the file | 12 |
| `/`, S, F9 | Search forward from the top of the page | 12 |
| `\` | Search backward from the bottom of the page | 12 |
| `+` / `-` / Space | Continue forward / backward / in the current direction (arrow after Esc on the menu) | 12 |
| Ctrl-S | Toggle between the two most recent search strings | 12 |
| F8 | Stop at each hit, or advance by pages of hits (continue from the page end) | 12 |
| Search prompt | F2 case sensitivity (default: any case, umlauts and other letters included), F4 text / hex (pairs, spaces optional) / Unicode (UTF-16LE), F8 as above, F3 / Up / Down history, Enter on an empty line clears the search, Esc cancels. Text strings: `*` between two characters matches anything within one line; a leading or trailing `*` makes all `*` literal. At most 255 characters | 12 |
| Long searches | Run in 256 KiB chunks bounded by time: up to 8 ms right after the key, then up to 8 ms per 50 ms timer tick; the menu shows `Searching n% - Esc stops`; any key stops the search (Esc only stops it). The line index is built only on demand (Line mode line number, going to a line), also in 8 ms slices | 12 |
| F4 / F5 | Line mode: copy / append the current line to the clipboard | 12 |
| F3 | Reload the file from disk (also after "File changed on disk") | 12 |
| Esc, Q | Leave the viewer (back to the File Window) | 12 |
| F4 / F5 without Line mode, G (Gather), Ctrl-Ins / Ctrl-C in Gather | Gather lines to a file / clipboard | later |
| E, Alt-E outside Hex mode | Launch the configured editor on the viewed file (3.8.5); E says "Edit: not available in this version" | later |
| E in Hex mode | Hex editor on the visible page (3.8.6), see below | hexedit |
| C, Shift-C | Charset: UTF-8 (default) → Latin-1 → Windows-1252, Shift-C back; shown at the bottom. Used by the text views, the character columns of Hex and Dump, F4/F5 copying and the text search. Bytes without a character show the OEM glyphs, as do the character columns in UTF-8. Kept until the program ends; an archive listing is always UTF-8 (beep). No detection; OEM/ANSI/EBCDIC of the original are not offered | 12 |
| Shift-F2..F6, Shift-F7, Ctrl-F3 | Auto-scroll, its loop, auto reload | later |
| X, Alt-X | eXecute | later, Linux-specific |
| N / P / U, Alt-Home / Alt-End | Ctrl-View of tagged files | later |
| Alt-Left / Alt-Right / Alt-Home | Autoview widths | later |
| F1 | The manual | extras |
| Alt-F5 / Alt-F6 / Alt-F7 / Alt-F8 / Alt-F9 | Foreground / background colour, maximize, window width / height cycle | later |

### Hex editor (manual 3.8.6)

`E` in Hex mode edits the visible page in place: bytes are replaced, never
inserted or removed, the size never changes. Charset and Mask are frozen
while editing. The cursor starts at the first byte of the page. While editing
no other viewer key acts; F1 opens the manual as everywhere; keys with Ctrl or
Alt do nothing.

| Key | Command | Status |
|---|---|---|
| Tab | Cursor between the hex area and the text area | hexedit |
| Up / Down / Left / Right | Move the cursor (never off the page; Left/Right cross row ends; Down onto the short last row goes to the last byte) | hexedit |
| Home / End | First / last byte of the page | hexedit |
| Hex digit (hex area) | First digit replaces the high nibble at once, the second the low nibble and moves on; Tab and moves end a half byte | hexedit |
| Character (text area) | Replaces the byte if the character is one byte in the charset (UTF-8: ASCII only); otherwise a beep and "<c> is not a single byte in <charset>"; control characters: "U+XXXX cannot be typed" | hexedit |
| Enter | Save and leave; without changes nothing is written. Message "N bytes written", plus " (K not on the screen)" for changes on rows no longer visible after a resize | hexedit |
| PgUp / PgDn | Save, leave, move one page; if saving fails the editor stays and the page does not move | hexedit |
| F8 | Undo all unsaved changes, stay in the editor | hexedit |
| Esc | Leave the editor (not the viewer), discard unsaved changes ("Changes discarded") | hexedit |

Not available for an archive listing, a member of an archive, an empty file,
or a file changed on disk since it was read. Saving checks that the path still names the file that
was read (device, inode, size, time; the bytes to be replaced are read back),
never creates or truncates, and fails with "Not saved: ..." keeping the
changes. Hard links: all names change; other names stay stale in the tree
until re-read (F3). Closing the window while editing drops unsaved changes
without asking.

## Treespec (`\`, manual 1.3.3)

The tree begins at the start directory. A line that leads above it (e.g.
after deleting the last name and its `/`) raises the root level by level;
what was logged below stays. The higher root remains after Esc. A line
leading into another drive goes to that drive. Raising a root over another
drive makes that drive part of it, but only once the line leads somewhere
else: while the line is just a common parent on the way (`/`, `/home/`) the
highlight stays where it is. A root is never raised above a mount point; a
line leading beyond one goes to the drive of that mounted area (logged one
level if new).

The input line starts with the current path plus `/`. Every edit navigates
immediately to the directory matching the line; an edit that matches no
logged directory is rejected with a beep. Linux paths use `/`; both `\` and
`/` typed in the line complete the current name and append `/`.

| Key | Action | Status |
|---|---|---|
| characters, Backspace, Del, Left/Right, Home/End | Edit and navigate | 6 |
| `\` or `/` | Complete the name, add `/` | 6 |
| Tab / Shift-Tab | First press completes the name, further presses go to the next / previous directory at that level | 6 |
| Up / Down, F3 | History | 6 |
| Enter, Shift-Esc | Stay on the directory reached | 6 |
| Ctrl-Up / Ctrl-Down, Ctrl-PgUp / Ctrl-PgDn | Scroll the directory list from inside the Treespec line | later |
| Esc | Cancel, back to the previous directory and window | 6 |
| Drive letters, `%VAR%`, F5 edit mode with wildcards, F6 profile list, F4 last copy target | Windows specific or deferred | later |

In the Normal File Window, Treespec switches to the Directory Window and
stays there after Enter (not verified against the original).

## Browse Window (F2, manual 1.9)

F2 in an input line that takes a directory (Copy, Move, Graft, Mirror and
Extract destinations, Treespec, L) shows the tree over the screen in inverted
colors. It starts at the directory named by the line (or the nearest one
above that exists); with a blank line at the directory last picked in this
session, else at the current one. The main windows keep their directory,
highlight and tags.

| Key | Action | Status |
|---|---|---|
| Up, Down, Space, Home, End, PgUp, PgDn, Left, Right, Tab, Shift-Tab, Ctrl-Home, Ctrl-End, Shift-letter, digit | Move as in the Directory Window | extras |
| Backspace | To the parent, also above the start of the tree (only while the window is open) | extras |
| `+` `=` | Expand; reads the directory if it is not logged | extras |
| `*` | Expand and log the whole branch; runs step by step, Esc stops it | extras |
| `-` | Collapse in this window only; nothing is released | extras |
| F4 | To the current directory | extras |
| Ctrl-H | Show or hide dot files in this window only | extras |
| `<` `,` / `>` `.` | Previous / next drive (its last place, or the main window's directory on the current drive). Backspace above a drive top is refused where it would take in another drive | drives |
| L | On a mount point (`»`): logs it as a drive of its own (or switches to it) and browses it; elsewhere a message (the window has no line for another directory: Esc, then the L list) | drives2 |
| Enter | Put the path into the input line (a Treespec also goes there) | extras |
| Esc | Back to the input line, unchanged | extras |

## Input prompts (all text prompts, manual 2.1.3)

Characters insert, Backspace, Del, Left, Right, Home, End, Ctrl-Left /
Ctrl-Right (word), Ctrl-End or Ctrl-Del (delete to end), Ctrl-Home (delete to
start), Ctrl-Backspace (clear), Insert (overwrite mode), Up / Down and F3
(history), Enter (accept), Esc (cancel).

## Rename extras (3.3)

In the Rename line:

| Input | Effect |
|---|---|
| `:001:` | A number counting up over the tagged files, in list order; the digits give start and width |
| `:5i001:` `:d99:` `:4d100:` | Step and direction in front (`i` up, `d` down) |
| `:x:` `:0x:` `:dx:` | Number of files, one less, counting down from it |
| `:yyyy-mm-dd:` `:hh;nn;ss:` | Now; also `yy cc jjj t tt` |
| `:wyyyy:` `:a…:` `:c…:` | The file's last write, last access or creation time (creation falls back to the last write) |
| `:-%6:` `:%j6:` | Name of the current directory, of the other side's |
| `<text>` | Inserted text, also around or inside a colon pair |
| `a\|b` | Several masks or `"old"new"` strings one after the other |

Several numbers in one mask all start at the last start value given. A colon
pair inserts; literal characters in it do not overwrite anything, `* ? /`
keep their mask meaning.

## History window (3.6)

In the lines with a history (not L, which has its own list, and not the
viewer search; the Ctrl-S search line of a File Window has it) Up opens the list at the newest entry and Down at the oldest;
F3 still puts the newest entry straight into the line. Alt-Up saves the line
to the history and goes on editing.

| Key in the window | Effect |
|---|---|
| Up / Down, PgUp / PgDn, Home / End | Move |
| Enter | Take the entry into the line (a Treespec entry also goes there) |
| `+` or `\|` | Add the entry to the line (with `,` in a filter, `\|` in a rename mask); the window stays |
| Ins | Mark / unmark (unmarking also removes the bookmark); marked entries do not roll off and do not count towards the 64 |
| Ctrl-letter / digit | Set this bookmark, or remove it if the entry has it; a letter in use goes to its entry |
| letter / digit | Take the bookmarked entry into the line |
| Alt-letter / digit | Perform the bookmarked entry at once |
| Del | Remove the entry, unless marked |
| Esc | Close the window |

From the line itself Ctrl-letter fetches a bookmarked entry and Alt-letter
performs it; a letter without a bookmark keeps its other meaning (Ctrl-F,
Ctrl-K and so on).

## GUI key translation

`crates/tzw-ui/src/gtk/keymap.rs` maps GDK key events to core keys:
Numpad-5 with NumLock off (`KP_Begin`) arrives as `KeyCode::Center`; with
NumLock on the Numpad keys type their characters (`KP_5` is `5`);
`ISO_Left_Tab` is Shift-Tab; AltGr is not Alt, so a character typed with
AltGr (`\`, `[`, `@`, `|`) arrives as that character; letters arrive as typed
(Caps Lock included) with the Shift flag, see the notation section; the dead
keys `^` `` ` `` `´` `~` `¨` type their spacing character, other dead keys,
modifier-only presses and any key with Super or Hyper held are dropped. The window takes every key
in the capture phase, so GTK keeps none (Tab, F10, Alt) for itself.
