// SPDX-License-Identifier: GPL-3.0-or-later

//! Carrying out Open and Edit: what gets started, with which arguments.

use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use tzw_core::app::{App, Effect, LaunchKind, LaunchRequest};
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_ui::launch::{
    editor_end_message, editor_file_arg, editor_kind, jump_args, resolve_internal_editor,
    split_command, Config, EditorKind, EmbeddedError, LaunchError, Launcher,
};
use tzw_ui::manual::Language;
use tzw_ui::render::RenderCtx;
use tzw_ui::session::Session;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Call {
    Spawn(OsString, Vec<OsString>, PathBuf),
    Open(PathBuf),
    Edit(Vec<PathBuf>),
    Embedded(Vec<OsString>, PathBuf),
}

struct Fake {
    calls: Rc<RefCell<Vec<Call>>>,
    /// Files with this extension have no application.
    unknown: &'static str,
    /// The desktop's PDF viewer (desktop entry id).
    viewer: Option<&'static str>,
    /// Installed programs: name and where.
    programs: Vec<(&'static str, PathBuf)>,
    /// `$VISUAL` and `$EDITOR`.
    env: (Option<&'static str>, Option<&'static str>),
    /// Embedded editors are supported.
    embedded: bool,
}

/// Files with this extension are run by the desktop's application.
const DESKTOP_RUNS: &str = "desktop";

impl Launcher for Fake {
    fn spawn(&mut self, program: &OsStr, args: &[OsString], dir: &Path) -> io::Result<()> {
        if program == "missing" {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        let call = Call::Spawn(program.to_owned(), args.to_vec(), dir.to_path_buf());
        self.calls.borrow_mut().push(call);
        Ok(())
    }

    fn open(&mut self, file: &Path) -> Result<(), LaunchError> {
        if file.extension() == Some(OsStr::new(self.unknown)) {
            return Err(LaunchError::NoApplication);
        }
        self.calls.borrow_mut().push(Call::Open(file.to_path_buf()));
        Ok(())
    }

    fn edit(&mut self, files: &[PathBuf]) -> Result<(), LaunchError> {
        self.calls.borrow_mut().push(Call::Edit(files.to_vec()));
        Ok(())
    }

    fn embedded(&mut self, argv: Vec<OsString>, dir: &Path) -> Result<(), EmbeddedError> {
        if !self.embedded {
            return Err(EmbeddedError::Unsupported);
        }
        let call = Call::Embedded(argv, dir.to_path_buf());
        self.calls.borrow_mut().push(call);
        Ok(())
    }

    fn editor_env(&self) -> (Option<String>, Option<String>) {
        (self.env.0.map(String::from), self.env.1.map(String::from))
    }

    fn terminal(&mut self, config: &Config) -> Option<Vec<String>> {
        config.terminal.clone()
    }

    fn find_program(&self, name: &str) -> Option<PathBuf> {
        let found = self.programs.iter().find(|(n, _)| *n == name);
        found.map(|(_, p)| p.clone())
    }

    fn pdf_viewer(&mut self) -> Option<String> {
        self.viewer.map(String::from)
    }

    fn open_document(&mut self, file: &Path) -> Result<(), LaunchError> {
        let name = file.file_name().unwrap().to_string_lossy();
        if file.extension() == Some(OsStr::new(DESKTOP_RUNS)) || name.contains(".run.") {
            return Err(LaunchError::WouldRun);
        }
        self.open(file)
    }
}

fn session(root: &Path, config: &str) -> (Session, Rc<RefCell<Vec<Call>>>) {
    session_with(root, config, None, Vec::new())
}

fn session_with(
    root: &Path,
    config: &str,
    viewer: Option<&'static str>,
    programs: Vec<(&'static str, PathBuf)>,
) -> (Session, Rc<RefCell<Vec<Call>>>) {
    let mut tree = Tree::new(root.to_path_buf());
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        false,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    let mut s = Session::new(App::new(tree));
    let calls = Rc::new(RefCell::new(Vec::new()));
    s.set_launcher(Box::new(Fake {
        calls: calls.clone(),
        unknown: "zzz",
        viewer,
        programs,
        env: (None, None),
        embedded: false,
    }));
    s.set_config(Config::parse(config));
    s.handle_key(Key::plain(KeyCode::Enter));
    (s, calls)
}

/// A session whose launcher has an embedded editor (`embedded`), the given
/// `$VISUAL` / `$EDITOR` and the programs `names` installed in /usr/bin.
fn session_embedded(
    root: &Path,
    config: &str,
    env: (Option<&'static str>, Option<&'static str>),
    names: &[&'static str],
    embedded: bool,
) -> (Session, Rc<RefCell<Vec<Call>>>) {
    let programs = names
        .iter()
        .map(|n| (*n, PathBuf::from("/usr/bin").join(n)))
        .collect();
    let (mut s, calls) = session_with(root, "", None, programs);
    s.set_launcher(Box::new(Fake {
        calls: calls.clone(),
        unknown: "zzz",
        viewer: None,
        programs: names
            .iter()
            .map(|n| (*n, PathBuf::from("/usr/bin").join(n)))
            .collect(),
        env,
        embedded,
    }));
    s.set_config(Config::parse(config));
    (s, calls)
}

fn ch(s: &mut Session, c: char) {
    s.handle_key(Key::char(c));
}

fn alt(s: &mut Session, c: char) {
    let mods = Mods {
        alt: true,
        ..Mods::default()
    };
    s.handle_key(Key::new(KeyCode::Char(c), mods));
}

fn file(root: &Path, name: &str, content: &str, mode: u32) -> PathBuf {
    let p = root.join(name);
    fs::write(&p, content).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(mode)).unwrap();
    p
}

fn os(s: &str) -> OsString {
    s.into()
}

#[test]
fn documents_go_to_the_default_application() {
    let t = tempfile::tempdir().unwrap();
    // An executable bit alone (common on vfat) does not make a program.
    let p = file(t.path(), "a.jpg", "\u{1}\u{2}", 0o755);
    let (mut s, calls) = session(t.path(), "");
    ch(&mut s, 'o');
    assert_eq!(*calls.borrow(), [Call::Open(p)]);
}

#[test]
fn programs_are_run_in_their_directory_after_y() {
    let t = tempfile::tempdir().unwrap();
    let p = file(t.path(), "run.sh", "#!/bin/sh\n", 0o755);
    let (mut s, calls) = session(t.path(), "");
    ch(&mut s, 'o');
    assert!(calls.borrow().is_empty());
    let label = s.app().prompt().unwrap().label();
    assert_eq!(label, "Run run.sh?  Yes  No");
    ch(&mut s, 'y');
    let want = Call::Spawn(p.into_os_string(), vec![], t.path().to_path_buf());
    assert_eq!(*calls.borrow(), [want]);
}

#[test]
fn n_or_esc_runs_nothing() {
    let t = tempfile::tempdir().unwrap();
    // A binary (ELF on Linux, Mach-O on macOS) as well as a script.
    {
        let p = t.path().join("a.out");
        #[cfg(not(target_os = "macos"))]
        let magic: &[u8] = b"\x7fELF\x02\x01";
        #[cfg(target_os = "macos")]
        let magic: &[u8] = b"\xcf\xfa\xed\xfe\x01\x02";
        fs::write(&p, magic).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (mut s, calls) = session(t.path(), "");
    for answer in [Key::char('n'), Key::plain(KeyCode::Esc)] {
        ch(&mut s, 'o');
        assert!(s.app().prompt().unwrap().label().starts_with("Run a.out?"));
        s.handle_key(answer);
        assert!(s.app().prompt().is_none());
    }
    assert!(calls.borrow().is_empty());
}

#[test]
fn tagged_files_open_and_the_programs_wait_for_one_question() {
    let t = tempfile::tempdir().unwrap();
    let doc = file(t.path(), "a.txt", "x", 0o644);
    let b = file(t.path(), "b.sh", "#!/bin/sh\n", 0o755);
    let c = file(t.path(), "c.sh", "#!/bin/sh\n", 0o700);
    let (mut s, calls) = session(t.path(), "");
    for _ in 0..3 {
        ch(&mut s, 't');
    }
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    s.handle_key(Key::new(KeyCode::Char('o'), ctrl));
    assert_eq!(*calls.borrow(), [Call::Open(doc.clone())]);
    let label = s.app().prompt().unwrap().label();
    assert_eq!(label, "Run 2 programs?  Yes  No");
    ch(&mut s, 'y');
    let dir = t.path().to_path_buf();
    assert_eq!(
        *calls.borrow(),
        [
            Call::Open(doc),
            Call::Spawn(b.into_os_string(), vec![], dir.clone()),
            Call::Spawn(c.into_os_string(), vec![], dir),
        ]
    );
}

#[test]
fn a_file_the_desktop_would_run_is_asked_for_too() {
    let t = tempfile::tempdir().unwrap();
    let p = file(t.path(), "start.desktop", "[Desktop Entry]\n", 0o644);
    let (mut s, calls) = session(t.path(), "");
    ch(&mut s, 'o');
    assert!(calls.borrow().is_empty());
    assert_eq!(
        s.app().prompt().unwrap().label(),
        "Run start.desktop?  Yes  No"
    );
    ch(&mut s, 'n');
    assert!(calls.borrow().is_empty());
    ch(&mut s, 'o');
    ch(&mut s, 'y');
    // The desktop's application starts it.
    assert_eq!(*calls.borrow(), [Call::Open(p)]);
}

#[test]
fn the_run_question_keeps_its_answers_visible_in_80_columns() {
    let t = tempfile::tempdir().unwrap();
    let long = format!("{}-end.sh", "x".repeat(120));
    file(t.path(), &long, "#!/bin/sh\n", 0o755);
    let (mut s, calls) = session(t.path(), "");
    ch(&mut s, 'o');
    let grid = s.render_guarded(80, 25, &RenderCtx::default());
    let row = (0..grid.rows)
        .map(|r| grid.text_of_row(r))
        .find(|r| r.starts_with("Run "))
        .expect("the question is shown");
    let row = row.trim_end();
    assert!(row.ends_with("-end.sh?  Yes  No"), "{row}");
    assert!(row.chars().count() <= 80, "{row}");
    assert!(calls.borrow().is_empty());
}

#[test]
fn a_file_without_an_application_asks_for_a_command() {
    let t = tempfile::tempdir().unwrap();
    let p = file(t.path(), "a.zzz", "x", 0o644);
    let (mut s, calls) = session(t.path(), "");
    ch(&mut s, 'o');
    assert!(calls.borrow().is_empty());
    for c in "tool -n".chars() {
        ch(&mut s, c);
    }
    s.handle_key(Key::plain(KeyCode::Enter));
    let want = Call::Spawn(
        os("tool"),
        vec![os("-n"), p.into_os_string()],
        t.path().to_path_buf(),
    );
    assert_eq!(*calls.borrow(), [want]);
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn editors_come_from_the_configuration() {
    let t = tempfile::tempdir().unwrap();
    // A name that is not UTF-8 and looks like shell syntax: passed as is.
    let name = OsStr::from_bytes(b"a $(x)\xff.txt");
    let p = t.path().join(name);
    fs::write(&p, "x").unwrap();

    let (mut s, calls) = session(t.path(), "");
    ch(&mut s, 'e');
    alt(&mut s, 'e');
    let edit = || Call::Edit(vec![p.clone()]);
    assert_eq!(*calls.borrow(), [edit(), edit()]);

    let config = "# mine\neditor = ed -w\nalt_editor=\"my term\" -e vim\n";
    let (mut s, calls) = session(t.path(), config);
    ch(&mut s, 'e');
    alt(&mut s, 'e');
    let dir = t.path().to_path_buf();
    let arg = p.clone().into_os_string();
    assert_eq!(
        *calls.borrow(),
        [
            Call::Spawn(os("ed"), vec![os("-w"), arg.clone()], dir.clone()),
            Call::Spawn(os("my term"), vec![os("-e"), os("vim"), arg], dir),
        ]
    );
}

#[test]
fn a_command_that_cannot_start_is_reported() {
    let t = tempfile::tempdir().unwrap();
    file(t.path(), "a.txt", "x", 0o644);
    let (mut s, _) = session(t.path(), "editor = missing");
    ch(&mut s, 'e');
    let msg = s.app().message().unwrap_or("").to_string();
    assert!(msg.starts_with("Cannot start missing"), "{msg}");
}

#[test]
fn returning_to_the_window_shows_the_edited_file() {
    let t = tempfile::tempdir().unwrap();
    let p = file(t.path(), "a.txt", "x", 0o644);
    let (mut s, _) = session(t.path(), "");
    ch(&mut s, 'e');
    fs::write(&p, "edited").unwrap();
    assert!(s.focus_gained());
    let root = s.app().tree().root();
    assert_eq!(s.app().tree().files(root)[0].size, 6);
}

#[test]
fn command_lines_are_split_without_a_shell() {
    let split = |s| split_command(s).unwrap();
    assert_eq!(split("a  -b 'c d' \"e f\"g"), ["a", "-b", "c d", "e fg"]);
    assert_eq!(split("x $HOME ; y"), ["x", "$HOME", ";", "y"]);
    assert_eq!(split_command("  "), None);
    assert_eq!(split_command("a 'b"), None);
}

#[test]
fn f1_opens_the_manual_in_the_pdf_viewer() {
    let t = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let manual = cache.path().join("tzreewin/TZreeWin-Handbuch.pdf");
    let (mut s, calls) = session(t.path(), "");
    s.set_manual(cache.path().join("tzreewin"), Language::German);
    s.handle_key(Key::plain(KeyCode::F(1)));
    s.handle_key(Key::plain(KeyCode::F(1)));
    let twice = [Call::Open(manual.clone()), Call::Open(manual.clone())];
    assert_eq!(*calls.borrow(), twice);
    assert!(fs::read(&manual).unwrap().starts_with(b"%PDF-"));
}

#[test]
fn f1_says_so_when_there_is_nowhere_for_the_manual() {
    let t = tempfile::tempdir().unwrap();
    let (mut s, calls) = session(t.path(), "");
    s.handle_key(Key::plain(KeyCode::F(1)));
    assert!(calls.borrow().is_empty());
    assert!(s.app().message().unwrap().contains("manual"));
}

#[test]
fn f1_in_english_writes_and_opens_the_english_manual() {
    let t = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let xreader = PathBuf::from("/usr/bin/xreader");
    let viewer = Some("xreader.desktop");
    file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) = session_with(t.path(), "", viewer, vec![("xreader", xreader.clone())]);
    s.set_manual(cache.path().to_path_buf(), Language::English);
    s.handle_key(Key::char('c'));
    s.handle_key(Key::plain(KeyCode::F(1)));
    let manual = cache.path().join("TZreeWin-Manual.pdf");
    let args = vec![os("--named-dest=ctx-copy"), manual.clone().into_os_string()];
    let dir = cache.path().to_path_buf();
    assert_eq!(
        *calls.borrow(),
        [Call::Spawn(xreader.into_os_string(), args, dir)]
    );
    assert!(fs::read(&manual).unwrap().starts_with(b"%PDF-"));
    assert!(!cache.path().join("TZreeWin-Handbuch.pdf").exists());
}

#[test]
fn the_manual_key_takes_de_or_en() {
    let manual = |text| Config::parse(text).manual;
    assert_eq!(manual("manual = de"), Some(Language::German));
    assert_eq!(manual("manual=EN "), Some(Language::English));
    // Like the other keys: an unknown value means the default.
    assert_eq!(manual("manual = fr"), None);
    assert_eq!(manual("manual ="), None);
    assert_eq!(manual("# manual = de"), None);
    assert_eq!(manual(""), None);
}

#[test]
fn jump_args_for_xreader_and_evince() {
    let file = Path::new("/c/TZreeWin-Handbuch.pdf");
    for (id, program) in [
        ("xreader.desktop", "xreader"),
        ("org.gnome.Evince.desktop", "evince"),
        ("evince.desktop", "evince"),
    ] {
        let want = vec![os("--named-dest=ctx-copy"), file.as_os_str().to_owned()];
        assert_eq!(
            jump_args(id, "ctx-copy", file),
            Some((program, want)),
            "{id}"
        );
    }
}

#[test]
fn unknown_viewer_has_no_jump() {
    let file = Path::new("/c/m.pdf");
    for id in ["okular.desktop", "firefox.desktop", "xreader", ""] {
        assert_eq!(jump_args(id, "ctx-dir", file), None, "{id}");
    }
}

fn f1_with(
    viewer: Option<&'static str>,
    programs: Vec<(&'static str, PathBuf)>,
) -> (Session, Vec<Call>, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let manual = cache.path().join("tzreewin/TZreeWin-Handbuch.pdf");
    file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) = session_with(t.path(), "", viewer, programs);
    s.set_manual(cache.path().join("tzreewin"), Language::German);
    s.handle_key(Key::char('c'));
    let prompt = s.app().prompt().cloned();
    assert!(prompt.is_some());
    s.handle_key(Key::plain(KeyCode::F(1)));
    // F1 changes nothing that is open.
    assert_eq!(s.app().prompt().cloned(), prompt);
    let calls = calls.borrow().clone();
    (s, calls, manual)
}

#[test]
fn f1_spawns_the_viewer_with_the_destination() {
    let xreader = PathBuf::from("/usr/bin/xreader");
    let (s, calls, manual) = f1_with(Some("xreader.desktop"), vec![("xreader", xreader.clone())]);
    let args = vec![os("--named-dest=ctx-copy"), manual.clone().into_os_string()];
    let dir = manual.parent().unwrap().to_path_buf();
    assert_eq!(calls, [Call::Spawn(xreader.into_os_string(), args, dir)]);
    assert_eq!(s.app().message(), Some("Opening the manual ..."));
}

#[test]
fn f1_falls_back_to_open_when_the_viewer_cannot_jump() {
    // Another viewer, no viewer known, or a jumping one not installed.
    for (viewer, programs) in [
        (
            Some("okular.desktop"),
            vec![("okular", PathBuf::from("/usr/bin/okular"))],
        ),
        (None, vec![("xreader", PathBuf::from("/usr/bin/xreader"))]),
        (Some("org.gnome.Evince.desktop"), vec![]),
    ] {
        let (s, calls, manual) = f1_with(viewer, programs);
        assert_eq!(calls, [Call::Open(manual)], "{viewer:?}");
        assert_eq!(s.app().message(), Some("Opening the manual ..."));
    }
}

#[test]
fn f1_falls_back_when_the_start_fails() {
    let (s, calls, manual) = f1_with(
        Some("xreader.desktop"),
        vec![("xreader", PathBuf::from("missing"))],
    );
    assert_eq!(calls, [Call::Open(manual)]);
    assert_eq!(s.app().message(), Some("Opening the manual ..."));
}

#[test]
fn f1_on_the_color_screen_opens_the_colors_and_keeps_the_screen() {
    let t = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let manual = cache.path().join("tzreewin/TZreeWin-Handbuch.pdf");
    let evince = PathBuf::from("/usr/bin/evince");
    let viewer = Some("org.gnome.Evince.desktop");
    let (mut s, calls) = session_with(t.path(), "", viewer, vec![("evince", evince.clone())]);
    s.set_manual(cache.path().join("tzreewin"), Language::German);
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    s.handle_key(Key::new(KeyCode::F(10), ctrl));
    let fx = s.handle_key(Key::plain(KeyCode::F(1)));
    assert!(!fx.contains(&Effect::Beep));
    let args = vec![
        os("--named-dest=ctx-colors"),
        manual.clone().into_os_string(),
    ];
    let dir = manual.parent().unwrap().to_path_buf();
    assert_eq!(
        *calls.borrow(),
        [Call::Spawn(evince.into_os_string(), args, dir)]
    );
    let grid = s.render_guarded(100, 30, &RenderCtx::default());
    let screen: String = (0..grid.rows).map(|r| grid.text_of_row(r)).collect();
    assert!(screen.contains("Color configuration"), "{screen}");
}

// -- eXecute and the terminal ------------------------------------------------------

fn escape(s: &mut Session) {
    s.handle_key(Key::plain(KeyCode::Esc));
}

fn type_line(s: &mut Session, text: &str) {
    for c in text.chars() {
        ch(s, c);
    }
    s.handle_key(Key::plain(KeyCode::Enter));
}

#[test]
fn x_runs_a_command_line_in_the_current_directory() {
    let t = tempfile::tempdir().unwrap();
    file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) = session(t.path(), "");
    escape(&mut s);
    ch(&mut s, 'x');
    type_line(&mut s, "touch 'a b'");
    let want = Call::Spawn(
        os("/bin/sh"),
        vec![os("-c"), os("touch 'a b'")],
        t.path().to_path_buf(),
    );
    assert_eq!(*calls.borrow(), [want]);
}

#[test]
fn x_without_a_command_beeps_and_starts_nothing() {
    let t = tempfile::tempdir().unwrap();
    file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) = session(t.path(), "");
    ch(&mut s, 'x');
    s.handle_key(Key::plain(KeyCode::Enter));
    assert!(calls.borrow().is_empty());
}

#[test]
fn x_in_a_file_window_offers_an_executable_file() {
    let t = tempfile::tempdir().unwrap();
    file(t.path(), "it's.sh", "#!/bin/sh\n", 0o755);
    file(t.path(), "z.txt", "x", 0o644);
    let (mut s, calls) = session(t.path(), "");
    ch(&mut s, 'x');
    assert_eq!(s.app().prompt().unwrap().line.text, "'./it'\\''s.sh'");
    s.handle_key(Key::plain(KeyCode::Enter));
    let want = Call::Spawn(
        os("/bin/sh"),
        vec![os("-c"), os("'./it'\\''s.sh'")],
        t.path().to_path_buf(),
    );
    assert_eq!(*calls.borrow(), [want]);
    // A file that is not a program is not offered.
    s.handle_key(Key::plain(KeyCode::Down));
    ch(&mut s, 'x');
    assert_eq!(s.app().prompt().unwrap().line.text, "");
}

#[test]
fn alt_x_runs_the_command_in_a_terminal_that_waits() {
    let t = tempfile::tempdir().unwrap();
    file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) = session(t.path(), "terminal = myterm");
    escape(&mut s);
    alt(&mut s, 'x');
    type_line(&mut s, "ls -l");
    let calls = calls.borrow();
    let [Call::Spawn(program, args, dir)] = calls.as_slice() else {
        panic!("{calls:?}");
    };
    assert_eq!(program, &os("myterm"));
    assert_eq!(dir, t.path());
    assert_eq!(&args[..3], [os("-e"), os("/bin/sh"), os("-c")]);
    let script = args[3].to_str().unwrap();
    assert!(script.contains("read"), "{script}");
    assert_eq!(&args[4..], [os("tzw"), os("ls -l")]);
}

#[test]
fn alt_x_with_an_empty_line_opens_a_plain_terminal() {
    let t = tempfile::tempdir().unwrap();
    file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) = session(t.path(), "terminal = myterm");
    escape(&mut s);
    alt(&mut s, 'x');
    s.handle_key(Key::plain(KeyCode::Enter));
    let want = Call::Spawn(os("myterm"), vec![], t.path().to_path_buf());
    assert_eq!(*calls.borrow(), [want]);
}

