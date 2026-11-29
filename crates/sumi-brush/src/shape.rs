//! Shapes: lines, rectangles, rounded rectangles and ellipses, rasterized with
//! `tiny-skia` into a small grid of their own, to be placed over a layer.

use sumi_image::{Px, TILE, Tile, TileGrid};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShapeKind {
    Line,
    Rectangle,
    RoundedRectangle,
    Ellipse,
}

/// What of a shape is drawn: its outline (the primary color), its inside (the
/// secondary), or both.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FillMode {
    Outline,
    Fill,
    Both,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shape {
    pub kind: ShapeKind,
    /// The line's ends, or the corners of the box the shape fills, image coordinates.
    pub a: (f32, f32),
    pub b: (f32, f32),
    /// The outline's width, pixels.
    pub width: f32,
    pub fill_mode: FillMode,
    pub outline: Px,
    pub fill: Px,
    pub antialias: bool,
    /// The rounded rectangle's corner radius, pixels.
    pub radius: f32,
}

/// The largest side a shape is drawn at, pixels.
const MAX_SIDE: f32 = 16384.0;

impl Shape {
    /// The shape drawn into a grid of its own, and where that grid's top-left goes in the
    /// image. `None` if there's nothing to draw.
    pub fn rasterize(&self) -> Option<(TileGrid, (i32, i32))> {
        let pad = self.width / 2.0 + 2.0;
        let (x0, x1) = (self.a.0.min(self.b.0), self.a.0.max(self.b.0));
        let (y0, y1) = (self.a.1.min(self.b.1), self.a.1.max(self.b.1));
        let left = (x0 - pad).floor();
        let top = (y0 - pad).floor();
        let w = ((x1 + pad).ceil() - left).clamp(1.0, MAX_SIDE) as u32;
        let h = ((y1 + pad).ceil() - top).clamp(1.0, MAX_SIDE) as u32;
        let mut pixmap = Pixmap::new(w, h)?;
        let to = Transform::from_translate(-left, -top);
        let paint = |px: Px| {
            let [r, g, b, a] = px.to_straight();
            let mut p = Paint::default();
            p.set_color_rgba8(r, g, b, a);
            p.anti_alias = self.antialias;
            p
        };
        let stroke = Stroke {
            width: self.width.max(0.5),
            line_cap: LineCap::Round,
            line_join: if self.kind == ShapeKind::Rectangle {
                LineJoin::Miter
            } else {
                LineJoin::Round
            },
            ..Stroke::default()
        };
        if self.kind == ShapeKind::Line {
            let mut pb = PathBuilder::new();
            pb.move_to(self.a.0, self.a.1);
            pb.line_to(self.b.0, self.b.1);
            let path = pb.finish()?;
            pixmap.stroke_path(&path, &paint(self.outline), &stroke, to, None);
        } else {
            let rect = Rect::from_ltrb(x0, y0, x1.max(x0 + 0.01), y1.max(y0 + 0.01))?;
            let path = match self.kind {
                ShapeKind::Ellipse => PathBuilder::from_oval(rect)?,
                ShapeKind::RoundedRectangle => rounded(rect, self.radius)?,
                _ => PathBuilder::from_rect(rect),
            };
            if self.fill_mode != FillMode::Outline {
                pixmap.fill_path(&path, &paint(self.fill), FillRule::Winding, to, None);
            }
            if self.fill_mode != FillMode::Fill {
                pixmap.stroke_path(&path, &paint(self.outline), &stroke, to, None);
            }
        }
        Some((to_grid(&pixmap), (left as i32, top as i32)))
    }
}

