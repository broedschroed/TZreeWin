# TZreeWin behaviour notes (v0.10.1)

TZreeWin is a clean-room re-implementation of the behaviour of ZTreeWin. The
manual of the original program is the specification. This file records the
places where the manual left a gap, where it is ambiguous, or where TZreeWin
deliberately does something different. It describes behaviour only. It does
not quote the manual or the original program; everything is paraphrased, and
manual references are section numbers only. No screenshots or program text of
the original are used or included.

## 1. Rulings (gaps and deliberate deviations)

| Area | Manual says (paraphrase, section) | TZreeWin does | Why | Risk |
|---|---|---|---|---|
| Filter: trailing `*` | The option for a trailing star in a name spec defaults to "no" (options in the filter section, 2.x) | Same default as the original (`A*` is not read as `A*.*`); one constant, `parse_with_options` exists | Spec demands identical behaviour; the original plan hard-wired "yes" | Users may expect `A*` to match more; trivially flippable |
| Filter: two-digit years | Silent | 70-99 mean 19xx, 00-69 mean 20xx | Needed some rule | Wrong century for odd dates |
| Showall / Branch / Global (1.2.2) | Showall covers the logged directories of the current disk, Global those of all logged disks; Branch is the current directory plus its descendants | Showall = every logged directory of the current drive; Branch = current plus logged descendants; Global = all drives | Manual | - |
| Drives (2.8) | Disks are logged with L, switched with `<` `>`, released with Alt-Release | A drive is any local directory logged with L, one level deep in the background; one tree with several tops; no directory belongs to two drives (real paths are compared; a path inside a drive goes there, a path around drives joins them into one, keeping tags and logged state); every mount point is a boundary between drives, its content is read only by its own drive; Alt-R releases the current drive (asks if tagged files would go), the last stays | Linux has no drive letters; a directory twice in memory would show files twice in Global and could be tagged and changed twice | The new drive's path is its real path (links resolved) |
| Treespec over another drive | Not stated | Raising the root over another drive joins them, but not while the line is only a common parent on the way to a drive | Typing a path from `/` would otherwise join every drive | A common parent cannot be reached with Treespec while that would join drives; L reaches it |
| Drive order and switching | `<` `>` cycle through the logged disks | Order of logging; a drive that took others in by L is placed last, a drive raised by Treespec keeps its place; the window kind stays when switching | Guess | - |
| Browse Window and drives (1.9) | `<` `>` switch drives, L logs one in the window | `<` `>` work; L works on a mount point only (logs it as a drive and browses it); Backspace does not raise a top over another drive | Lowering a raised root on closing could not separate joined drives again; a second input line inside Browse is not built | - |
| L list (2.8 "Volumes") | Up in the Log prompt lists the mapped drives with free space; Insert marks several, `*` logs the marked | A list above the line, always shown: logged drives, mounted disks, disks not mounted, mounted shares, recent history entries; Up/Down select (Up from the line takes the entry next to it), the line shows the selection, typing leaves it; no free space, no marking | Linux has no drive letters; the history takes the place of the old Up/Down history in this prompt (F3 still recalls the newest) | Network shares as in a file manager |
| Mounting (2.8 "F4 Map to network") | A Windows dialog maps network drives | `smb://` and `sftp://` addresses in the L line, mounted through GIO/GVfs like Nemo; the system's dialog asks for passwords; nothing is mounted by root or written to fstab | Spec decision (stage 2) | Other GVfs schemes are refused (spec: no FTP or WebDAV) |
| Release and unmount (Alt-R) | Alt-Release unlogs a disk | On a removable disk or a share Alt-R asks whether to unmount too (Y both, N release only, Esc nothing); never by force | Spec | The drive is released before the unmount is tried; a busy mount stays mounted with a message |
| Shares in headers | Network drives show their paths | A share is shown as `smb://server/share/dir` / `sftp://user@host/dir` in the title, path line, DISK box, tree top and Browse; the file lists and messages of operations still show local paths | Spec | - |
| Quit (2.2, 2.5) | Q asks for confirmation | Q opens a confirmation, Y or Q confirms, anything else cancels | Identical behaviour wanted | One extra keypress if wrong |
| Treespec after Enter in a Normal File Window | Not described | Switches to the Directory Window and stays there | Guess | Differs from original if it behaves otherwise |
| Copy/Move direction of Ctrl and Alt (3.1.x) | Ctrl variants copy flat; Alt variants keep the folder structure | Ctrl = flat, Alt = keep structure (Full/Current/Relative paths) | Manual authority (the plan had them reversed) | Low |
| Conflict policies (3.1) | Includes a "diff" choice besides yes/no/older/never/rename | `Conflict::Diff` added; plain "Ask" never prompts inside the engine: such files stay tagged and are reported as conflicts | UI prompts per file are not built yet | Per-file prompts missing (see gaps) |
| Rename-on-conflict naming | Sequence starts at 2 | `name(2).ext` (not `name (1).ext`) | Manual authority | One constant |
| Copy/Move: new name first ("As:") | Copy and Move ask for an optional new name or mask before the destination | `Copy NAME as:` comes first, prefilled with the name (Ctrl and Alt forms: `*.*`) and selected (drawn inverse; the first printable key replaces it, Backspace/Delete clear it, other editing keys end the selection, Enter, Tab, F3 and history entries keep it; the same holds for R, Ctrl-R, the directory Rename and the Copy/Move `To:` line, where End or Right appends; not for Graft, Mirror, Compare, MakeDir, the filter/search lines or the archive extraction's `To:`); Enter keeps the names; text without wildcards is a fixed new name, otherwise a mask as for R; Tab changes the case of a single name; Esc cancels everything. TZreeWin refuses, before anything is written, a name that is empty, `.`, `..` or holds `/`, and, when names are changed, two files that would get the same path (`Cannot copy: two files would get the same name (PATH)`; for Alt with Full, Current or Relative only equal names in the same directory count; with unchanged names the second file of one name stays a conflict with Y/N, with D/O if the rule would replace the existing file (else it is skipped), is stored as `name(2).ext` with R and skipped with V, as before). An existing target under the new name stays untouched and tagged, as before. Alt-C/Alt-M into the source branch (equal to or inside it) is refused as before when the names are unchanged; with new names it is allowed unless a target path is its own source path (`Cannot copy: PATH is its own target`, checked only when the destination is in the source branch, otherwise such a file fails on its own); the file list is fixed at the start, so repeated runs add files linearly. A chain in one job (`a`→`b`, `b`→`c`) depends on the order: a source that has not had its turn is not replaced (conflict), one that has been handled can be | Order and mask rules follow the original (author's experience); the selected prefill is TZreeWin's own choice (before, R and `To:` appended to the prefill); the duplicate refusal is TZreeWin's own | One mask over many files can make equal names: a clear refusal beats a silent overwrite | Chains in one job: order-dependent |
| Move without replace | Move must not clobber a file that appears meanwhile | Atomic `renameat2(RENAME_NOREPLACE)` via a shared helper (new dependency `libc`, Linux/Unix only); hard link plus delete or copy plus delete only as fallback on EINVAL, ENOSYS, EXDEV | Atomic, keeps inode, owner and xattrs, avoids races and the hard-link protection of modern kernels | Unsafe-adjacent syscall code; fallback paths are less atomic |
| Split screen tags (1.8) | Each side has its own tags; sort order common by default ("Same") | Tags per side, copied when splitting, the other side's lost when unsplitting; sort order shared; spell-search strings shared (manual keeps them per side) | Manual over the plan | Shared spell search differs slightly |
| Tag storage | n/a | One tag bit per side on each file entry, selected by a tree-wide side marker | Tab is O(1) and tags follow a file through rename | A tag of the other side is lost when a file is overwritten |
| Archive keys (2.5, 2.6, Alt-F5 text) | F5 archive, Ctrl-F5 archive tagged, Alt-F5 opens an archive as a tree, a non-archive opens in the viewer | F5 / Ctrl-F5 pack; Shift-F5, Alt-F5 and Alt-Shift-F5 open the highlighted archive as a tree (Alt-F5 never reaches the program under GNOME/Mutter and Cinnamon); a non-archive highlighted file opens in the viewer. Immediate extraction (the earlier Shift-F5) and Ctrl-Shift-F5 are gone: a whole archive is extracted with C on the top of the tree, or B, tag all and Alt-C | The program's philosophy is Branch, tags and Alt-copy, so a whole-archive extract needs no key of its own | Different from the original in a visible way |
| Archive tree (2.5, Alt-F5 text) | An archive is gone through like a directory | The archive's tree replaces the disk tree while it is open (one tree, one window set; the real tree, its tags and the highlight are parked and come back exactly on Esc, in the Directory Window from any directory, File Window Esc Esc). Only Ctrl-H carries over; filter, sort and display changed inside stay inside. F3 reads the archive again keeping tags and place | Every window, tag, filter and sort works unchanged on a virtual tree; restoring is O(1) | Filter, sort and display do not carry back; an archive cannot be a Split Screen side (the split is parked while the archive is open, F8 and Tab are refused) |
| Archive tree content | Not specified | Directories that only occur in member names are made; names that would not be extracted are not shown and counted in the opening message (`N unsafe names not shown`); for a path with several members the last one wins, kind included (TAR semantics; counted); a directory beats a file of the same path (counted); names compare as bytes; links show as links, specials as FIFOs and are never extracted; encrypted members are shown and cannot be extracted, viewed or opened. Limits as the V listing: 100,000 entries (directories count), 16 MiB of names, 2 s, then `listing incomplete: ...` | What is shown is what extraction takes | Large archives show an incomplete tree; a name that is a file and a directory shows only the directory |
| Allowed commands in an archive | Not specified | A deny-by-default allow-list (an exhaustive `match`, no `_` arm): moving, windows, tagging, filter, sort, display, Ctrl-H, F3, statistics, F1, Q, and the extraction and member keys; everything else beeps with "Not available inside an archive" (including Ctrl-O, nested Shift-F5, F5 pack, Move, Delete, Rename, X, Edit, Compare, Treespec, Log) | The archive tree is not the disk; a disk command must never act on it | View and Open exist only for one member at a time |
| Extraction from an archive | Copy keys work on the archive tree | C (file), Ctrl-C (tagged, flat) and Alt-C (tagged with paths: Current or Relative, no Full), in the Directory Window C and Alt-C extract the highlighted directory with its branch (the top: the whole archive, named like the archive without its extension, `.d` appended if there is none). Same `To:`, Make-new-path and replace menu as Copy (but the default of this `To:` line is not selected: typing appends); C on a file asks `File exists ... Replace? (Y/N)`. Default destination: the opposite side's directory if the archive was opened from a Split Screen, else the previous destination, else the archive's directory. A background job on the real tree: exact members only, the last member of a path wins, unsafe names skipped and counted, links and special files never written, extracted members lose their tag, the destination is read again keeping tags; two tagged files of one name: the first is extracted, the other skipped | Gives the program's Branch / tag / Alt-copy philosophy to archives and distinguishes Current from Relative | A name clash among tagged files drops the later ones; Full paths are not offered |
| View and Open of an archive member (3.8, 2.5) | Not specified (the original views the file from the archive) | V and O / Alt-O make a private read-only copy by a job: regular file, not encrypted, at most 256 MiB, enough free space; a new mode 0700 directory under `$XDG_RUNTIME_DIR` (else the temp dir), write bits removed, execute bits kept (so the program question still applies). V shows it under `<archive>/<member>` and removes it when the viewer closes; a member that is an archive is shown as its listing (still a member, no hex editor); O keeps it until the archive is left or the program ends; a failed or stopped job removes it at once. Hex editing is refused (`Edit: not available for a member of an archive`) | A member cannot be read from the archive without extracting it; the copy must not be writable or visible to others | Quitting while V makes a copy waits for the aborted job; a hard abort leaves the directory; O copies show in the watched list |
| Archive type choice | Archiver is picked with letter keys | Tab / Shift-Tab cycles the type in the name prompt (by extension) | Letters would type into the line | Different keys |
| Archive formats | Several archivers | zip, tar (gz, xz, bz2), 7z; pure-Rust permissive libraries; no RAR | RAR code is non-free | RAR users cannot use it |
| Viewer (3.8) | Many modes and editing | Read-only except the hex editor (E in Hex mode: replaces bytes of the visible page in place, never changes the size, refuses a file that changed since it was read, no create/truncate, fsync); five display modes per manual; case-insensitive search by default; 8 KiB line cap; searches and indexing run in 8 ms resumable slices; memory-mapped files | Large files must open at once | Long lines are cut; see gaps |
| Archive listing in the viewer (3.8.7) | Member list is shown | Listing runs on the UI thread with a 2 s deadline, at most 100,000 entries and 16 MiB; names over 4096 bytes or 128 levels refused | Keep the UI responsive and bounded | Large archives show an incomplete listing |
| Extraction free space | Not specified | Stops with a message before free space falls under min(max(5 %, 1 GiB), 10 %) of the file system plus one block and one inode per entry, and free inodes under max(5 %, 10,000) | Protect the system disk | On small media at most 10 % stays reserved |
| TAR hard links, ZIP backslash names | Not specified | Hard link becomes a copy only if its target was written earlier in the run; ZIP names with `\` stay one file name | Safety and simplicity | Windows-made zips are flattened |
| Key case | Letters in menus are upper case | Shift is authoritative; Caps Lock does not turn `T` into spell search | Prompts get exactly what was typed | Differs on keyboards with odd Shift behaviour |
| Keypad | Numpad-5 centers | Only `KP_Begin` is Center; `KP_5` types `5` | NumLock semantics | Low |
| F3 (2.2, 2.5) | Re-reads the current branch or file list, keeps tags | Runs as a job like a file operation; an unlogged directory is not logged by it; a vanished current directory is replaced by the nearest one still there; in a Split Screen the other side's directories are read too; below the tree root a directory that became a symbolic link is not read through | Both sides should show the disk; a large branch must be abortable | A short busy screen |
| Hidden files | Windows has a Hidden attribute and its own commands for it | Ctrl-H hides names starting with `.` (a view setting, nothing is read again); revealed again for a start directory or Treespec target that is hidden; Esc in the Treespec takes that back | Linux convention | Unknown key for users of the original |
| Display formats (Alt-F) | Four formats, two of them in several columns | Three single-column formats: name/size/date, with attributes, long name; in narrow windows time, then size width, then date give way | Multi-column formats not built | Fewer files per screen than the original can show |
| Attributes shown | Read-only, Archive, System, Hidden | Unix type and permission bits as `ls -l` writes them | Linux | - |
| Attributes (2.2, 2.5, 2.6) | Sets the four Windows attribute flags with `+A-R` | Sets Unix permissions, octal or chmod notation; symbolic links are skipped; Ctrl-A untags what it changed, like the other tagged commands; no recursion into directories | Linux | The original may keep the tags |
| Browse Window (1.9) | Opened with F2 from command lines that take a path | The tree only (no disk or file lists), for the directory inputs and Treespec; what `+` and `*` read stays logged; a root raised with Backspace is lowered again on closing; `*` can be stopped with Esc; an unreadable directory is not read | The main display stays as it was | Where the original starts or what it keeps after closing may differ |
| Reading a directory again that cannot be listed | Not stated | What the tree knew of it stays (files, tags, subdirectories, logged state) and the error is reported; entries known to be gone still leave | Never lose tags to a permission or read error | - |
| Esc during a log | Not specified | Aborts the background log only in the Directory Window with no prompt open | Avoid cancelling by accident | Low |
| Start window | Not applicable | The window starts at 110x40 character cells | User decision | - |
| Collapsing (F5, F6) | F6 and F5 collapse and expand subdirectory levels without releasing them | F6 toggles the subdirectories of the current directory. F5 keeps the first level and collapses below it, unless the current directory or one of its subdirectories is collapsed already, then it expands those (levels collapsed further down stay so). The state belongs to the tree, so both sides of a split screen share it. Marks in the logged-state column: `·` logged, `:` not logged. `+`, `=`, `*`, M and every jump into a hidden branch open it; the Browse Window ignores collapsing; an inactive side whose directory gets hidden moves up to the collapsed one. Esc in the Treespec collapses again what typing opened; Enter and Shift-Esc keep it open | The toggle rule of F5 is a choice made here | The original may toggle differently |
| Ctrl-Up / Ctrl-Down (2.3) | Scroll a line, the highlighted entry stays highlighted until it reaches the top (Up) or bottom (Down) of the window | Ctrl-Up moves the list up, so the highlight travels to the top; Ctrl-Down the other way | Taken from the key descriptions of 2.3; still to be compared with the original | The direction may be the reverse |
| Ctrl-PgUp / Ctrl-PgDn | Highlighted entry to the bottom / top of the window, then a page at a time | The same; a page is also moved when an end of the list stops the entry from reaching the other edge | Otherwise the key would do nothing near the ends | Low |
| Shift-digit (2.2) | Shift with the keypad digits jumps to tenths of the list | Every digit that arrives with Shift (1 to 9) jumps, so on layouts whose top-row digits need Shift (AZERTY) they jump to tenths instead of spell-jumping | The key table ignores how a digit was typed | Digit spell search is not available there with the top row |
| Extension column | Extensions are aligned; the default extension length is 3 | Aligned column of 6 cells including the dot by default (2 to 24 with Shift-Left / Shift-Right); one step past the narrowest there is no column and names are shown whole. A cut extension ends in `→` like a cut name. In narrow windows the column shrinks. The width is kept in the settings file | User decision on the default | Shift-Home (back to the default) is not built |
| Extended Statistics (`/`, `?`) | Shows drive, file and Windows system figures; Ctrl-F3 refreshes automatically | Drive (path, file system, mount point, size, used, free), filter, files total / matching / tagged, logged directories, displayed files and average size. "Tagged" counts all tagged files of the drive, whether they match the filter or not. No Windows figures (clusters, sectors, system, display, login) and no Ctrl-F3 | Windows figures have no use here; the disk figures are asked for every second anyway | - |
| Tagging a branch | Not looked up | Ctrl-F7 / F8 / F9 tag, untag, invert the matching files of the current directory and everything below: collapsed directories included, unlogged and hidden ones not | User request | - |
| Filter from the highlighted file | Not looked up | Tab goes through `name.ext`, `name.*`, `*.ext`, `=s<size>`, `=YYYY-MM-DD` (the file's date in local time, as the list shows it), Shift-Tab backwards. So that the date suggestion reads back, the filter also takes dates as `YYYY-MM-DD` (four-digit year first, `-` `/` `.`); `M-D-Y` stays valid | User request | Forms and order may differ from the original |
| Search in tagged files (2.6) | Ctrl-S searches the tagged files and untags those without the string; ZIP directories can be searched too | No error dialog: unreadable files stay tagged and are counted in the result (also files that cannot be memory-mapped, that change size while being read, or that report no size but have content). No search of the ZIP directory: an archive is searched as its bytes. "Any case" covers every letter whose two cases have the same length in the encoding searched (`ä`/`Ä`, Greek, Cyrillic; not `ß`/`ẞ`), as in the viewer. Text is searched in the character set chosen with `C` / F7 (UTF-8, Latin-1, Windows-1252); there is no detection. The viewer then has the string | No dialog from the worker; one search engine for viewer and Ctrl-S | Umlauts are only found with the right character set chosen; compressed contents are not found |
| Watching an operation | Tagged operations are seen in the file list | The list stays and the highlight follows the file being handled; only Esc and Q work. ◆ goes as soon as a file is done; packing removes all marks at the end, as the archive is valid only then. Rename and attribute change of one file keep the tag; Ctrl-A untags what it changed. Directory commands and F3 keep the busy screen. The list is drawn from a copy of the tree | User request | The copy costs memory on very large trees |
| Empty File Windows | By default a File Window without files is left | Opening one (Enter, B, S, G) stays in the Directory Window with a message; after an operation on files a window left empty closes (both sides of a Split Screen). Not otherwise: a filter change, Backspace, Ctrl-`\`, a drive switch, Ctrl-H, Alt-R, a mount change, F3 or a relog can leave an empty File Window open | Rule limited to opening and operations | Differs if the original leaves the window in those cases too |
| Date filter and time zone | Dates in the filter, `TODAY` | Dates in the filter (`=2026-12-16`, `TODAY`, `TODAY-n`) compare the local date of each file, with its own summer or winter time, the same date the file list shows. A `TODAY` filter follows midnight: the GUI clock checks every second (not while a job runs or a prompt is open), reads the list again and says "New day: TODAY in the filter is now YYYY-MM-DD; the list has changed" (or that a Compare filter has ended). If a key press is the first to see the new day, only cursor and scroll keys still act; every other key is dropped so that nothing acts on yesterday's list | The list shows local times; the filter must agree with it (UTC would put files written late in the evening on the wrong day) | The filter text stays `=TODAY`; without a GUI clock (tests, other front ends) the change is seen at the next refresh or key |
| Open (O, Ctrl-O) on a program | The application belonging to the file starts; a program runs | A program asks first: "Run <name>?  Yes  No" (several tagged: "Run <n> programs?  Yes  No"); only Y starts it, N and Esc do not, other keys beep. A program is an executable file starting with `#!` or ELF, or a file the desktop would run instead of show (program types such as desktop entries, scripts, Windows programs, Java archives and AppImages, unless their application is the text editor; or any file whose application is an interpreter or launcher such as Wine, Java, Mono, .NET, Python, Perl, a shell, `gio` or `xdg-open`, also behind `env` or `flatpak run`). Other files of the same Open open at once; files without an application get the Open-with question after the Run question | Running a program by opening it is the most dangerous single key on Linux | One more key for programs; the recognition of desktop handlers is a heuristic (an unknown interpreter set as handler of a type that is not a program type is not caught) |
| Starting programs | Not stated | Every program TZreeWin starts (`/bin/sh` for X, terminal, editor, compare program, Open with, PDF viewer, programs run by O) is looked up in the absolute `PATH` entries only and started by its absolute path; empty, `.` and relative entries are skipped. A relative path with `/` (`./x`, `bin/x`, `~/x`) in the config or at Open with is refused: "a relative path is not started; give the full path". Started programs, also desktop applications started through GIO, get a `PATH` of the absolute entries only (none: `/usr/local/bin:/usr/bin:/bin`) | A program of the same name in the browsed folder must never start by accident | A `PATH` entry `~` or `~/...` is taken in `HOME` (an absolute one; else dropped); `~` is not expanded in config paths; GLib before 2.76 resolves a desktop entry's program with TZreeWin's own `PATH` |
| Files changed since the listing | Not stated | Delete, Move and Rename of files compare device, inode, type, size and modification time with the listing; a file that differs stays tagged and untouched with "changed since it was logged, left alone (F3 reads it again)". Copy does not refuse: it copies the file as it is now. The file's directory is reached from the top of its drive without following a symbolic link that was not there when it was listed; the destination typed by the user may go through a link, subdirectories made below it by Alt-Copy / Alt-Move may not | Another program may replace or rewrite a file after it was read | On vfat, exFAT, CIFS/SMB and FUSE another inode number counts as the same file when type, size and time agree (those file systems make inode numbers up); times are compared at whole seconds when one side has none; a change of permissions alone is not a change; needs `/proc` (without the mount list `/proc/self/mountinfo` every writing command except saving in the hex editor refuses) |
| Ctrl menus | - | The bottom lines shown while Ctrl is held are condensed ("Tagged:" followed by the verbs, `B/S/G tagged`, `T/U all`) to fit 80 columns | The new keys needed the room | Terser than before |