#[test]
fn alt_t_opens_a_terminal_in_the_highlighted_directory() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("sub")).unwrap();
    file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) = session(t.path(), "terminal = myterm");
    escape(&mut s);
    s.handle_key(Key::plain(KeyCode::Down));
    alt(&mut s, 't');
    let want = Call::Spawn(os("myterm"), vec![], t.path().join("sub"));
    assert_eq!(*calls.borrow(), [want]);
}

#[test]
fn without_a_terminal_a_message_says_how_to_set_one() {
    let t = tempfile::tempdir().unwrap();
    file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) = session(t.path(), "");
    escape(&mut s);
    alt(&mut s, 't');
    assert!(calls.borrow().is_empty());
    let m = s.app().message().unwrap().to_string();
    assert!(m.contains("terminal = "), "{m}");
}

#[test]
fn terminals_get_their_own_options_for_the_directory_and_the_command() {
    use tzw_ui::launch::terminal_args;
    let dir = Path::new("/d");
    let run = Some("cmd");
    let words = |t: &str| t.split(' ').map(String::from).collect::<Vec<_>>();
    let args = |t: &str, run| -> Vec<String> {
        terminal_args(&words(t), dir, run)
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    };
    assert_eq!(
        args("/usr/bin/gnome-terminal", None),
        ["--working-directory=/d"]
    );
    assert_eq!(
        args("gnome-terminal", run)[..3],
        ["--working-directory=/d", "--", "/bin/sh"]
    );
    assert_eq!(args("konsole", run)[..3], ["--workdir", "/d", "-e"]);
    assert_eq!(args("xterm", run)[..2], ["-e", "/bin/sh"]);
    assert_eq!(
        args("kitty", run)[..4],
        ["--directory", "/d", "/bin/sh", "-c"]
    );
    assert_eq!(args("xterm -fa Mono", None), ["-fa", "Mono"]);
    assert_eq!(
        args("xfce4-terminal", run)[..2],
        ["--working-directory=/d", "-x"]
    );
}

