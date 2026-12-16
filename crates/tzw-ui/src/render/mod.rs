// SPDX-License-Identifier: GPL-3.0-or-later

//! Pure renderer: [`App`] state to a [`Grid`] laid out like the original
//! main display (manual section 1, picture at the start of the section).
//!
//! ```text
//! row 0        title line
//! row 1        filter indicator, path identification, date/time
//! row 2        ┌──────── directory/file window ────┤ord├┬── boxes ──┐
//! rows 3..     directory window          │ FILE filter box   │
//!              ├────────────────────┤SpW├┤ DISK spec box      │
//!              small file window          │ statistics panel  │
//! rows-3       └──────────────────────────┴───────────────────┘
//! rows-2..     menu lines, or prompt / message / quit confirmation
//! ```
//!
//! In an expanded file window (Normal, Branch, Showall, Global) the file
//! list replaces the directory and small file windows (1.2.2).
//!
//! The renderer reads no clock and does no I/O: the date and time shown on
//! the path line, the UTC offset for file times and the size, used and
//! free disk space come from [`RenderCtx`].
//!
//! Cost per frame: the visible rows, two walks over the directories (no
//! full row list) and the statistics from [`App::scope_stats`], which the
//! App caches until the tree, window, directory or filter changes. Nothing
//! is sorted or collected here.
//!
//! Split Screen (manual 1, second picture, and 1.8): two side-by-side
//! displays, each with its own path line (with filter indicator), frame,
//! `<Mode: spec>` label on the top border and directory / file windows;
//! no date and time and no statistics boxes (the original's default,
//! "Initial Statistics Panels in Split Screen" = None). The title and menu
//! lines span the screen. The active side ([`App::pane`]) has the highlight
//! bar; the inactive side ([`App::inactive_pane`]) shows a highlighted `►`
//! left of its current directory or file, or its highlighted tag diamond
//! if that file is tagged (on that side: [`App::inactive_tagged`]). Each
//! side is at least 40 columns wide at the minimum screen size, so the
//! split view needs no other minimum; narrow file windows drop the time
//! of day.
//!
//! While the viewer is open, its own screen (`viewer.rs`, manual 3.8.2)
//! replaces everything; it has its own, smaller minimum size.
//!
//! While a file operation runs the App is busy ([`App::is_busy`]). Started
//! in a file window and working on files ([`App::job_shows_files`]), the
//! windows stay, with the progress text on the message line. Otherwise the
//! App holds only a placeholder tree; then a busy screen with the progress
//! text (and the quit confirmation, if open) replaces the windows, so
//! nothing reads the placeholder.
//!
//! Not rendered yet (deferred): the `<Search>` spell string on the bottom frame, the busy spinner
//! `\`, the scroll bar in the left border, the left-arrow marker of the
//! current directory, and
//! the DISK box shows the root directory name and free space instead of the
//! volume ID and disk size (1.5); in a Split Screen the Shift-F8
//! statistics panels (Current / Both, from 102 / 122 columns).

mod browse;
mod colors;
mod dirwin;
mod filewin;
mod menu;
mod panels;
mod statistics;
mod viewer;

pub use viewer::{viewer_text_size, VIEW_MIN_COLS, VIEW_MIN_ROWS};

use tzw_core::app::{App, Pane, Side};
use tzw_core::keys::Window;
use tzw_core::localtime::Zone;
use tzw_core::tree::DirId;
use tzw_core::view::{FileRef, Stats, WindowKind};

use crate::colors::{Editor, Item, Scheme};
pub use crate::grid::{default_palette, Cell, Color};
use crate::grid::{display_name, keep_end, keep_start, str_width, Grid, Palette, Style};

/// Smallest supported display; smaller sizes render only a message.
pub const MIN_COLS: usize = 80;
pub const MIN_ROWS: usize = 24;

/// Inner width of the right-hand boxes (FILE, DISK, statistics).
const RIGHT_W: usize = 22;