/// A rectangle with rounded corners (quarter circles, as cubic curves).
fn rounded(r: Rect, radius: f32) -> Option<tiny_skia::Path> {
    let k = radius.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
    // How far along a cubic's handles go for a quarter circle.
    let c = k * 0.552_284_8;
    let (l, t, rt, b) = (r.left(), r.top(), r.right(), r.bottom());
    let mut pb = PathBuilder::new();
    pb.move_to(l + k, t);
    pb.line_to(rt - k, t);
    pb.cubic_to(rt - k + c, t, rt, t + k - c, rt, t + k);
    pb.line_to(rt, b - k);
    pb.cubic_to(rt, b - k + c, rt - k + c, b, rt - k, b);
    pb.line_to(l + k, b);
    pb.cubic_to(l + k - c, b, l, b - k + c, l, b - k);
    pb.line_to(l, t + k);
    pb.cubic_to(l, t + k - c, l + k - c, t, l + k, t);
    pb.close();
    pb.finish()
}

/// A pixmap's premultiplied RGBA as tiles.
fn to_grid(pixmap: &Pixmap) -> TileGrid {
    let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
    let data = pixmap.data();
    TileGrid::from_fn(w as u32, h as u32, |col, row| {
        let mut t = Tile::Empty;
        let px = t.pixels_mut();
        for y in 0..TILE {
            let sy = row as usize * TILE + y;
            if sy >= h {
                break;
            }
            for x in 0..TILE {
                let sx = col as usize * TILE + x;
                if sx >= w {
                    break;
                }
                let s = &data[(sy * w + sx) * 4..][..4];
                px[y * TILE + x] = u32::from(s[3]) << 24
                    | u32::from(s[0]) << 16
                    | u32::from(s[1]) << 8
                    | u32::from(s[2]);
            }
        }
        t.demoted()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(kind: ShapeKind, fill_mode: FillMode) -> Shape {
        Shape {
            kind,
            a: (10.0, 10.0),
            b: (90.0, 60.0),
            width: 4.0,
            fill_mode,
            outline: Px::BLACK,
            fill: Px::opaque(0xFF0000),
            antialias: true,
            radius: 12.0,
        }
    }

    fn at(g: &(TileGrid, (i32, i32)), x: i64, y: i64) -> Px {
        g.0.pixel(x - i64::from(g.1.0), y - i64::from(g.1.1))
    }

    #[test]
    fn rectangles_outline_and_fill() {
        let r = shape(ShapeKind::Rectangle, FillMode::Both)
            .rasterize()
            .unwrap();
        assert_eq!(at(&r, 50, 10), Px::BLACK, "on the outline");
        assert_eq!(at(&r, 50, 35), Px::opaque(0xFF0000), "inside");
        assert_eq!(at(&r, 50, 80), Px::TRANSPARENT, "outside");
        let o = shape(ShapeKind::Rectangle, FillMode::Outline)
            .rasterize()
            .unwrap();
        assert_eq!(at(&o, 50, 35), Px::TRANSPARENT);
        // Pixels are valid premultiplied, antialiased edges included.
        for y in 0..o.0.height() as i64 {
            for x in 0..o.0.width() as i64 {
                assert!(o.0.pixel(x, y).is_valid());
            }
        }
    }

    #[test]
    fn ellipses_rounded_corners_and_lines() {
        let e = shape(ShapeKind::Ellipse, FillMode::Fill)
            .rasterize()
            .unwrap();
        assert_eq!(at(&e, 50, 35), Px::opaque(0xFF0000));
        assert_eq!(
            at(&e, 12, 12),
            Px::TRANSPARENT,
            "the box's corner is outside"
        );
        let rr = shape(ShapeKind::RoundedRectangle, FillMode::Fill)
            .rasterize()
            .unwrap();
        assert_eq!(at(&rr, 11, 11), Px::TRANSPARENT, "a rounded corner");
        assert_eq!(at(&rr, 20, 35), Px::opaque(0xFF0000));
        let l = shape(ShapeKind::Line, FillMode::Both).rasterize().unwrap();
        assert_eq!(at(&l, 50, 35), Px::BLACK, "the line's middle");
        assert_eq!(at(&l, 80, 20), Px::TRANSPARENT);
    }
}