#[test]
fn the_terminal_is_taken_from_the_config_the_environment_or_the_desktop() {
    use tzw_ui::launch::resolve_terminal;
    let config = Config::parse("terminal = foot -a x");
    assert_eq!(
        resolve_terminal(&config, Some("envterm"), Some("desk")),
        Some(vec!["foot".to_string(), "-a".into(), "x".into()])
    );
    let none = Config::default();
    assert_eq!(
        resolve_terminal(&none, Some("envterm --x"), Some("desk")),
        Some(vec!["envterm".to_string(), "--x".into()])
    );
    assert_eq!(
        resolve_terminal(&none, None, Some("desk")),
        Some(vec!["desk".to_string()])
    );
}

// -- J: compare two files ------------------------------------------------------------

#[test]
fn resolve_compare_prefers_the_config_then_meld() {
    use tzw_ui::launch::{resolve_compare, Compare};
    let installed = |n: &str| {
        ["kdiff3", "meld", "diffuse"]
            .contains(&n)
            .then(|| PathBuf::from(format!("/usr/bin/{n}")))
    };
    let config = Config::parse("compare = mydiff --two");
    assert_eq!(
        resolve_compare(&config, false, &installed),
        Compare::Program(vec!["mydiff".into(), "--two".into()])
    );
    assert_eq!(
        resolve_compare(&Config::default(), false, &installed),
        Compare::Program(vec!["/usr/bin/meld".into()])
    );
    let no_meld = |n: &str| (n == "kompare").then(|| PathBuf::from("/opt/kompare"));
    assert_eq!(
        resolve_compare(&Config::default(), true, &no_meld),
        Compare::Program(vec!["/opt/kompare".into()])
    );
}