## 2. Known gaps and deferred features

- Older and Diff never replace a file with a symbolic link or a link with a
  file (their times cannot be compared); such files are reported as
  conflicts and stay tagged.
- Tree outlining: `+`, `=`, `*`, `-`, `_` and Enter on an unlogged directory
  work, and F5/F6 collapse without releasing. Shift-Numpad-minus, the Alt-Log
  level options and the start-up configuration (log depth) are not done. Branch,
  Showall and tree-wide operations cover logged directories only, as in the
  original.
- Directory operations: make, rename, delete, prune, graft and mirror work
  (task 8b). Not built: Alt-Prune's options (keep the files of the directory, delete only empty
  directories, other confirmation words, recycle bin), Ctrl-Del style
  choices and Alt-Copy/Alt-Move applied to directories.
- A graft to another file system copies data, permissions and modification
  times; it does not keep the owner, extended attributes (and ACLs), hard
  links (they become separate files), the times of symbolic links or
  setuid/setgid/sticky bits of files.
- Rename: not there are `%v` (volume name) in a colon pair, F5 "previous
  name" and "Rename protection". A case-only rename on
  a case-insensitive file system (vfat) is reported as a conflict.
- Rename, Linux-specific: a single file whose name already has a colon
  (times in names) is renamed to the typed text as it is, unless the text
  has `* ? / < > " |`; the colons would otherwise start number or date pairs.
