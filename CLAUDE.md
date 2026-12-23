# TZreeWin: notes for Claude Code

TZreeWin is a free, keyboard-driven file manager for Linux (Rust, GTK 4), an
independent reimplementation ("Nachbau") of the Windows file manager ZTreeWin.
Public repository: broedschroed/TZreeWin on GitHub, website on GitHub Pages
(`site/` German, `site/en/` English). The user speaks German: reply in German,
address them as "du". Code, comments, commit messages, README, site/en are English;
manual, site and README.de are German with an English counterpart each.

## Layout

- `crates/tzw-core` – everything without a window: tree, file operations
  (`dirops/`), viewer model, archive tree, tags, filters, `App` state machine.
- `crates/tzw-ui` – rendering onto a text grid (`render/`), key handling, GTK
  window (`gtk/`, cargo feature `gtk`), embedded console editor (VTE, feature
  `embedded-editor`, Linux only; on macOS `E` with `editor = internal` answers "This build has no embedded
  editor"), manual access (`manual.rs`), settings, and the
  system-specific places (`platform/`).
- `crates/tzw-archive` – zip, tar(.gz/.xz/.bz2), 7z reading and safe extraction.
- `crates/tzw-sys` – the system-call layer (libc only): directory descriptors and names
  (`Dir`, `Loc`: the file commands act by descriptor and name, never by `/proc` paths),
  no-replace renames, flush/fs-kind queries, mount table, free space, errno, the chmod/date
  target handle (`target`), the hex editor's write open (`write_open`), the viewer's SIGBUS
  backstop (`sigbus`) and the archive opens (`at`). One `imp` module per system (Linux and
  macOS, `cfg(target_os)`); new
  system-call code belongs here. `/proc/self/fd` appears only inside tzw-sys (outside tests: `target`,
  `write_open`: an O_PATH handle cannot be chmod'ed, utimes'ed or reopened otherwise).
- `crates/tzreewin` – the binary. `packaging/` – .deb, installer, checkers and
  smoke scripts. `docs/` – manuals (`handbuch/`, German + English .fodt → PDF),
  `keymap-v1.md`, `behaviour-notes.md`, `safety-survey.md` / `.en.md`.

## Build and check

- `cargo build`, `cargo test --workspace` (about 1550 tests, 16 ignored),
  `cargo fmt --check`, `cargo clippy --workspace --all-targets` (no warnings).
- `bash packaging/site-check.sh` (website DE↔EN pairing, footers, PDFs, version),
  `bash packaging/site-check-test.sh` (mutation tests of the checker),
  `python3 packaging/survey2html.py --check` (safety survey pages),
  `bash packaging/deb.sh` / `deb-check.sh` (Debian package, reproducible).
- Smoke scripts (`editor-smoke.sh`, `hexedit-smoke.sh`, `archive-smoke.sh`) run the
  real program in Xephyr display :97 with xdotool; they refuse if :97 is taken.
- Manual: `docs/handbuch/*.fodt` → PDF by `packaging/handbuch.sh` (needs LibreOffice
  and python3-uno); PDFs are committed and built into the program (F1, `ctx-…`
  anchors; test `crates/tzw-ui/tests/manual.rs`). F1 opens the German or English
  manual by locale (`manual = de|en` in `~/.config/tzreewin/config`).
- Config: `~/.config/tzreewin/config` is hand-edited and never written by the
  program; `settings` is written by the program.

## Rules that hold for this project

- **Provenance, fixed wording:** German „Clean-Room nach dem Handbuch, einigen
  Screenshots und meiner Erfahrung als langjähriger Nutzer, ohne verfügbares
  Programm, ohne Code oder Grafiken des Originals“; English "Clean-room
  implementation based on the manual, a few screenshots and my own experience as
  a long-time user, without access to the program and without code or graphics of
  the original." Never say "Plagiat", never claim the original was observed or run.
  Command names and short messages follow the original; text and code never.
- Never read, copy or commit text of the original's help file (`ZTW.HLP`,
  git-ignored), no screenshots of the original.
- Never commit `resume.txt`, `ZTW.HLP`, `docs/superpowers/`, `.superpowers/`
  (all git-ignored; never `git add -f`). No private data (names, mail addresses)
  in files, commits or requests to outside services.
- **Never push, tag, publish a release or change repository settings without the
  user's explicit word.** A release means: version bump in all places
  (`git show --stat 3178d17` shows them), fresh `bash packaging/deb.sh`, push
  main, tag `vX.Y.Z`, `gh release create` with the .deb and bilingual notes
  (SHA-256 included), check the Pages run.
- Safety is the selling point: every protection claimed in
  `docs/safety-survey*.md` needs real code lines and tests; re-verify the file:line
  references whenever the cited files change. German and English texts keep the
  same meaning; the site checker compares them.
- Commit messages: conventional style (`feat:`, `fix:`, `docs:`, `chore:`), ending
  with the `Co-Authored-By` line the session asks for.
- Work on feature branches; each task gets an independent review before merging.
  Merge only after the user agrees.
- Temporary files go into a scratch directory, never into the repository; stop
  only processes you started.

## Platform note

TZreeWin runs on Linux (GTK 4, `/proc/self/mountinfo`, `O_PATH`, `openat2`, `renameat2`,
`statx`, `syncfs`) and on macOS (GTK 4 from Homebrew; `getfsstat`, `renameatx_np`,
`F_FULLFSYNC`, no `O_PATH`/`openat2`). The system-specific code sits in two places:
`crates/tzw-sys` (system calls: directory descriptors and names, renames, mounts, free
space, chmod/date targets, hex-editor write open, SIGBUS backstop, archive opens; one `imp`
module per system) and `crates/tzw-ui/src/platform/` (XDG directories, system language,
executable magic numbers (ELF or Mach-O), runner/compare/terminal/program-type lists,
desktop terminal setting, key normalisation, default font). `vte4` is a Linux-only
dependency and the embedded editor is compiled under
`cfg(all(feature = "embedded-editor", target_os = "linux"))`.

What was verified on macOS: the author installed it with Homebrew and ran it on an Intel Mac
and an Apple Silicon Mac, and a `cargo test` run on a Mac is recorded in the safety survey
(reported, not re-run here). There is no macOS CI (GitHub's macOS runners were not available), so
nothing on macOS is tested automatically. The macOS differences in the safety survey come
from reading the code, not from tests on a Mac. New system-specific code belongs into one
of the two places above.