#[test]
fn alt_falls_back_to_compare() {
    use tzw_ui::launch::{resolve_compare, Compare};
    let none = |_: &str| None;
    let config = Config::parse("compare = one\nalt_compare = two -x");
    assert_eq!(
        resolve_compare(&config, true, &none),
        Compare::Program(vec!["two".into(), "-x".into()])
    );
    assert_eq!(
        resolve_compare(&config, false, &none),
        Compare::Program(vec!["one".into()])
    );
    let config = Config::parse("compare = one");
    assert_eq!(
        resolve_compare(&config, true, &none),
        Compare::Program(vec!["one".into()])
    );
    // alt_compare alone is only for Alt-J.
    let config = Config::parse("alt_compare = two");
    assert_eq!(
        resolve_compare(&config, false, &none),
        Compare::DiffInTerminal
    );
}

#[test]
fn diff_in_terminal_is_the_last_resort() {
    use tzw_ui::launch::{resolve_compare, Compare};
    assert_eq!(
        resolve_compare(&Config::default(), false, &|_| None),
        Compare::DiffInTerminal
    );
    // Through the session (the fake finds no program): diff -u in the
    // terminal, which waits for Enter.
    let t = tempfile::tempdir().unwrap();
    let a = file(t.path(), "a.txt", "a", 0o644);
    let b = file(t.path(), "a.txt.bak", "b", 0o644);
    let (mut s, calls) = session(t.path(), "terminal = myterm");
    ch(&mut s, 'j');
    s.handle_key(Key::plain(KeyCode::Enter));
    let calls = calls.borrow();
    let [Call::Spawn(program, args, dir)] = calls.as_slice() else {
        panic!("{calls:?}");
    };
    assert_eq!(program, &os("myterm"));
    assert_eq!(dir, t.path());
    assert_eq!(&args[..3], [os("-e"), os("/bin/sh"), os("-c")]);
    assert!(args[3].to_str().unwrap().contains("read"));
    let tail = [
        os("tzw"),
        os("diff"),
        os("-u"),
        os("--"),
        a.into_os_string(),
        b.into_os_string(),
    ];
    assert_eq!(&args[4..], tail);
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn names_with_spaces_and_dashes_stay_single_arguments() {
    let t = tempfile::tempdir().unwrap();
    let a = file(t.path(), "-a b.txt", "a", 0o644);
    let name = OsStr::from_bytes(b"-n $(x) '\xff\".txt");
    let b = t.path().join(name);
    fs::write(&b, "b").unwrap();
    let (mut s, calls) = session(t.path(), "compare = \"my diff\" --side");
    // Tag both, Ctrl-J.
    ch(&mut s, 't');
    ch(&mut s, 't');
    let mods = Mods {
        ctrl: true,
        ..Mods::default()
    };
    s.handle_key(Key::new(KeyCode::Char('j'), mods));
    let want = Call::Spawn(
        os("my diff"),
        vec![os("--side"), a.into_os_string(), b.into_os_string()],
        t.path().to_path_buf(),
    );
    assert_eq!(*calls.borrow(), [want]);
}

#[test]
fn a_failed_start_gives_a_message() {
    let t = tempfile::tempdir().unwrap();
    file(t.path(), "a.txt", "a", 0o644);
    file(t.path(), "a.txt.bak", "b", 0o644);
    let (mut s, calls) = session(t.path(), "compare = missing");
    ch(&mut s, 'j');
    s.handle_key(Key::plain(KeyCode::Enter));
    assert!(calls.borrow().is_empty());
    let msg = s.app().message().unwrap_or("").to_string();
    assert!(msg.starts_with("Cannot start missing"), "{msg}");
    // No program and no terminal: the message says how to set one.
    let (mut s, _) = session(t.path(), "");
    ch(&mut s, 'j');
    s.handle_key(Key::plain(KeyCode::Enter));
    let msg = s.app().message().unwrap_or("").to_string();
    assert!(msg.contains("compare = "), "{msg}");
}

#[test]
fn config_keys_compare_and_alt_compare_are_read() {
    let config =
        Config::parse("compare = meld --newtab\n# alt_compare = no\nalt_compare='k diff'\n");
    assert_eq!(
        config.compare,
        Some(vec!["meld".to_string(), "--newtab".into()])
    );
    assert_eq!(config.alt_compare, Some(vec!["k diff".to_string()]));
    assert_eq!(Config::default().compare, None);
}

#[test]
fn programs_are_found_only_in_absolute_path_entries() {
    use tzw_ui::launch::find_in;
    let t = tempfile::tempdir().unwrap();
    let bin = t.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let prog = bin.join("tool");
    fs::write(&prog, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&prog, fs::Permissions::from_mode(0o755)).unwrap();
    // The same directory named relative to the working directory.
    let cwd = std::env::current_dir().unwrap();
    let up = "../".repeat(cwd.components().count());
    let relative = format!("{up}{}", bin.strip_prefix("/").unwrap().display());
    assert!(Path::new(&relative).join("tool").is_file(), "{relative}");
    assert_eq!(find_in(OsStr::new(&relative), "tool"), None);
    let path = std::env::join_paths([relative.as_str(), "", ".", bin.to_str().unwrap()]).unwrap();
    assert_eq!(find_in(&path, "tool"), Some(prog));
}

/// `name` in `dir`: a script that leaves `<name>.ran` next to itself.
fn marker_program(dir: &Path, name: &str) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    file(dir, name, "#!/bin/sh\n: > \"$0.ran\"\n", 0o755)
}