- Scrolling the directory list with Ctrl-Up/Down and Ctrl-PgUp/PgDn from
  inside the Treespec line is not built.
- Not planned (decisions of the user): the Mirror sync modes (F8, one way
  with deletion, two way); logging and unlogging while navigating
  (Ctrl-Left/Right, Ctrl-Backspace); per-file "File exists" prompts (All/Older/neVer,
  and Mirror's "Prompt" replace option), so an existing target stays tagged
  and is counted as a conflict; the F5/F6 attribute choices of Copy, Move
  and Mirror.
- Ctrl-V (view tagged files).
- Viewer: editing with the configured editor (E, Alt-E), Gather, Charset, auto-scroll, eXecute,
  Autoview, F4/F5 clipboard copy covers only the current line chunk of very
  long lines; a file replaced by rename while open is not noticed.
- Split screen: Shift-F8 swap and statistics panels, Ctrl-F6 merge tags, the
  "Same/Diff" sort and Tab-swap options.
- Archives: a nested archive as a tree, an archive on one side of a Split
  Screen, changing or appending to an archive, RAR (no free
  library), a pax `linkpath` and `path`/`mtime` in a global pax header (ignored), TAR
  members of types 1 to 6 with data but without a pax `size` (usually an error;
  after a block of zeros the following members are missing), the sparse format
  of star and very fragmented pax sparse files (GNU sparse
  files in other TAR formats are listed and skipped, not unpacked), times before 1970 in a written TAR (they
  become 1970-01-01), the year of a ZIP's DOS time outside 1980 to 2107 (set to
  those limits); truncated plain TAR files at a member boundary are not detected.
