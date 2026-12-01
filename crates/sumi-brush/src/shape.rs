//! Shapes: lines, arrows, rectangles, rounded rectangles and ellipses, rasterized with
//! `tiny-skia` into a small grid of their own, to be placed over a layer.

use sumi_image::{Px, Rect as ImageRect, TILE, Tile, TileGrid};
use tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShapeKind {
    Line,
    Arrow,
    Rectangle,
    RoundedRectangle,
    Ellipse,
}

impl ShapeKind {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Line | Self::Arrow)
    }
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
    /// A line's ends, an arrow's tail and tip, or opposite corners, in image coordinates.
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

/// Scratch pixmaps stay small even when the shape spans the canvas. A whole number of
/// tiles per side lets their output go directly into the shape's sparse grid.
const BLOCK: usize = 8 * TILE;

impl Shape {
    fn path(&self) -> Option<Path> {
        if self.kind.is_open() {
            let (ax, ay) = self.a;
            let (bx, by) = self.b;
            let mut pb = PathBuilder::new();
            pb.move_to(ax, ay);
            pb.line_to(bx, by);
            if self.kind == ShapeKind::Arrow {
                let (dx, dy) = (bx - ax, by - ay);
                let length = dx.hypot(dy);
                if length == 0.0 {
                    return None;
                }
                // The head grows with the shaft width and fits within even a short drag.
                let depth = (4.0 * self.width).max(8.0).min(length * 0.5);
                let (back_x, back_y) = (depth * (dx / length), depth * (dy / length));
                let (cx, cy) = (bx - back_x, by - back_y);
                pb.move_to(cx - back_y * 0.5, cy + back_x * 0.5);
                pb.line_to(bx, by);
                pb.line_to(cx + back_y * 0.5, cy - back_x * 0.5);
            }
            return pb.finish();
        }
        let (x0, x1) = (self.a.0.min(self.b.0), self.a.0.max(self.b.0));
        let (y0, y1) = (self.a.1.min(self.b.1), self.a.1.max(self.b.1));
        let rect = Rect::from_ltrb(x0, y0, x1.max(x0 + 0.01), y1.max(y0 + 0.01))?;
        match self.kind {
            ShapeKind::Ellipse => PathBuilder::from_oval(rect),
            ShapeKind::RoundedRectangle => rounded(rect, self.radius),
            _ => Some(PathBuilder::from_rect(rect)),
        }
    }

    /// Whether the point lies in the shape's editing box or within `slop` pixels of it.
    pub fn in_bounds(&self, at: (f32, f32), slop: f32) -> bool {
        self.path().is_some_and(|path| {
            let r = path.bounds();
            at.0 >= r.left() - slop
                && at.0 <= r.right() + slop
                && at.1 >= r.top() - slop
                && at.1 <= r.bottom() + slop
        })
    }

    /// The shape drawn into a grid of its own, and where that grid's top-left goes in the
    /// image. `None` if there's nothing to draw.
    pub fn rasterize(&self) -> Option<(TileGrid, (i32, i32))> {
        self.draw(None)
    }

    /// Draws only the part of the shape inside the canvas.
    pub fn rasterize_clipped(&self, clip: ImageRect) -> Option<(TileGrid, (i32, i32))> {
        self.draw(Some(clip))
    }

    fn draw(&self, clip: Option<ImageRect>) -> Option<(TileGrid, (i32, i32))> {
        let path = self.path()?;
        let bounds = path.bounds();
        let pad = self.width / 2.0 + 2.0;
        let mut left = (bounds.left() - pad).floor() as i32;
        let mut top = (bounds.top() - pad).floor() as i32;
        let mut right = (bounds.right() + pad).ceil() as i32;
        let mut bottom = (bounds.bottom() + pad).ceil() as i32;
        if let Some(clip) = clip {
            left = left.max(clip.x);
            top = top.max(clip.y);
            right = right.min(clip.right());
            bottom = bottom.min(clip.bottom());
        }
        if left >= right || top >= bottom {
            return None;
        }
        let (w, h) = (
            right.checked_sub(left)? as u32,
            bottom.checked_sub(top)? as u32,
        );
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
        // Stroking the entire arrow first keeps its translucent shaft and head a single
        // fill, even across rasterization block boundaries.
        let outline = if self.kind == ShapeKind::Arrow {
            Some(path.stroke(&stroke, 1.0)?)
        } else {
            None
        };
        let (ink, fill) = (paint(self.outline), paint(self.fill));
        let mut grid = TileGrid::new(w, h);
        for y in (0..h).step_by(BLOCK) {
            for x in (0..w).step_by(BLOCK) {
                let bw = (w - x).min(BLOCK as u32);
                let bh = (h - y).min(BLOCK as u32);
                let block = ImageRect::new(left + x as i32, top + y as i32, bw as i32, bh as i32);
                if self.kind.is_open()
                    && (w > BLOCK as u32 || h > BLOCK as u32)
                    && !self.crosses_block(block)
                {
                    continue;
                }
                let mut pixmap = Pixmap::new(bw, bh)?;
                let to = Transform::from_translate(-(block.x as f32), -(block.y as f32));
                if !self.kind.is_open() && self.fill_mode != FillMode::Outline {
                    pixmap.fill_path(&path, &fill, FillRule::Winding, to, None);
                }
                if let Some(outline) = &outline {
                    pixmap.fill_path(outline, &ink, FillRule::Winding, to, None);
                } else if self.kind.is_open() || self.fill_mode != FillMode::Fill {
                    pixmap.stroke_path(&path, &ink, &stroke, to, None);
                }
                copy_tiles(&pixmap, &mut grid, x / TILE as u32, y / TILE as u32);
            }
        }
        Some((grid, (left, top)))
    }