#[test]
fn programs_are_started_by_their_absolute_path() {
    use tzw_ui::launch::resolve_program;
    let t = tempfile::tempdir().unwrap();
    let bin = t.path().join("bin");
    let tool = marker_program(&bin, "tool");
    // The same directory named relative to the working directory.
    let cwd = std::env::current_dir().unwrap();
    let up = "../".repeat(cwd.components().count());
    let relative = format!("{up}{}", bin.strip_prefix("/").unwrap().display());
    let unsafe_path = std::env::join_paths(["", ".", relative.as_str()]).unwrap();
    let err = resolve_program(OsStr::new("tool"), Some(&unsafe_path)).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    let err = resolve_program(OsStr::new("tool"), None).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    let path = std::env::join_paths(["", ".", relative.as_str(), bin.to_str().unwrap()]).unwrap();
    assert_eq!(
        resolve_program(OsStr::new("tool"), Some(&path)).unwrap(),
        tool
    );
    // An absolute path is kept; a relative one with a slash is refused.
    let abs = OsStr::new("/opt/x/tool");
    assert_eq!(resolve_program(abs, Some(&path)).unwrap(), Path::new(abs));
    for rel in ["./tool", "bin/tool", "~/bin/tool"] {
        let err = resolve_program(OsStr::new(rel), Some(&path)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{rel}");
    }
}

#[test]
fn a_program_in_the_browsed_folder_is_not_started_through_a_relative_path_entry() {
    use tzw_ui::launch::start;
    let t = tempfile::tempdir().unwrap();
    let work = t.path().join("work");
    let planted = marker_program(&work, "tool");
    marker_program(&work.join("bin"), "tool");
    let ran = |p: &Path| p.with_file_name("tool.ran").exists();
    let unsafe_path = std::env::join_paths(["", ".", "bin"]).unwrap();
    for program in ["tool", "./tool", "bin/tool"] {
        let r = start(OsStr::new(program), &[], &work, Some(&unsafe_path));
        assert!(r.is_err(), "{program}");
    }
    assert!(!ran(&planted) && !ran(&work.join("bin/tool")));
    // Found in an absolute entry, it is started by that path.
    let bin = t.path().join("abs");
    let wanted = marker_program(&bin, "tool");
    let path = std::env::join_paths([OsStr::new("."), bin.as_os_str()]).unwrap();
    let mut child = start(OsStr::new("tool"), &[], &work, Some(&path)).unwrap();
    assert!(child.wait().unwrap().success());
    assert!(ran(&wanted) && !ran(&planted));
    // A missing program gives the usual message.
    let err = start(OsStr::new("no-such-tool"), &[], &work, Some(&path)).unwrap_err();
    assert!(
        err.to_string().contains("No such file or directory"),
        "{err}"
    );
}

#[test]
fn started_programs_get_only_absolute_path_entries() {
    use tzw_ui::launch::{clean_path, start, DEFAULT_PATH};
    let t = tempfile::tempdir().unwrap();
    let bin = t.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let tool = file(
        &bin,
        "tool",
        "#!/bin/sh\nprintf '%s' \"$PATH\" > \"$0.path\"\n",
        0o755,
    );
    let path = std::env::join_paths([
        OsStr::new(""),
        OsStr::new("."),
        OsStr::new("rel"),
        bin.as_os_str(),
        OsStr::new("/usr/bin"),
    ])
    .unwrap();
    let mut child = start(OsStr::new("tool"), &[], t.path(), Some(&path)).unwrap();
    assert!(child.wait().unwrap().success());
    let seen = fs::read_to_string(tool.with_file_name("tool.path")).unwrap();
    assert_eq!(seen, format!("{}:/usr/bin", bin.display()));
    assert_eq!(clean_path(Some(&path)), OsString::from(seen));
    // Unset, or nothing absolute in it: the usual system directories.
    assert_eq!(DEFAULT_PATH, "/usr/local/bin:/usr/bin:/bin");
    assert_eq!(clean_path(None), OsString::from(DEFAULT_PATH));
    assert_eq!(
        clean_path(Some(OsStr::new(".::rel"))),
        OsString::from(DEFAULT_PATH)
    );
}

#[test]
fn diff_in_the_terminal_is_started_by_its_absolute_path() {
    let t = tempfile::tempdir().unwrap();
    file(t.path(), "a.txt", "a", 0o644);
    file(t.path(), "a.txt.bak", "b", 0o644);
    let (mut s, calls) = session_with(
        t.path(),
        "terminal = myterm",
        None,
        vec![("diff", PathBuf::from("/usr/bin/diff"))],
    );
    ch(&mut s, 'j');
    s.handle_key(Key::plain(KeyCode::Enter));
    let calls = calls.borrow();
    let [Call::Spawn(_, args, _)] = calls.as_slice() else {
        panic!("{calls:?}");
    };
    assert_eq!(args[1], os("/bin/sh"));
    assert_eq!(args[5], os("/usr/bin/diff"));
}

#[test]
fn a_confirmed_file_without_an_application_joins_the_open_with_question() {
    let t = tempfile::tempdir().unwrap();
    let a = file(t.path(), "a.zzz", "x", 0o644);
    let b = file(t.path(), "b.run.zzz", "x", 0o644);
    let (mut s, calls) = session(t.path(), "");
    ch(&mut s, 't');
    ch(&mut s, 't');
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    s.handle_key(Key::new(KeyCode::Char('o'), ctrl));
    assert_eq!(s.app().prompt().unwrap().label(), "Run b.run.zzz?  Yes  No");
    ch(&mut s, 'y');
    assert_eq!(s.app().prompt().unwrap().label(), "Open 2 files with:");
    type_line(&mut s, "tool");
    let want = Call::Spawn(
        os("tool"),
        vec![a.into_os_string(), b.into_os_string()],
        t.path().to_path_buf(),
    );
    assert_eq!(*calls.borrow(), [want]);
}

#[test]
fn applications_that_run_the_file_are_told_from_viewers() {
    use tzw_ui::launch::command_runs_files;
    let runs = |line: &str| command_runs_files(&split_command(line).unwrap());
    for line in [
        "wine start /unix %f",
        "/usr/bin/wine64 %f",
        "wine-stable %f",
        "java -jar %f",
        "/usr/bin/python3.12 %f",
        "perl %f",
        "mono %f",
        "dotnet %f",
        "pwsh -File %f",
        "php8.2 %f",
        "sh -c \"exec %f\"",
        "/bin/bash %f",
        "gtk-launch %f",
        "xdg-open %f",
        "gio open %f",
        "env WINEPREFIX=/x wine %f",
        "/usr/bin/env -u X LANG=C python3 %f",
        "env -S \"x %f\"",
        "flatpak run --command=wine org.example.App %f",
        "/usr/bin/flatpak run --branch=stable org.winehq.Wine %f",
        "flatpak run com.usebottles.bottles %f",
    ] {
        assert!(runs(line), "{line}");
    }
    for line in [
        "xed %U",
        "eog %U",
        "file-roller %U",
        "env BAMF_DESKTOP_FILE_HINT=/x.desktop /snap/bin/vlc %U",
        "/usr/bin/flatpak run --branch=stable --arch=x86_64 --command=evince org.gnome.Evince %U",
        "flatpak run org.gnome.Loupe %U",
        "/usr/bin/shotwell %U",
        "javaviewer %f",
        "dashboard %f",
    ] {
        assert!(!runs(line), "{line}");
    }
    assert!(!command_runs_files(&[]));
}

#[test]
fn a_path_entry_in_the_home_directory_is_kept() {
    use tzw_ui::launch::{clean_path_in, DEFAULT_PATH};
    let path = OsStr::new("~/bin:~:/usr/bin:~other/bin");
    assert_eq!(
        clean_path_in(Some(path), Some(OsStr::new("/home/u"))),
        OsString::from("/home/u/bin:/home/u:/usr/bin")
    );
    // Without an absolute HOME the entries are dropped.
    assert_eq!(clean_path_in(Some(path), None), OsString::from("/usr/bin"));
    assert_eq!(
        clean_path_in(Some(OsStr::new("~/bin")), Some(OsStr::new("rel"))),
        OsString::from(DEFAULT_PATH)
    );
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn finder(names: &'static [&'static str]) -> impl Fn(&str) -> Option<PathBuf> {
    move |n| {
        names
            .contains(&n)
            .then(|| PathBuf::from("/usr/bin").join(n))
    }
}

#[test]
fn internal_is_read_from_the_settings() {
    let cfg = Config::parse("editor = internal\nalt_editor = internal:nano -l\n");
    assert_eq!(
        editor_kind(cfg.editor.as_deref()),
        EditorKind::Internal(None)
    );
    assert_eq!(
        editor_kind(cfg.alt_editor.as_deref()),
        EditorKind::Internal(Some(strs(&["nano", "-l"])))
    );
    assert_eq!(editor_kind(None), EditorKind::Desktop);
    let ed = strs(&["ed", "-w"]);
    assert_eq!(editor_kind(Some(&ed)), EditorKind::Command(ed.clone()));
    let spaced = strs(&["internal:", "vim"]);
    assert_eq!(
        editor_kind(Some(&spaced)),
        EditorKind::Internal(Some(strs(&["vim"])))
    );
}

#[test]
fn the_console_editor_is_looked_for_in_order() {
    let all = finder(&["nano", "vim", "vi", "joe"]);
    let r = |v, e, f: &dyn Fn(&str) -> Option<PathBuf>| resolve_internal_editor(None, v, e, f);
    // $VISUAL first, with its arguments; the program by its full path.
    assert_eq!(
        r(Some("joe -nobackups"), Some("vim"), &all),
        Some(strs(&["/usr/bin/joe", "-nobackups"]))
    );
    // $VISUAL not installed: $EDITOR.
    assert_eq!(
        r(Some("gone"), Some("vim -u NONE"), &all),
        Some(strs(&["/usr/bin/vim", "-u", "NONE"]))
    );
    // Neither: nano, then vim, then vi.
    assert_eq!(r(None, None, &all), Some(strs(&["/usr/bin/nano"])));
    let no_nano = finder(&["vim", "vi"]);
    assert_eq!(r(None, None, &no_nano), Some(strs(&["/usr/bin/vim"])));
    let only_vi = finder(&["vi"]);
    assert_eq!(
        r(Some(""), Some("  "), &only_vi),
        Some(strs(&["/usr/bin/vi"]))
    );
    assert_eq!(r(None, None, &finder(&[])), None);
    // A fixed program is not replaced by the others.
    let spec = strs(&["joe", "-x"]);
    let fixed = |f: &dyn Fn(&str) -> Option<PathBuf>| {
        resolve_internal_editor(Some(&spec), Some("vim"), None, f)
    };
    assert_eq!(fixed(&all), Some(strs(&["/usr/bin/joe", "-x"])));
    assert_eq!(fixed(&finder(&["nano"])), None);
    // A full path is kept; a relative path with a slash is refused.
    let abs = strs(&["/opt/e/ed"]);
    assert_eq!(
        resolve_internal_editor(Some(&abs), None, None, &finder(&[])),
        Some(abs.clone())
    );
    let rel = strs(&["./ed"]);
    assert_eq!(resolve_internal_editor(Some(&rel), None, None, &all), None);
}

#[test]
fn e_with_internal_runs_the_editor_in_the_window() {
    let t = tempfile::tempdir().unwrap();
    let a = file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) = session_embedded(
        t.path(),
        "editor = internal\nalt_editor = internal:vim -n\n",
        (None, Some("nano -w")),
        &["nano", "vim"],
        true,
    );
    ch(&mut s, 'e');
    alt(&mut s, 'e');
    let dir = t.path().to_path_buf();
    let arg = a.into_os_string();
    assert_eq!(
        *calls.borrow(),
        [
            Call::Embedded(
                vec![os("/usr/bin/nano"), os("-w"), arg.clone()],
                dir.clone()
            ),
            Call::Embedded(vec![os("/usr/bin/vim"), os("-n"), arg], dir),
        ]
    );
    assert_eq!(s.app().message(), None);
}