- Colors (3.7.8): one scheme with the areas of the Ctrl-F10 screen. Not as
  in the original: no colors per Browse Window, menu (F9) or spinner, tag
  colors are the same in all windows, no ZCOLORS.INI colorization by file
  type, no export. Most areas inherit what lies below, so the delivered look
  needs one background only.
- Mouse is not supported. Windows-specific functions (drives, ZAAP,
  shortcuts, printing and similar) are out of scope.
- Input histories (filter, Treespec, spell, destinations, rename, new names of
  Copy and Move, viewer
  search) are kept in `~/.config/tzreewin/history/` (XDG_CONFIG_HOME), one
  file per list, mode 0600, written on every change; marks and bookmarks are
  in `<list>.marks` beside it. The history window of 3.6 is there with marks
  and bookmarks; its search (`/`, Shift-A-Z), Left/Right filtering and
  Alt-Left/Right sorting are not done, and `+` adds to the end of the line,
  not at the cursor. The viewer's search line keeps the plain Up/Down
  history without a window (the Ctrl-S line of a File Window, which shares
  that history, has the window). Entries with a
  non-UTF-8 name are not stored (within a session they keep their exact
  path). With several instances, the last change of a list wins.
- Alt-F5 (open an archive as a tree) is taken by GNOME/Mutter (it
  un-maximizes the window) and never reaches the program there; Shift-F5
  (also Alt-Shift-F5) does the same and works everywhere.