/// Values the renderer must not compute itself (clock, file system).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenderCtx {
    /// Current date and time, shown at the right of the path line.
    pub datetime: String,
    /// Time zone of file dates and times (default UTC; the program uses
    /// the local zone, with the summer time offset of each file).
    pub zone: Zone,
    /// Available bytes on the disk of the tree root (DISK box), if known.
    /// While the Extended Statistics window is open, the three disk figures
    /// are those of the drive it looks at.
    pub disk_free: Option<u64>,
    /// Size of that disk in bytes, if known.
    pub disk_size: Option<u64>,
    /// Bytes in use on it, if known.
    pub disk_used: Option<u64>,
    /// Modifier held down right now: the bottom lines show its commands.
    pub held: Option<Held>,
    /// The colors to draw with.
    pub scheme: Scheme,
    /// The open color screen (it covers everything).
    pub colors: Option<Editor>,
}

/// A modifier that has its own command menu (manual 2.3, 2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Ctrl,
    Alt,
}

/// Renders with an empty date/time, UTC file times and unknown free space.
pub fn render(app: &App, cols: usize, rows: usize) -> Grid {
    render_with(app, cols, rows, &RenderCtx::default())
}

pub fn render_with(app: &App, cols: usize, rows: usize, ctx: &RenderCtx) -> Grid {
    let pal = ctx.scheme.palette();
    let mut g = Grid::new(cols, rows, pal.normal);
    if let Some(editor) = &ctx.colors {
        colors::draw(&mut g, editor);
        return g;
    }
    if let (Some(v), false) = (app.viewer(), app.is_busy()) {
        viewer::draw(&mut g, &pal, v);
        return g;
    }
    if cols < MIN_COLS || rows < MIN_ROWS {
        too_small(&mut g, &pal);
        return g;
    }
    let lay = Layout::new(cols, rows);
    let stats = app.scope_stats();
    let mut r = Renderer {
        app,
        ctx,
        pal,
        lay,
        stats,
        g: &mut g,
        pane: app.pane(),
        active: true,
    };
    if app.is_busy() && !app.job_shows_files() {
        r.draw_busy();
    } else if let Some(b) = app.browse() {
        r.draw_browse(b);
    } else if let Some(s) = app.statistics() {
        r.draw_statistics(s);
    } else if let Some(other) = app.inactive_pane() {
        r.title_line();
        let (left, right, left_active) = match app.active_side() {
            Side::Left => (app.pane(), other, true),
            Side::Right => (other, app.pane(), false),
        };
        let half = cols / 2;
        for (x0, w, pane, active) in [
            (0, half, left, left_active),
            (half, cols - half, right, !left_active),
        ] {
            let mut side = Renderer {
                app,
                ctx,
                pal,
                lay: Layout::side(cols, rows, x0, w),
                stats,
                g: &mut g,
                pane,
                active,
            };
            side.draw_side();
        }
        let mut r = Renderer {
            app,
            ctx,
            pal,
            lay,
            stats,
            g: &mut g,
            pane: app.pane(),
            active: true,
        };
        r.bottom_lines();
    } else {
        r.draw();
    }
    g
}

/// Tells the App the screen size: the visible rows of the active list
/// ([`page_rows_for`]) and the viewer's text area. The GUI calls it before
/// every [`render_with`].
pub fn sync_size(app: &mut App, cols: usize, rows: usize) {
    let page = page_rows_for(app, cols, rows);
    app.set_page_rows(page);
    if let Some(v) = app.viewer_mut() {
        let (w, h) = viewer_text_size(cols, rows);
        v.set_size(w, h);
    }
}

/// Visible rows of the active list (directory window or file window) at
/// this size; the GUI passes it to [`App::set_page_rows`]. While the
/// viewer is open, the list underneath counts.
pub fn page_rows_for(app: &App, cols: usize, rows: usize) -> usize {
    if cols < MIN_COLS || rows < MIN_ROWS {
        return 1;
    }
    let lay = Layout::new(cols, rows);
    if app.browse().is_some() {
        return lay.body_h();
    }
    match app.pane().window {
        Window::File(_) => lay.body_h(),
        _ => lay.dir_h,
    }
}