#[test]
fn the_end_of_the_embedded_editor_shows_the_file_and_its_status() {
    let t = tempfile::tempdir().unwrap();
    let p = file(t.path(), "a.txt", "x", 0o644);
    let (mut s, _) = session_embedded(t.path(), "editor = internal", (None, None), &["nano"], true);
    ch(&mut s, 'e');
    fs::write(&p, "edited").unwrap();
    assert!(s.editor_ended(editor_end_message(0)));
    let root = s.app().tree().root();
    assert_eq!(s.app().tree().files(root)[0].size, 6);
    assert_eq!(s.app().message(), None);
    assert!(s.editor_ended(editor_end_message(3)));
    assert_eq!(s.app().message(), Some("Editor ended with status 3"));
    assert_eq!(
        editor_end_message(130).as_deref(),
        Some("Editor ended with status 130")
    );
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn all_tagged_files_reach_the_embedded_editor_as_exact_arguments() {
    let t = tempfile::tempdir().unwrap();
    let a = file(t.path(), "a b.txt", "x", 0o644);
    let b = file(t.path(), "-dash.txt", "x", 0o644);
    let c = file(t.path(), "it's \"q\".txt", "x", 0o644);
    let d = t.path().join(OsStr::from_bytes(b"z $(x)\xff.txt"));
    fs::write(&d, "x").unwrap();
    let (mut s, calls) =
        session_embedded(t.path(), "editor = internal", (None, None), &["nano"], true);
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    s.handle_key(Key::new(KeyCode::Char('t'), ctrl));
    s.handle_key(Key::new(KeyCode::Char('e'), ctrl));
    let calls = calls.borrow();
    let [Call::Embedded(argv, dir)] = &calls[..] else {
        panic!("{calls:?}");
    };
    assert_eq!(dir, t.path());
    assert_eq!(argv[0], os("/usr/bin/nano"));
    let mut files: Vec<_> = argv[1..].to_vec();
    files.sort();
    let mut want = vec![a, b, c, d]
        .into_iter()
        .map(PathBuf::into_os_string)
        .collect::<Vec<_>>();
    want.sort();
    assert_eq!(files, want);
}

#[test]
fn no_console_editor_is_reported() {
    let t = tempfile::tempdir().unwrap();
    file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) = session_embedded(t.path(), "editor = internal", (None, None), &[], true);
    ch(&mut s, 'e');
    assert!(calls.borrow().is_empty());
    assert_eq!(
        s.app().message(),
        Some("No console editor found; install nano or set editor = internal:NAME")
    );
    let (mut s, _) = session_embedded(
        t.path(),
        "editor = internal:gone",
        (None, None),
        &["nano"],
        true,
    );
    ch(&mut s, 'e');
    assert_eq!(
        s.app().message(),
        Some("No console editor found; install nano or set editor = internal:NAME")
    );
}