- eXecute (X, Alt-X) and Alt-T: the command line goes to `/bin/sh -c`
  unchanged, as the user typed it, with the cleaned `PATH` (absolute entries
  only, see the rulings); there is no Batch parameter or environment expansion
  of the original. Without a terminal the output is discarded. A terminal
  started from a terminal-less launcher is looked up in the config, `$TERMINAL`,
  the desktop setting and a list of known ones; the options for directory and
  command are known for the common terminals only.
- Performance notes: relogging is incremental, but sorting still costs about
  190 ms per 200,000 files on a rebuild; per-key work in the Directory Window
  grows with the number of directories.

- Drives: Ctrl-L, Alt-L, the Log options, marking several volumes and the
  free space in the L list are not built; L in the Browse Window only works
  on mount points. After an internal error only the current drive is
  logged again. The volume list, mounting and unmounting work only in the
  GTK build (GIO); without it the list offers drives and history only and
  a mount fails with a message.
- Network drives: still read synchronously on the UI thread (and so able to
  hang on a server that stopped answering): Treespec on a share (the
  levels it needs are queued for the background and are missing until
  read; raising a drive root below a share's top reads the parent at
  once), the Browse Window's `*` beyond one level, opening the viewer on a
  file of a share, Tab completion and the "make new path?" check of
  Copy/Move/Graft destinations on a share, the file refresh when the
  window gets the focus back (files handed to an editor), the start
  directory given on the command line, and the GIO calls that ask GVfs for
  the local path of a mount (local D-Bus, not the server). File operations,
  F3, logs and the free-space display run in the background.