/// Full path of the highlighted directory or file, or of the viewed file
/// (path line, window title).
pub fn current_path(app: &App) -> String {
    if let Some(v) = app.viewer() {
        return display_name(v.shown_path().as_os_str());
    }
    let tree = app.tree();
    if app.is_busy() && !app.job_shows_files() {
        // Only the root of the placeholder tree is valid.
        return shown_path(tree, &tree.path(tree.root()));
    }
    // Avoids App::cursor in the directory window, which builds the whole
    // directory row list.
    let file = match app.window() {
        Window::File(_) => app.cursor().file,
        _ => None,
    };
    let path = match file {
        Some(r) => match tree.files(r.dir).get(r.idx) {
            Some(e) => tree.path(r.dir).join(&e.name),
            None => tree.path(r.dir),
        },
        None => tree.path(app.pane().dir),
    };
    shown_path(tree, &path)
}

/// Full path of a pane's current file (file windows) or directory.
fn pane_path(app: &App, pane: &Pane) -> String {
    let tree = app.tree();
    let ok = |d: DirId| (d.0 as usize) < tree.dir_count();
    let file = match pane.window {
        Window::File(_) => pane.files.get(pane.file_row).copied(),
        _ => None,
    };
    let path = match file
        .filter(|r| ok(r.dir))
        .and_then(|r| tree.files(r.dir).get(r.idx).map(|e| (r, e)))
    {
        Some((r, e)) => tree.path(r.dir).join(&e.name),
        None if ok(pane.dir) => tree.path(pane.dir),
        None => tree.path(tree.root()),
    };
    shown_path(tree, &path)
}

/// `path` as shown: a path on a network share as its address
/// (`smb://server/share/dir`), not the GVfs directory.
pub(crate) fn shown_path(tree: &tzw_core::tree::Tree, path: &std::path::Path) -> String {
    (tree.mounts().address_of(path)).unwrap_or_else(|| display_name(path.as_os_str()))
}

fn too_small(g: &mut Grid, pal: &Palette) {
    if g.rows == 0 {
        return;
    }
    let msg = format!(
        "TZreeWin needs at least {MIN_COLS}x{MIN_ROWS} characters (now {}x{})",
        g.cols, g.rows
    );
    let r = g.rows / 2;
    let w = str_width(&msg);
    let c = g.cols.saturating_sub(w) / 2;
    g.put_str(r, c, g.cols, &msg, pal.error);
}

/// Geometry of the main display, or of one side of a Split Screen.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Layout {
    pub cols: usize,
    pub rows: usize,
    /// Column of the left border of the left area (0, or the start of the
    /// right side of a Split Screen).
    pub x0: usize,
    /// Content width of the left area (columns `x0 + 1..=x0 + left_w`).
    pub left_w: usize,
    /// Column of the middle border (the right border of a split side).
    pub mid: usize,
    /// First column of the right-hand boxes.
    pub right_x: usize,
    pub right_w: usize,
    /// First body row.
    pub top: usize,
    /// Row of the bottom border.
    pub bottom: usize,
    /// Directory window height and the separator row below it.
    pub dir_h: usize,
    pub sep: usize,
}

impl Layout {
    fn new(cols: usize, rows: usize) -> Layout {
        let left_w = cols - 3 - RIGHT_W;
        let top = 3;
        let bottom = rows - 3;
        let avail = bottom - top - 1;
        let file_h = (avail / 3).max(3);
        let dir_h = avail - file_h;
        Layout {
            cols,
            rows,
            x0: 0,
            left_w,
            mid: left_w + 1,
            right_x: left_w + 2,
            right_w: RIGHT_W,
            top,
            bottom,
            dir_h,
            sep: top + dir_h,
        }
    }