#[test]
fn a_build_without_embedded_editor_says_so() {
    let t = tempfile::tempdir().unwrap();
    file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) = session_embedded(
        t.path(),
        "editor = internal",
        (None, None),
        &["nano"],
        false,
    );
    ch(&mut s, 'e');
    assert!(calls.borrow().is_empty());
    assert_eq!(s.app().message(), Some("This build has no embedded editor"));
}

#[test]
fn without_internal_nothing_uses_the_embedded_editor() {
    let t = tempfile::tempdir().unwrap();
    let p = file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) =
        session_embedded(t.path(), "", (Some("nano"), Some("nano")), &["nano"], true);
    ch(&mut s, 'e');
    assert_eq!(*calls.borrow(), [Call::Edit(vec![p.clone()])]);
    let (mut s, calls) =
        session_embedded(t.path(), "editor = ed -w", (None, None), &["nano"], true);
    ch(&mut s, 'e');
    let want = Call::Spawn(
        os("ed"),
        vec![os("-w"), p.into_os_string()],
        t.path().to_path_buf(),
    );
    assert_eq!(*calls.borrow(), [want]);
}

#[test]
fn relative_names_that_look_like_options_get_a_dot_slash() {
    let f = |s: &str| editor_file_arg(Path::new(s));
    assert_eq!(f("-x"), os("./-x"));
    assert_eq!(f("+5"), os("./+5"));
    assert_eq!(f("/a/-x"), os("/a/-x"));
    assert_eq!(f("/a/+x"), os("/a/+x"));
    assert_eq!(f("./-x"), os("./-x"));
    assert_eq!(f("sub/-x"), os("sub/-x"));
    assert_eq!(f("a b"), os("a b"));
}