- A share mounted again under the same GVfs directory is noticed only if
  GIO reports it (the GTK build): without GIO no share has an identity, so
  only its directory is a boundary.

## 3. Design decisions with safety impact

- No-replace move: `renameat2` with `RENAME_NOREPLACE` (see rulings); a file
  that appears at the target between check and move is never overwritten.
- Move by copy (to another file system, or where neither `RENAME_NOREPLACE`
  nor hard links work) removes a source only after its copy is on the disk
  and only while the source is still the file that was copied (device,
  inode, type, size, mtime, and ctime for a file with one name). Copies to
  another file system wait and are flushed together: one `syncfs` per
  destination file system after 1000 files or 256 MiB and at the end of the
  run, also after Esc; the status line shows "Writing to disk: <dir> ...",
  which cannot be aborted. On FUSE destinations (ntfs-3g, sshfs, exfat-fuse),
  which `syncfs` does not reach, and on the source's own file system each
  copy is flushed with `fsync` (file, then directory; a directory that
  refuses `fsync` is accepted on FUSE and synced with `syncfs` elsewhere) and
  its source removed at once; the status line shows "Writing to disk" for
  each of them. A
  failed flush keeps every source it concerns, tagged, with "source kept:
  the copy could not be written to the disk ..."; a copy that replaced
  nothing is removed again, one that replaced a file stays and is reported
  as possibly incomplete. Rename by copy flushes the same way, file by file.
  Copy, Mirror and extraction do not flush. Before Linux 5.8 `syncfs` does
  not report write-back errors.
- Files of Copy, Move, Delete and Rename are reached through their directory
  opened from the drive top without following links (by descriptor and
  name: `*at` calls on the opened directory); every later step is on that
  directory. Delete, Move and Rename refuse a
  file that is not what the listing says (see the rulings). A short window
  stays between the last check and the `unlink` / `rename` in that
  directory.
- Copies (and moves across filesystems) are written to a temporary file
  `.tzw-copy-<pid>-<n>` in the destination directory and take their final
  name only when complete (`rename` when replacing, `RENAME_NOREPLACE`
  otherwise); an aborted copy leaves no partial file under the real name and
  the temporary file is removed. The source is opened once and must still be
  the planned regular file. Copies never keep setuid/setgid bits.
- Same-file detection: copy, move and archive packing compare device and
  inode (also through symbolic links) so a file is never copied onto itself
  or packed into itself.
- FIFO and device files are refused as sources instead of blocking the
  program; symbolic links are copied as links and a copy onto a link of its
  own chain is guarded.
- Stale drafts: a prompt is tied to the tree generation and to the file
  names it was drawn from. When the confirming key is pressed the references
  are checked again; a relog while a prompt is open cancels the command.
- Directory operations work on directory descriptors and never follow a
  symbolic link below the tree root. A prompt is tied to the directory it was
  opened for (tree id, name, device and inode) and re-checked on every
  confirming key and again when the job runs.
- Prune removes entry by entry (`unlinkat`), only enters the directory it
  just looked at, and uses `openat2(RESOLVE_NO_XDEV)` so that not even a bind
  mount is entered. A directory on another device than its parent (a btrfs
  subvolume or snapshot) is not entered either, so it can be neither pruned
  nor grafted. It refuses `/`, `$HOME` and its ancestors (by device and
  inode).
- Graft and mirror detect a destination inside the source by device and
  inode, not by the spelling of the path, and check every directory they
  open. A graft across file systems never deletes recursively: only entries
  it copied, each only if size, times and inode are unchanged, after the copy
  was checked and `syncfs` succeeded.
- A graft or mirror destination with `..` after a level that does not exist
  yet is refused, as making the earlier levels would leave stray directories.
- Mirror never exchanges a file and a symbolic link except under "Always":
  their times and sizes cannot be compared.
- Nesting deeper than 256 levels is left alone with a message.
- The bind mount cases are tested by `dirops_mount` tests that are ignored by
  default: `unshare -rm cargo test -p tzw-core --test dirops_mount -- --ignored`.
- Mount points: the mount list is read again before `+`, `*`, Enter on an
  unlogged directory, L, F3 and every directory command, and once more by
  the job itself before it touches anything. A mount point is never renamed,
  deleted, pruned or grafted, and a branch holding one is never renamed,
  pruned or grafted (refused before anything happens, in addition to the
  `RESOLVE_NO_XDEV` walks above). A log never reads a mount point's content
  into the drive around it, so the same directory is never in two drives.
- A mount is identified by mount id, device, mounted directory, filesystem
  type and, where `statx` gives it (Linux 6.8 on), the mount id that is
  never reused; that last one is not asked of network and FUSE
  filesystems, which might not answer, and `statx` never triggers an
  automount. A mount that appears, goes or is replaced drops everything read
  at, below or above it, tags included, and releases drives whose top lies
  there (the last drive stays, emptied and read again one level); a message
  says what was dropped. Every writing job (delete, move, copy, rename,
  chmod, pack, extract, directory commands) reads the mount list when it
  runs and refuses if a mount at, below or above its sources or
  destination changed; a change seen while a question is open cancels the
  question only if it concerns the current directory or what the question
  refers to. A background log result is discarded if the mounts at, above
  or below its directory differ from those it started with (also when the
  App read the change before the log ended), and a file operation's tree is
  checked against the mount list when it comes back. Tested with injected lists and, ignored by default, real bind
  and tmpfs mounts (`dirops_mount`).
