// SPDX-License-Identifier: GPL-3.0-or-later

//! `TermView`: a widget that paints a [`Grid`] with Pango in a monospace
//! font. The grid comes from a callback that receives the number of columns
//! and rows fitting the widget's current size, so resizing needs no extra
//! bookkeeping.
//!
//! Painting: the widget background, then per run (see [`crate::paint`]) a
//! background rectangle with whole-pixel edges (no seams between cells) and
//! the glyphs at the run's exact cell position, then the cursor as an
//! underline.

use std::cell::{Cell, RefCell};

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, pango};

use crate::grid::{Color, Grid};
use crate::paint::{grid_size, row_runs};

/// Produces the grid for `(cols, rows)`.
pub type GridSource = Box<dyn Fn(usize, usize) -> Grid>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct TermView {
        pub source: RefCell<Option<GridSource>>,
        pub font: RefCell<pango::FontDescription>,
        pub bold: RefCell<pango::FontDescription>,
        /// Cell width and height in pixels; `None` until measured.
        pub cell: Cell<Option<(f64, f64)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TermView {
        const NAME: &'static str = "TzwTermView";
        type Type = super::TermView;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for TermView {}

    impl WidgetImpl for TermView {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let (w, h) = (widget.width(), widget.height());
            let (cw, ch) = widget.cell_size();
            let (cols, rows) = grid_size(w, h, cw, ch);
            let grid = match self.source.borrow().as_ref() {
                Some(src) => src(cols, rows),
                None => return,
            };
            snapshot.append_color(
                &rgba(grid.base),
                &graphene::Rect::new(0.0, 0.0, w as f32, h as f32),
            );
            let layout = widget.create_pango_layout(None);
            let font = self.font.borrow();
            let bold = self.bold.borrow();
            let edge = |i: usize, size: f64| (i as f64 * size).round() as f32;
            for r in 0..grid.rows {
                let (y0, y1) = (edge(r, ch), edge(r + 1, ch));
                for run in row_runs(&grid, r) {
                    let (x0, x1) = (edge(run.col, cw), edge(run.col + run.cells, cw));
                    if run.bg != grid.base {
                        snapshot.append_color(
                            &rgba(run.bg),
                            &graphene::Rect::new(x0, y0, x1 - x0, y1 - y0),
                        );
                    }
                    if run.text.trim().is_empty() {
                        continue;
                    }
                    layout.set_font_description(Some(if run.bold { &bold } else { &font }));
                    layout.set_text(&run.text);
                    snapshot.save();
                    snapshot.translate(&graphene::Point::new((run.col as f64 * cw) as f32, y0));
                    snapshot.append_layout(&layout, &rgba(run.fg));
                    snapshot.restore();
                }
            }
            if let Some((r, c)) = grid.cursor {
                if r < grid.rows && c < grid.cols {
                    let (x0, x1) = (edge(c, cw), edge(c + 1, cw));
                    let y1 = edge(r + 1, ch);
                    let thick = (ch / 8.0).round().max(2.0) as f32;
                    snapshot.append_color(
                        &rgba(grid.cell(r, c).fg),
                        &graphene::Rect::new(x0, y1 - thick, x1 - x0, thick),
                    );
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct TermView(ObjectSubclass<imp::TermView>) @extends gtk4::Widget;
}

impl TermView {
    /// A view in `font` (a Pango description such as "Monospace 12"; the
    /// size defaults to 12 points).
    pub fn new(font: &str) -> TermView {
        let view: TermView = glib::Object::new();
        let mut desc = pango::FontDescription::from_string(font);
        if desc.size() == 0 {
            desc.set_size(12 * pango::SCALE);
        }
        let mut bold = desc.clone();
        bold.set_weight(pango::Weight::Bold);
        *view.imp().font.borrow_mut() = desc;
        *view.imp().bold.borrow_mut() = bold;
        view.set_hexpand(true);
        view.set_vexpand(true);
        view.set_focusable(true);
        view
    }

    /// The regular font.
    pub fn font(&self) -> pango::FontDescription {
        self.imp().font.borrow().clone()
    }

    pub fn set_source(&self, src: GridSource) {
        *self.imp().source.borrow_mut() = Some(src);
    }

    /// Width and height of one character cell in pixels, from the font
    /// metrics (the logical extent of "M" in the regular font).
    pub fn cell_size(&self) -> (f64, f64) {
        if let Some(c) = self.imp().cell.get() {
            return c;
        }
        let layout = self.create_pango_layout(Some("M"));
        layout.set_font_description(Some(&self.imp().font.borrow()));
        let (_, logical) = layout.extents();
        let scale = f64::from(pango::SCALE);
        let cell = (
            (f64::from(logical.width()) / scale).max(1.0),
            (f64::from(logical.height()) / scale).max(1.0),
        );
        self.imp().cell.set(Some(cell));
        cell
    }
}

pub(super) fn rgba(c: Color) -> gdk::RGBA {
    gdk::RGBA::new(
        f32::from(c.r) / 255.0,
        f32::from(c.g) / 255.0,
        f32::from(c.b) / 255.0,
        1.0,
    )
}