    /// One side of a Split Screen: columns `x0..x0 + w`, framed on both
    /// sides, without right-hand boxes. `w` is at least 3 (the renderer
    /// only splits at [`MIN_COLS`] or more).
    fn side(cols: usize, rows: usize, x0: usize, w: usize) -> Layout {
        let full = Layout::new(cols, rows);
        let left_w = w.saturating_sub(2);
        Layout {
            x0,
            left_w,
            mid: x0 + left_w + 1,
            right_x: x0 + left_w + 2,
            right_w: 0,
            ..full
        }
    }

    pub fn body_h(&self) -> usize {
        self.bottom - self.top
    }
}

/// Drawing state shared by the submodules.
pub(crate) struct Renderer<'a> {
    pub app: &'a App,
    pub ctx: &'a RenderCtx,
    pub pal: Palette,
    pub lay: Layout,
    /// `(all files, matching files)` of the window's scope
    /// ([`App::scope_stats`], cached in the App).
    pub stats: (Stats, Stats),
    pub g: &'a mut Grid,
    /// The pane drawn: the active one, or the inactive side of a split.
    pub pane: &'a Pane,
    /// True for the active pane (highlight bar, cached statistics and
    /// the tree's tags); false for the inactive side of a split.
    pub active: bool,
}

impl Renderer<'_> {
    fn draw(&mut self) {
        self.title_line();
        self.path_line();
        self.frame();
        self.use_list_colors();
        match *self.app.window() {
            Window::File(kind) => self.file_window(kind),
            _ => {
                self.dir_window();
                self.small_file_window();
            }
        }
        self.boxes();
        self.hidden_indicator();
        self.bottom_lines();
    }

    /// One side of a Split Screen.
    fn draw_side(&mut self) {
        self.side_path_line();
        self.side_frame();
        self.use_list_colors();
        self.mode_label();
        self.hidden_indicator();
        if !self.dir_ok(self.pane.dir) {
            return; // only after a tree swap without a refresh
        }
        match self.pane.window {
            Window::File(kind) => self.file_window(kind),
            _ => {
                self.dir_window();
                self.small_file_window();
            }
        }
    }

    /// True if `d` is a directory of the tree (a defensive check for the
    /// inactive pane).
    pub(crate) fn dir_ok(&self, d: DirId) -> bool {
        (d.0 as usize) < self.app.tree().dir_count()
    }

    /// `┤hidden off├` at the left of the bottom border while hidden files
    /// are not shown.
    fn hidden_indicator(&mut self) {
        if !self.app.tree().show_hidden() {
            self.hidden_label();
        }
    }

    fn hidden_label(&mut self) {
        let (r, x) = (self.lay.bottom, self.lay.x0 + 1);
        let b = self.pal.border;
        let style = self.pal.filter_active;
        self.g.put(r, x, '┤', b);
        let used = self.g.put_str(r, x + 1, 10, "hidden off", style);
        self.g.put(r, x + 1 + used, '├', b);
    }

    /// Filter indicator (1.7.3) of the drawn pane at column `c` of row 1.
    fn filter_indicator(&mut self, c: usize) {
        let pane = self.pane;
        let filtered = !pane.filter.is_default();
        let (ind, style) = if pane.compare_filter.is_some() {
            // The Compare filter (1.7.2): files may be left out.
            let mut s = self.pal.filter_active;
            s.bold = s.bold || filtered;
            ('#', s)
        } else if pane.tags_only {
            let mut s = self.pal.tags_only;
            s.bold = s.bold || filtered;
            ('◆', s)
        } else if filtered {
            ('-', self.pal.filter_active)
        } else {
            (' ', self.pal.normal)
        };
        self.g.put(1, c, ind, style);
    }

    /// Path line of a split side: filter indicator and path of the side's
    /// current directory or file; no date and time.
    fn side_path_line(&mut self) {
        let x0 = self.lay.x0;
        self.filter_indicator(x0);
        let w = self.lay.left_w;
        let path = pane_path(self.app, self.pane);
        self.g
            .put_str(1, x0 + 2, w, &keep_end(&path, w), self.pal.normal);
    }

    /// Frame of a split side.
    fn side_frame(&mut self) {
        let Layout {
            x0,
            left_w,
            mid,
            top,
            bottom,
            ..
        } = self.lay;
        let b = self.pal.border;
        self.g.put(2, x0, '┌', b);
        self.g.fill(2, x0 + 1, left_w, '─', b);
        self.g.put(2, mid, '┐', b);
        for r in top..bottom {
            self.g.put(r, x0, '│', b);
            self.g.put(r, mid, '│', b);
        }
        self.g.put(bottom, x0, '└', b);
        self.g.fill(bottom, x0 + 1, left_w, '─', b);
        self.g.put(bottom, mid, '┘', b);
    }

    /// `<Mode: spec>` at the left of a split side's top border: the window
    /// mode and the filter.
    fn mode_label(&mut self) {
        let mode = match self.pane.window {
            Window::File(WindowKind::Normal) => "FILE",
            Window::File(WindowKind::Branch) => "BRANCH",
            Window::File(WindowKind::Showall) => "SHOWALL",
            Window::File(WindowKind::Global) => "GLOBAL",
            _ => "DIR",
        };
        // Room for the position or sort label at the right of the border.
        let max = self.lay.left_w.saturating_sub(14);
        let text = format!("<{mode}: {}>", self.pane.filter_text);
        let text = keep_start(&text, max);
        self.g
            .put_str(2, self.lay.x0 + 1, max, &text, self.pal.title);
    }

    /// Busy screen: title, path, an empty frame with the progress text in
    /// the middle, and the bottom lines (quit confirmation or message).
    fn draw_busy(&mut self) {
        self.title_line();
        self.path_line();
        let Layout {
            cols, top, bottom, ..
        } = self.lay;
        let b = self.pal.border;
        self.g.put(2, 0, '┌', b);
        self.g.fill(2, 1, cols - 2, '─', b);
        self.g.put(2, cols - 1, '┐', b);
        for r in top..bottom {
            self.g.put(r, 0, '│', b);
            self.g.put(r, cols - 1, '│', b);
        }
        self.g.put(bottom, 0, '└', b);
        self.g.fill(bottom, 1, cols - 2, '─', b);
        self.g.put(bottom, cols - 1, '┘', b);
        let status = self.app.busy_status().unwrap_or("").to_string();
        let w = cols - 4;
        let text = keep_end(&status, w);
        let c = 2 + (w - str_width(&text)) / 2;
        self.g
            .put_str((top + bottom) / 2, c, w, &text, self.pal.title);
        self.busy_bottom_lines(false);
    }

    fn title_line(&mut self) {
        let tree = self.app.tree();
        let root = tree.path(tree.root());
        let title = format!(
            "TZreeWin ver {} - {}",
            tzw_core::version(),
            shown_path(tree, &root)
        );
        let title = keep_end(&title, self.lay.cols);
        let c = (self.lay.cols - str_width(&title)) / 2;
        self.g.put_str(0, c, self.lay.cols, &title, self.pal.title);
    }

    /// Filter indicator (1.7.3), path identification, date and time.
    fn path_line(&mut self) {
        self.filter_indicator(0);

        // The date and time only if at least 20 columns remain for the path.
        let dt = &self.ctx.datetime;
        let dt_w = str_width(dt);
        let show_dt = dt_w > 0 && dt_w + 2 + 20 <= self.lay.cols - 2;
        if show_dt {
            let c = self.lay.cols - dt_w;
            self.g.put_str(1, c, dt_w, dt, self.pal.title);
        }
        let path_w = (self.lay.cols - 2).saturating_sub(if show_dt { dt_w + 2 } else { 0 });
        let path = self.current_path();
        self.g
            .put_str(1, 2, path_w, &keep_end(&path, path_w), self.pal.normal);
    }

    fn current_path(&self) -> String {
        current_path(self.app)
    }

    fn frame(&mut self) {
        let Layout {
            cols,
            left_w,
            mid,
            right_x,
            right_w,
            top,
            bottom,
            ..
        } = self.lay;
        let b = self.pal.border;
        self.g.put(2, 0, '┌', b);
        self.g.fill(2, 1, left_w, '─', b);
        self.g.put(2, mid, '┬', b);
        self.g.fill(2, right_x, right_w, '─', b);
        self.g.put(2, cols - 1, '┐', b);
        for r in top..bottom {
            self.g.put(r, 0, '│', b);
            self.g.put(r, mid, '│', b);
            self.g.put(r, cols - 1, '│', b);
        }
        self.g.put(bottom, 0, '└', b);
        self.g.fill(bottom, 1, left_w, '─', b);
        self.g.put(bottom, mid, '┴', b);
        self.g.fill(bottom, right_x, right_w, '─', b);
        self.g.put(bottom, cols - 1, '┘', b);
    }

    /// Horizontal line across the left area at row `r` (joins the middle
    /// border, which may already be a right-box separator).
    pub(crate) fn left_separator(&mut self, r: usize) {
        let b = self.pal.border;
        let x0 = self.lay.x0;
        self.g.put(r, x0, '├', b);
        self.g.fill(r, x0 + 1, self.lay.left_w, '─', b);
        let m = self.lay.mid;
        let joined = if self.g.cell(r, m).ch == '├' {
            '┼'
        } else {
            '┤'
        };
        self.g.put(r, m, joined, b);
    }

    /// Horizontal line across the right boxes at row `r`.
    pub(crate) fn right_separator(&mut self, r: usize) {
        let b = self.pal.border;
        let m = self.lay.mid;
        let joined = if self.g.cell(r, m).ch == '┤' {
            '┼'
        } else {
            '├'
        };
        self.g.put(r, m, joined, b);
        self.g.fill(r, self.lay.right_x, self.lay.right_w, '─', b);
        self.g.put(r, self.lay.cols - 1, '┤', b);
    }

    /// `┤label├` on a horizontal border of the left area at row `r`,
    /// ending one column before the middle border.
    pub(crate) fn border_label(&mut self, r: usize, label: &str) {
        let w = str_width(label);
        if w + 4 > self.lay.left_w {
            return;
        }
        let end = self.lay.mid - 1;
        let start = end - w - 2;
        let b = self.pal.border;
        self.g.put(r, start, '┤', b);
        self.g.put_str(r, start + 1, w, label, self.pal.title);
        self.g.put(r, start + 1 + w, '├', b);
    }

    /// Visible window into a list of `len` rows with highlight `row`,
    /// starting at the app's scroll offset but always showing `row`.
    pub(crate) fn scroll_for(&self, len: usize, row: usize, h: usize) -> usize {
        let max = len.saturating_sub(h);
        let mut s = self.pane.scroll.min(max);
        if row < s {
            s = row;
        } else if h > 0 && row >= s + h {
            s = row + 1 - h;
        }
        s.min(max)
    }

    /// The highlighted file of the drawn pane in a file window. (Avoids
    /// [`App::cursor`] in the directory window, which builds the whole
    /// directory row list.)
    pub(crate) fn current_file(&self) -> Option<FileRef> {
        match self.pane.window {
            Window::File(_) => self.pane.files.get(self.pane.file_row).copied(),
            _ => None,
        }
    }

    /// Tag state of `f` (entry `tagged`) on the drawn side.
    pub(crate) fn is_tagged(&self, f: FileRef, tagged: bool) -> bool {
        if self.active {
            tagged
        } else {
            self.app.inactive_tagged(f)
        }
    }

    /// Takes the colors of the drawn pane's window and paints the empty
    /// list with them.
    fn use_list_colors(&mut self) {
        let area = match self.pane.window {
            Window::File(WindowKind::Normal) => Item::File,
            Window::File(_) => Item::Global,
            _ => Item::Dir,
        };
        self.pal = self.ctx.scheme.palette_of(area);
        for r in self.lay.top..self.lay.bottom {
            self.g
                .fill(r, self.lay.x0 + 1, self.lay.left_w, ' ', self.pal.list);
        }
    }

    pub(crate) fn normal(&self) -> Style {
        self.pal.normal
    }
}