- A drive's log refused because another job runs is started when that job
  ends, also when that job's worker died. If a file operation's worker were lost, the tree is rebuilt with all
  drives, the current one relogged, the others logged one level after it.
- Alt-R asks before releasing a drive that holds tagged files. A background
  log whose drive was released meanwhile is discarded.
- GVfs shares: every directory directly below a `fuse.gvfsd-fuse` mount is
  a mount point (a boundary) even when GIO has not named it yet; GIO's
  mounts give each share an identity (a number per GIO mount object, new
  for a share mounted again, so a remount is a change: what was read of
  it is dropped and writing operations given before refuse). When the
  identity cannot be known, the share is dropped and read again rather
  than trusted.
- In an address an `@` normally belongs to the path when it comes after the
  first `/` (`smb://server/share/@eaDir`). If a password was typed, the user
  info ends at the last `@`; write an `@` in the path as `%40` then.
- Alt-R offers to unmount only if no other drive lies on that share or
  stick. Noticing that something is busy is partial: the system refuses for
  open files on a share, not for a shell or program whose current directory
  is there.
- Esc during the log of a share drops the log at once; a read hung on a dead
  server is left to end by itself.
- Passwords typed into an address are handed to the first password
  question of that mount and dropped; history, settings, messages, headers
  and the debug output of effects never contain them. Unmounting passes no
  mount operation, so the system cannot offer "unmount anyway".
- Tags are per-entry side bits, so a tag cannot point to the wrong file after
  an insert or removal.
- Archive extraction: every file is created relative to an opened directory
  descriptor (`openat`) with `O_NOFOLLOW` and `O_EXCL` (or the chosen
  no-replace policy); `..`, absolute names, drive prefixes and over-long
  names are refused (skipped and counted when extracting from the archive
  tree, which also shows only the safe ones); symbolic links and special
  files are never created; free-space and inode headroom is checked before
  and while writing. The selection is exact (a file is one member, a
  directory its branch), the last member of a path wins, and the archive is
  read twice, and the archive file's identity (device, inode, type, size,
  mtime) is compared with the one taken at opening / F3 before every
  extraction and member view: a changed archive is refused. An open archive never touches
  the disk (its commands are an allow-list), and the private copies of
  members (V, O) are mode 0700, read-only, at most 256 MiB and removed.
- Internal errors: a panic while handling a key, polling a job or drawing
  is caught on the UI thread; the program shows "Internal error ... state
  reset", closes the viewer and any prompt, and relogs the tree (tags are
  cleared) instead of vanishing. Every panic is also written to stderr and
  appended to `$XDG_STATE_HOME/tzreewin/crash.log` (default
  `~/.local/state/tzreewin/crash.log`, mode 0600).
- Viewer SIGBUS handler: files are memory-mapped, so a file truncated by
  another process would kill the program. A process-wide handler (unsafe
  code, 256 slots, refuses to open a file when full, reacts only to
  `BUS_ADRERR`) turns that into a message. Replacing the mapping by a
  `pread`-based source, which would remove the unsafe code, is deferred.
- Viewer hex editor: the write handle comes from the viewed path (links
  followed, no create, no truncate, `O_PATH` check first so no FIFO or device
  is opened) and must be the file that was read (device, inode, type, size
  and time of the open read handle; the original bytes are read back before
  writing). Only runs of changed bytes are written (`pwrite`), then `fsync`.
  Writing in place changes all hard-link names; the tree re-reads only the
  viewed name and its link target. Closing the window drops unsaved edits.

## 4. Open issues for the all-day test

The GUI has never been checked by a human; all behaviour was verified through
unit and headless tests only. Please try, in a real window:

- Tree and display: F6 and F5 (marks `·` and `:`), Shift-Up/Down and
  Shift-PgUp/PgDn, Ctrl-Up/Down and Ctrl-PgUp/PgDn (compare the direction
  with the original), Numpad-5 and Shift-Numpad-1..9 with NumLock off,
  Shift-Left/Right for the extension column, `/` with `<` `>` on several
  drives, the start size of 110x40 on your screen.
- Start with a directory (`cargo run -p tzreewin -- DIR`), log it (`+`, `*`, `-`), navigate
  with the cursor keys, Left/Right/Tab/Backspace, and the window changes
  (Enter, B, S, G, Esc). Check that fonts, scaling and redraw look right.
- Tag with T/U, Ctrl-T/U, Alt-T/U, by filter (`F`), Tags-Only mode.
- Branch tags: Ctrl-F7, F8, F9 on a directory with collapsed and unlogged
  subdirectories (check that the desktop passes these keys on).
- Filter suggestions: F, then Tab and Shift-Tab on files with blanks,
  brackets or a leading `-` in the name; Enter must keep the file listed.
- Ctrl-S on tagged files: text, hex, Unicode, F2, F5 and F6; a large set
  with Esc; an unreadable file; `+` in the viewer afterwards.
- Watch copy, move, delete, rename, pack, extract and attributes on many
  tagged files: the highlight and ◆ should move without flicker, the
  progress line stay readable, Esc and Q work, also in a Split Screen.
- Empty windows: Enter on an empty directory, delete or move all files of a
  window, untag everything by Ctrl-S in Tags-Only mode.
- The bottom lines with Ctrl held at 80 columns.
- German keyboard: AltGr+ß for backslash (Treespec), `<` `>`, `;`, `|`, dead
  keys, Caps Lock, NumLock on and off.
- Tree-wide copy and move with Ctrl and Alt variants, the `To:` prompt, its
  history and Tab list, conflicts, Esc to abort, delete, rename masks.
- Directory commands on scratch data first: M, R, D, Alt-P (check the prompt
  at a narrow window), Alt-G within one and to another disk, Alt-M with F4.