    /// Whether the shaft's line passes close enough to a block for the stroke or an
    /// arrow wing to touch it. Distant blocks of a diagonal arrow stay empty.
    fn crosses_block(&self, block: ImageRect) -> bool {
        let (dx, dy) = (
            f64::from(self.b.0 - self.a.0),
            f64::from(self.b.1 - self.a.1),
        );
        let (hw, hh) = (f64::from(block.w) / 2.0, f64::from(block.h) / 2.0);
        let cx = f64::from(block.x) + hw - f64::from(self.a.0);
        let cy = f64::from(block.y) + hh - f64::from(self.a.1);
        let mut margin = f64::from(self.width / 2.0 + 2.0);
        if self.kind == ShapeKind::Arrow {
            margin += f64::from((2.0 * self.width).max(4.0));
        }
        // Project onto the shaft's normal. The rectangle's projected half-width is
        // |dy|*hw + |dx|*hh in these unnormalized coordinates.
        (dx * cy - dy * cx).abs() <= dy.abs() * hw + dx.abs() * hh + margin * dx.hypot(dy)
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

/// Copies a tile-aligned block of premultiplied RGBA to the shape grid.
fn copy_tiles(pixmap: &Pixmap, grid: &mut TileGrid, col0: u32, row0: u32) {
    let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
    let data = pixmap.data();
    for row in 0..h.div_ceil(TILE) {
        for col in 0..w.div_ceil(TILE) {
            let mut tile = Tile::Empty;
            let px = tile.pixels_mut();
            for y in 0..TILE.min(h - row * TILE) {
                let sy = row * TILE + y;
                for x in 0..TILE.min(w - col * TILE) {
                    let sx = col * TILE + x;
                    let s = &data[(sy * w + sx) * 4..][..4];
                    px[y * TILE + x] = u32::from(s[3]) << 24
                        | u32::from(s[0]) << 16
                        | u32::from(s[1]) << 8
                        | u32::from(s[2]);
                }
            }
            grid.set(col0 + col as u32, row0 + row as u32, tile.demoted());
        }
    }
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

    #[test]
    fn arrowhead_follows_the_drag_direction_and_fits_short_arrows() {
        let mut s = shape(ShapeKind::Arrow, FillMode::Fill);
        s.a = (12.5, 30.5);
        s.b = (72.5, 30.5);
        let arrow = s.rasterize().unwrap();
        assert_eq!(at(&arrow, 40, 30), Px::BLACK);
        for y in [22, 38] {
            assert_eq!(at(&arrow, 56, y), Px::BLACK);
            assert_eq!(at(&arrow, 28, y), Px::TRANSPARENT);
        }

        // Where the shaft and head meet, a translucent color is applied only once.
        for width in [1.0, 4.0] {
            let thin = Shape {
                width,
                outline: Px::BLACK.scale(128),
                ..s
            };
            let (grid, _) = thin.rasterize().unwrap();
            for y in 0..i64::from(grid.height()) {
                for x in 0..i64::from(grid.width()) {
                    assert!(grid.pixel(x, y).a() <= 128, "width {width}");
                }
            }
        }

        std::mem::swap(&mut s.a, &mut s.b);
        let reversed = s.rasterize().unwrap();
        for y in [22, 38] {
            assert_eq!(at(&reversed, 28, y), Px::BLACK);
            assert_eq!(at(&reversed, 56, y), Px::TRANSPARENT);
        }

        s.b = (72.5, 22.5);
        let short = s.rasterize().unwrap();
        assert_eq!(at(&short, 74, 26), Px::BLACK);
        assert_eq!(at(&short, 80, 38), Px::TRANSPARENT);
        s.b = s.a;
        assert!(s.rasterize().is_none());
    }

    #[test]
    fn long_arrows_keep_the_head_and_shaft_when_clipped() {
        let mut s = shape(ShapeKind::Arrow, FillMode::Outline);
        for (tail, tip, wing) in [(10, 20_500, 20_484), (20_500, 10, 26)] {
            s.a = (tail as f32 + 0.5, 40.5);
            s.b = (tip as f32 + 0.5, 40.5);
            let full = s.rasterize().unwrap();
            for x in [tail, tip, 516, 517, 10_000] {
                assert_eq!(at(&full, x, 40), Px::BLACK);
            }
            let clip = ImageRect::new(tip as i32 - 20, 25, 41, 31);
            let clipped = s.rasterize_clipped(clip).unwrap();
            for y in [32, 48] {
                assert_eq!(at(&full, wing, y), Px::BLACK);
                assert_eq!(at(&clipped, wing, y), Px::BLACK);
            }
            assert!(clipped.0.width() <= clip.w as u32);
            assert_eq!(at(&clipped, 10_000, 40), Px::TRANSPARENT);
        }
    }
}
