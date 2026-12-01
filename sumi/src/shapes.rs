//! A shape being drawn: dragged out, then editable with handles (move it, drag a corner
//! or an end) until it's committed, as in MS Paint. It previews through a working copy
//! of the document like a stroke, and becomes one history entry when committed.

use sumi_brush::{FillMode, Shape, ShapeKind};
use sumi_image::{Document, Px, Selection};
use sumi_ops::transform;
use sumi_ui::{CanvasView, Which};

/// Where a handle is: an end of a line, or a corner or edge of a box (clockwise from
/// the top left).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handle {
    End(usize),
    Box(usize),
}

#[derive(Clone, Copy, Debug)]
enum Drag {
    /// Dragging out the shape's far corner (or end).
    Creating,
    Handle(Handle),
    /// Moving the whole shape, from where the pointer started.
    Moving((f32, f32), Shape),
}

pub struct ShapeEdit {
    pub shape: Shape,
    outline_color: Which,
    layer: usize,
    base: Document,
    drag: Option<Drag>,
}

/// How near a handle the pointer has to be, screen pixels.
const GRAB: f64 = 7.0;

impl ShapeEdit {
    /// Starts a shape with the primary and secondary colors supplied as its outline and fill.
    pub fn new(shape: Shape, doc: &Document, outline_color: Which) -> ShapeEdit {
        let mut edit = ShapeEdit {
            shape,
            outline_color,
            layer: doc.current(),
            base: doc.clone(),
            drag: Some(Drag::Creating),
        };
        edit.set_colors(shape.outline, shape.fill);
        edit
    }

    pub fn set_colors(&mut self, primary: Px, secondary: Px) {
        (self.shape.outline, self.shape.fill) = match self.outline_color {
            Which::Primary => (primary, secondary),
            Which::Secondary => (secondary, primary),
        };
    }

    /// Whether the document is still the one the shape was started on.
    pub fn on(&self, doc: &Document) -> bool {
        doc.same_state(&self.base)
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The handles and where they are, image coordinates.
    pub fn handles(&self) -> Vec<(Handle, (f32, f32))> {
        let s = &self.shape;
        if s.kind.is_open() {
            return vec![(Handle::End(0), s.a), (Handle::End(1), s.b)];
        }
        let (x0, x1) = (s.a.0.min(s.b.0), s.a.0.max(s.b.0));
        let (y0, y1) = (s.a.1.min(s.b.1), s.a.1.max(s.b.1));
        let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        [
            (x0, y0),
            (mx, y0),
            (x1, y0),
            (x1, my),
            (x1, y1),
            (mx, y1),
            (x0, y1),
            (x0, my),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, p)| (Handle::Box(i), p))
        .collect()
    }

    /// Starts a drag at a screen point if it's on a handle or inside the shape's box.
    /// Returns false if it's elsewhere (which commits the shape).
    pub fn grab(&mut self, view: &CanvasView, screen: (f64, f64), at: (f32, f32)) -> bool {
        for (h, p) in self.handles() {
            let (sx, sy) = view.to_screen(f64::from(p.0), f64::from(p.1));
            if (sx - screen.0).abs() <= GRAB && (sy - screen.1).abs() <= GRAB {
                self.drag = Some(Drag::Handle(h));
                return true;
            }
        }
        let s = &self.shape;
        let pad = (GRAB / view.zoom) as f32;
        let inside = s.in_bounds(at, pad);
        if inside {
            self.drag = Some(Drag::Moving(at, self.shape));
        }
        inside
    }

    /// The pointer moved to `at` (image coordinates) during a drag.
    pub fn drag_to(&mut self, at: (f32, f32)) {
        let s = &mut self.shape;
        match self.drag {
            Some(Drag::Creating) | Some(Drag::Handle(Handle::End(1))) => s.b = at,
            Some(Drag::Handle(Handle::End(_))) => s.a = at,
            Some(Drag::Handle(Handle::Box(i))) => {
                // Normalize so a is the top left, then move the handle's sides.
                let (x0, x1) = (s.a.0.min(s.b.0), s.a.0.max(s.b.0));
                let (y0, y1) = (s.a.1.min(s.b.1), s.a.1.max(s.b.1));
                let (mut l, mut t, mut r, mut b) = (x0, y0, x1, y1);
                match i {
                    0 => (l, t) = at,
                    1 => t = at.1,
                    2 => (r, t) = at,
                    3 => r = at.0,
                    4 => (r, b) = at,
                    5 => b = at.1,
                    6 => (l, b) = at,
                    _ => l = at.0,
                }
                s.a = (l, t);
                s.b = (r, b);
            }
            Some(Drag::Moving(from, original)) => {
                let (dx, dy) = (at.0 - from.0, at.1 - from.1);
                s.a = (original.a.0 + dx, original.a.1 + dy);
                s.b = (original.b.0 + dx, original.b.1 + dy);
            }
            None => {}
        }
    }

    /// The drag ended. Returns false if the shape was only clicked, not dragged out (there's
    /// nothing to keep).
    pub fn release(&mut self) -> bool {
        let creating = matches!(self.drag, Some(Drag::Creating));
        self.drag = None;
        let s = &self.shape;
        !(creating && (s.a.0 - s.b.0).abs() < 1.0 && (s.a.1 - s.b.1).abs() < 1.0)
    }

    /// The document with the shape drawn on the layer, clipped by the selection.
    pub fn render(&self) -> Document {
        let mut doc = self.base.clone();
        if let Some((grid, at)) = self.shape.rasterize_clipped(doc.bounds()) {
            let grid = match self.base.selection() {
                Selection::None => grid,
                s => clip(&grid, at, s),
            };
            let layer = &self.base.layer(self.layer).tiles;
            doc.layer_mut(self.layer).tiles = transform::place(layer, &grid, at);
        }
        doc
    }