- Pack (F5, Ctrl-F5) and open (Shift-F5) with zip, tar.gz, 7z; extract with
  C, Ctrl-C and Alt-C (Current and Relative), branches from the Directory
  Window, V and O of a member; extraction into a nearly full file system.
- Viewer: open a very large file, all five modes, search (also while
  searching a huge file), bookmarks, Line mode, archive member list.
- Split screen: F8, Tab, separate directories, filters and tags, copy to
  the other side, unsplit.
- Drives: L of a USB stick and of a directory on another disk, `<` `>` with
  both sides of a split screen on different drives, copy and move between
  them, Global, Alt-R with tagged files; a mount point inside a drive (`»`),
  `+` on it, a stick mounted or unmounted while logged.
- Drives, stage 2 (only tried against fakes so far): the L list with a
  stick plugged in and not mounted (Enter mounts it), a share mounted in
  Nemo appearing in the list, `smb://` to a test share with and without a
  password in the address (password dialog: Tab, Enter, Esc), `sftp://`
  with a key and with a password, Esc while mounting, `+` on a share
  directory, the share unmounted in Nemo while logged (drive dropped),
  Alt-R Y on a share with a file open elsewhere (busy message), copy
  between a local drive and a share, a server switched off while a share
  is logged (the window must stay usable).
- Anything that feels slower than the original on a large tree, and any
  deviation from the manual; note it here as an issue.

## Delete questions, rename preview, case change, New date

- Ctrl-D with the per-file questions on (the default; F4 in the first prompt
  toggles it for the rest of the session) asks all questions before the job
  starts. Y approves this file, N skips it, A approves it and all the rest,
  Esc cancels the whole command. Nothing is deleted until the last answer; a
  file replaced or rewritten meanwhile is not deleted: it stays tagged and
  the result message says "changed since it was logged".
  A relog during the questions cancels the command.
- The rename preview (F4 in the Rename prompt, off for each new rename) asks
  the same way, `old -> new`, only for files whose name changes. If no name
  changes the message is "Name unchanged".
- Tab / Ctrl-Tab in the Rename prompt of a single file or directory cycle
  the case of the name / the extension: ALL UPPER, lower, Word Caps, then the
  original. The cycle always starts at ALL UPPER and is worked out from the
  original text again, so it does not pile up; text typed or taken from the
  history in between becomes the new original. A tagged rename ignores Tab.
  A name that is not valid UTF-8 beeps.
- New date (N, Ctrl-N) works in local time. The creation time cannot be set on
  Linux, so only the written and the accessed time are offered. Symbolic links
  are never followed or changed. An empty line is an error ("no date given"),
  not a silent close. F8 (the other side's time) and F6 / Tab work in set
  mode only; Tab uses the time F7 chose.
- Increment (Ctrl-N, F9): the k-th tagged file in list order, counting from
  0, gets start + k x step; a blank start is the file's own time and a missing
  step is zero.
- Enter in set mode on the time the single target already has (the
  unchanged prefill, or Tab) closes with "Date unchanged" and changes
  nothing: setting it would drop the fractions of a second the line cannot
  show. For the tagged files (Ctrl-N) the prefill is the first file's time,
  and Enter sets all of them to it.
- Limits: the line drops fractions of a second, so a time set from it (also
  the first file's time for the tagged files) loses them, and in the
  repeated hour when summer time ends the round trip may pick the other
  moment. A time outside what the file system holds may be clamped by the
  kernel without an error; this is not detected. N is not in the bottom menu
  lines.

## Compare (C, Alt-C, Alt-D, J, Ctrl-J, Alt-J)

- Existing tags stay: a compare only adds tags, it never untags. Esc while
  the job runs changes no tag.
- The options chosen in the compare menus (and the case setting) last for
  the session. Case is sensitive by default.
- Binary combines with the other options: with a name or size option it is
  "and" (only matches of that option are read and compared); alone it is
  "or" over all pairs of the same name.
- Time tolerance: `compare_ignore_1h` means exactly 3600 s apart; only with
  `compare_ignore_2s` also on is it 3600 s +/- 2 s.
- A file that cannot be read counts as different and is not reported.
- The manual's Alt-F4 (compare filter) is `Alt-D` here, as Cinnamon and
  GNOME take Alt-F4. In a Normal File Window `Alt-D` is `C` for the current
  directory.
- In the Global window the scope options (across drives, matching paths)
  only make a difference with several drives logged.
- The compare filter survives a Delete (the files left stay listed) and ends
  with every other file operation or rebuild of the list. In a Split Screen
  a filter on one side also ends when the other side runs a job that
  invalidates the inactive side's list.
- The siZe tolerance chains neighbours: a file is kept if another listed
  file is within the tolerance of it, so with tolerance 50 the sizes 100,
  150 and 200 are all kept, although 100 and 200 are 100 apart.
- The Content filter opens only regular files: FIFOs, devices and sockets
  (0 bytes for lstat) are left out even when 0-byte files are included.
- The Content filter reads each file a few times at most: size, the first
  4 KiB, a hash, then a byte compare of what is still equal.
- `J`: if neither `compare` nor a found program is available, `diff -u` runs
  in the terminal. Unbalanced quotes in `compare =` make the key be ignored,
  so the search is used. The `J compare` entry shows in the menu line only
  where it fits (wide windows).
- Not built: JFC in the "file exists" prompt, TFC parameters.

## Status messages

A status message (for example "No tagged files match the filter") is shown at the bottom of the statistics panel in the right-hand column, wrapped to its width, so the first menu line stays visible. Where the panel has no spare rows (small windows such as 80x24), in a Split Screen, and in the other full-screen views, the message keeps the first menu line as before.

At the start the statistics panel says where the help is ("F1 opens the help, inside a command the matching section"); the first status message replaces it. "N New date" is the last item of the directory window's first menu line and of the Ctrl file menu, and the item before "J compare" in the file window's second line, so it shows in windows of about 110 columns and wider.