#[test]
fn alt_e_falls_back_to_an_internal_editor() {
    let t = tempfile::tempdir().unwrap();
    let a = file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) =
        session_embedded(t.path(), "editor = internal", (None, None), &["nano"], true);
    alt(&mut s, 'e');
    let want = Call::Embedded(
        vec![os("/usr/bin/nano"), a.into_os_string()],
        t.path().to_path_buf(),
    );
    assert_eq!(*calls.borrow(), [want]);
}

#[test]
fn internal_with_extra_words_is_explained() {
    let t = tempfile::tempdir().unwrap();
    file(t.path(), "a.txt", "x", 0o644);
    let (mut s, calls) = session_embedded(
        t.path(),
        "editor = internal -x",
        (None, None),
        &["nano"],
        true,
    );
    ch(&mut s, 'e');
    assert!(calls.borrow().is_empty());
    assert_eq!(s.app().message(), Some("Use editor = internal:NAME ARGS"));
}

#[test]
fn tagged_files_in_different_folders_run_in_the_first_ones_folder() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("sub")).unwrap();
    let a = file(t.path(), "sub/a.txt", "x", 0o644);
    let b = file(t.path(), "b.txt", "x", 0o644);
    let (mut s, calls) = session_embedded(t.path(), "", (None, None), &["nano"], true);
    let _ = &mut s;
    let mut l = Fake {
        calls: calls.clone(),
        unknown: "zzz",
        viewer: None,
        programs: vec![("nano", PathBuf::from("/usr/bin/nano"))],
        env: (None, None),
        embedded: true,
    };
    let config = Config::parse("editor = internal");
    let req = LaunchRequest {
        kind: LaunchKind::Edit,
        files: vec![a.clone(), b.clone()],
    };
    let out = tzw_ui::launch::run(&mut l, &config, &req);
    assert_eq!(out.message, None);
    let want = Call::Embedded(
        vec![os("/usr/bin/nano"), a.into_os_string(), b.into_os_string()],
        t.path().join("sub"),
    );
    assert_eq!(*calls.borrow(), [want]);
}

// -- O on a member of an open archive -----------------------------------------------

fn tar_member(name: &str, data: &[u8], mode: u32) -> Vec<u8> {
    let octal = |field: &mut [u8], v: u64| {
        let w = field.len() - 1;
        let s = format!("{v:0w$o}");
        field[..w].copy_from_slice(s.as_bytes());
        field[w] = 0;
    };
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    octal(&mut h[100..108], u64::from(mode));
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], data.len() as u64);
    octal(&mut h[136..148], 1_600_000_000);
    h[156] = b'0';
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let mut v = h.to_vec();
    v.extend_from_slice(data);
    v.resize(v.len().div_ceil(512) * 512, 0);
    v
}

/// An archive with a document and a program, open in its File Window.
fn archive_session(root: &Path) -> (Session, Rc<RefCell<Vec<Call>>>) {
    let mut bytes = tar_member("note.txt", b"a note", 0o644);
    bytes.extend(tar_member("run.sh", b"#!/bin/sh\n", 0o755));
    bytes.extend_from_slice(&[0u8; 1024]);
    fs::write(root.join("pack.tar"), bytes).unwrap();
    let (mut s, calls) = session(root, "");
    let shift_f5 = Key::new(
        KeyCode::F(5),
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    s.handle_key(shift_f5);
    assert!(s.app().in_archive());
    s.handle_key(Key::plain(KeyCode::Enter));
    (s, calls)
}

fn wait_idle(s: &mut Session) {
    let start = std::time::Instant::now();
    while s.busy() {
        assert!(start.elapsed().as_secs() < 20, "the job did not end");
        s.poll();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    s.poll();
}

/// The highlighted file's name.
fn current(s: &Session) -> String {
    let app = s.app();
    let r = app.cursor().file.unwrap();
    app.tree().files(r.dir)[r.idx].name.to_string_lossy().into()
}

#[test]
fn o_in_an_archive_opens_a_private_copy() {
    let t = tempfile::tempdir().unwrap();
    let (mut s, calls) = archive_session(t.path());
    while current(&s) != "note.txt" {
        s.handle_key(Key::plain(KeyCode::Down));
    }
    ch(&mut s, 'o');
    wait_idle(&mut s);
    assert!(s.app().in_archive());
    let copy = match calls.borrow().as_slice() {
        [Call::Open(p)] => p.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(copy.file_name().unwrap(), "note.txt");
    assert!(!copy.starts_with(t.path()));
    assert_eq!(fs::read(&copy).unwrap(), b"a note");
    // The end of the program removes it.
    assert!(s.request_close());
    assert!(!copy.exists());
    assert!(!copy.parent().unwrap().exists());
}

#[test]
fn a_program_in_an_archive_is_asked_for_first() {
    let t = tempfile::tempdir().unwrap();
    let (mut s, calls) = archive_session(t.path());
    while current(&s) != "run.sh" {
        s.handle_key(Key::plain(KeyCode::Down));
    }
    ch(&mut s, 'o');
    wait_idle(&mut s);
    assert!(calls.borrow().is_empty());
    let label = s.app().prompt().unwrap().label();
    assert_eq!(label, "Run run.sh?  Yes  No");
    ch(&mut s, 'y');
    let (program, dir) = match calls.borrow().as_slice() {
        [Call::Spawn(p, args, dir)] if args.is_empty() => (PathBuf::from(p), dir.clone()),
        other => panic!("{other:?}"),
    };
    assert_eq!(program.file_name().unwrap(), "run.sh");
    assert_eq!(program.parent().unwrap(), dir);
    assert!(!program.starts_with(t.path()));
    // Read-only, still a program.
    let mode = fs::metadata(&program).unwrap().permissions().mode();
    assert_eq!(mode & 0o222, 0);
    assert_ne!(mode & 0o100, 0);
    // Leaving the archive removes the copy.
    assert!(s.app_mut().leave_archive());
    assert!(!program.exists());
}