    pub fn name(&self) -> &'static str {
        match self.shape.kind {
            ShapeKind::Line => "Line",
            ShapeKind::Arrow => "Arrow",
            ShapeKind::Rectangle => "Rectangle",
            ShapeKind::RoundedRectangle => "Rounded Rectangle",
            ShapeKind::Ellipse => "Ellipse",
        }
    }
}

/// `grid` (placed at `at`) with each pixel scaled by how much of it is selected.
fn clip(
    grid: &sumi_image::TileGrid,
    at: (i32, i32),
    selection: &Selection,
) -> sumi_image::TileGrid {
    let mut out = grid.clone();
    for (col, row, tile) in grid.tiles() {
        if tile.is_empty() {
            continue;
        }
        let b = grid.tile_bounds(col, row);
        for y in b.y..b.bottom() {
            for x in b.x..b.right() {
                let p = tile.pixel((x - b.x) as usize, (y - b.y) as usize);
                if p.a() != 0 {
                    let cov = selection.coverage(i64::from(x + at.0), i64::from(y + at.1));
                    if cov != 255 {
                        out.set_pixel(i64::from(x), i64::from(y), p.scale(cov));
                    }
                }
            }
        }
    }
    out
}

/// A shape of `kind` from `a` to `b` with the tool settings and colors given.
pub fn shape(
    kind: ShapeKind,
    at: (f32, f32),
    width: f32,
    fill_mode: FillMode,
    antialias: bool,
    outline: Px,
    fill: Px,
) -> Shape {
    Shape {
        kind,
        a: at,
        b: at,
        width,
        fill_mode,
        outline,
        fill,
        antialias,
        radius: (width * 3.0).max(8.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumi_image::Rect;

    #[test]
    fn arrow_can_be_moved_by_its_head_and_redirected_by_its_tip() {
        let doc = Document::new(150, 100, Px::WHITE);
        let view = CanvasView::new(150, 100);
        let mut e = ShapeEdit::new(
            shape(
                ShapeKind::Arrow,
                (10.0, 40.0),
                8.0,
                FillMode::Outline,
                true,
                Px::BLACK,
                Px::WHITE,
            ),
            &doc,
            Which::Secondary,
        );
        e.set_colors(Px::WHITE, Px::BLACK);
        e.drag_to((100.0, 40.0));
        assert!(e.release());
        assert_eq!(
            e.handles(),
            [
                (Handle::End(0), (10.0, 40.0)),
                (Handle::End(1), (100.0, 40.0))
            ]
        );

        // The upper wing lies beyond the horizontal shaft's bounding box.
        assert!(e.grab(&view, (68.0, 24.0), (68.0, 24.0)));
        e.drag_to((78.0, 34.0));
        e.release();
        assert_eq!(e.shape.a, (20.0, 50.0));
        assert_eq!(e.shape.b, (110.0, 50.0));

        assert!(e.grab(&view, (110.0, 50.0), (110.0, 50.0)));
        e.drag_to((20.0, 10.0));
        e.release();
        let preview = e.render();
        assert_eq!(preview.pixel(20, 30), Px::BLACK);
        assert_eq!(preview.pixel(80, 50), Px::WHITE);
        assert_eq!(doc.pixel(20, 30), Px::WHITE);
    }

    #[test]
    fn drag_out_resize_and_move() {
        let doc = Document::new(300, 200, Px::WHITE);
        let mut e = ShapeEdit::new(
            shape(
                ShapeKind::Rectangle,
                (10.0, 10.0),
                2.0,
                FillMode::Fill,
                true,
                Px::BLACK,
                Px::BLACK,
            ),
            &doc,
            Which::Primary,
        );
        e.drag_to((50.0, 40.0));
        assert!(e.release());
        assert_eq!(e.render().pixel(30, 25), Px::BLACK);
        // The bottom-right handle, then the whole shape.
        e.drag = Some(Drag::Handle(Handle::Box(4)));
        e.drag_to((100.0, 80.0));
        e.release();
        assert_eq!(e.render().pixel(90, 70), Px::BLACK);
        e.drag = Some(Drag::Moving((50.0, 50.0), e.shape));
        e.drag_to((150.0, 50.0));
        e.release();
        let d = e.render();
        assert_eq!(d.pixel(30, 25), Px::WHITE);
        assert_eq!(d.pixel(130, 25), Px::BLACK);
        // Clipped by the selection.
        let mut sel = doc.clone();
        sel.set_selection(Selection::rect(Rect::new(0, 0, 120, 200), 300, 200));
        let mut c = ShapeEdit::new(
            shape(
                ShapeKind::Rectangle,
                (100.0, 10.0),
                2.0,
                FillMode::Fill,
                true,
                Px::BLACK,
                Px::BLACK,
            ),
            &sel,
            Which::Primary,
        );
        c.drag_to((150.0, 50.0));
        c.release();
        assert_eq!(c.render().pixel(110, 30), Px::BLACK);
        assert_eq!(c.render().pixel(130, 30), Px::WHITE);
        // A click without a drag keeps nothing.
        let mut k = ShapeEdit::new(
            shape(
                ShapeKind::Line,
                (5.0, 5.0),
                2.0,
                FillMode::Outline,
                true,
                Px::BLACK,
                Px::BLACK,
            ),
            &doc,
            Which::Primary,
        );
        assert!(!k.release());
    }
}
