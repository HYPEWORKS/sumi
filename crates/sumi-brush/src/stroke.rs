//! A stroke: dabs along a smoothed path, accumulated in a buffer of its own until it's
//! merged into the layer once, when it ends.

use std::collections::HashSet;

use sumi_image::{MaskGrid, MaskTile, Px, Rect, Selection, TILE, TILE_AREA, Tile, div255};

use crate::dab::DabCache;

/// What a stroke does to the layer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StrokeMode {
    /// Paints its color over the layer.
    Paint,
    /// Removes the layer's pixels (destination-out).
    Erase,
}

/// The tip that draws the stroke.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tip {
    /// Round dabs of `size` pixels across along a smoothed path, `spacing` apart (a
    /// fraction of the size).
    Round {
        size: f32,
        hardness: f32,
        antialias: bool,
        spacing: f32,
    },
    /// One pixel, aliased, along straight lines between pointer samples (MS Paint's).
    Pencil,
}

/// A stroke in progress.
///
/// Dabs accumulate into the stroke's coverage by maximum, not addition, so overlapping
/// dabs never go past the stroke's opacity. The layer is untouched until the stroke
/// ends: [`Stroke::apply`] gives what a layer tile looks like with the stroke merged,
/// for the preview and, once, for the commit. Cancelling is free.
pub struct Stroke {
    pub color: Px,
    pub opacity: u8,
    pub mode: StrokeMode,
    pub tip: Tip,
    width: u32,
    height: u32,
    coverage: MaskGrid,
    /// The selection the stroke is clipped by (nothing selected: no clipping).
    selection: Option<MaskGrid>,
    /// Tiles changed since [`Stroke::take_dirty`], and since the stroke began.
    dirty: HashSet<(u32, u32)>,
    touched: HashSet<(u32, u32)>,
    /// Pointer samples so far, and how far past the last dab the path has gone.
    points: Vec<(f32, f32)>,
    carry: f32,
    dabs: DabCache,
}

impl Stroke {
    /// A stroke on an image `width` × `height`, clipped by `selection`.
    pub fn new(
        width: u32,
        height: u32,
        tip: Tip,
        color: Px,
        opacity: u8,
        mode: StrokeMode,
        selection: &Selection,
    ) -> Stroke {
        Stroke {
            color,
            opacity,
            mode,
            tip,
            width,
            height,
            coverage: MaskGrid::with_tile(width, height, MaskTile::Empty),
            selection: (!selection.is_none()).then(|| selection.to_mask(width, height)),
            dirty: HashSet::new(),
            touched: HashSet::new(),
            points: Vec::new(),
            carry: 0.0,
            dabs: DabCache::default(),
        }
    }

    /// Adds a pointer sample (image coordinates), stamping the path up to it.
    pub fn point(&mut self, x: f32, y: f32) {
        if self.points.last() == Some(&(x, y)) {
            return;
        }
        self.points.push((x, y));
        let n = self.points.len();
        match self.tip {
            Tip::Pencil => {
                if n == 1 {
                    self.pixel(x.floor() as i32, y.floor() as i32);
                } else {
                    let (a, b) = (self.points[n - 2], self.points[n - 1]);
                    self.line(a, b);
                }
            }
            Tip::Round { size, spacing, .. } => {
                if n == 1 {
                    self.stamp(x, y);
                    return;
                }
                // Centripetal Catmull-Rom through the samples: the segment to the newest
                // point uses its predecessor and, past it, its own continuation, so the
                // newest point is reached at once (no frame of lag).
                let p1 = self.points[n - 2];
                let p2 = self.points[n - 1];
                let p0 = if n >= 3 { self.points[n - 3] } else { p1 };
                let p3 = (2.0 * p2.0 - p1.0, 2.0 * p2.1 - p1.1);
                let step = (size * spacing).max(1.0);
                let len = ((p2.0 - p1.0).powi(2) + (p2.1 - p1.1).powi(2)).sqrt();
                let pieces = (len / 2.0).ceil().max(1.0) as usize;
                let mut prev = p1;
                for k in 1..=pieces {
                    let t = k as f32 / pieces as f32;
                    let next = catmull_rom(p0, p1, p2, p3, t);
                    let d = ((next.0 - prev.0).powi(2) + (next.1 - prev.1).powi(2)).sqrt();
                    // Dabs every `step` along the way, carrying what's left over.
                    let mut at = step - self.carry;
                    while at <= d {
                        let f = at / d;
                        self.stamp(
                            prev.0 + (next.0 - prev.0) * f,
                            prev.1 + (next.1 - prev.1) * f,
                        );
                        at += step;
                    }
                    self.carry = d - (at - step);
                    prev = next;
                }
            }
        }
    }

    /// Ends the stroke at its last point: a dab there, which spacing may have left a
    /// little short of it.
    pub fn finish(&mut self) {
        if let (Tip::Round { .. }, Some(&(x, y))) = (self.tip, self.points.last())
            && self.points.len() > 1
            && self.carry > 0.0
        {
            self.stamp(x, y);
            self.carry = 0.0;
        }
    }

    /// A straight line from the last point to (`x`, `y`) (Shift+click), without
    /// smoothing.
    pub fn line_to(&mut self, x: f32, y: f32) {
        let Some(&from) = self.points.last() else {
            self.point(x, y);
            return;
        };
        let to = (x, y);
        match self.tip {
            Tip::Pencil => self.line(from, to),
            Tip::Round { size, spacing, .. } => {
                let step = (size * spacing).max(1.0);
                let d = ((to.0 - from.0).powi(2) + (to.1 - from.1).powi(2)).sqrt();
                let mut at = step;
                while at <= d {
                    let f = at / d;
                    self.stamp(from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
                    at += step;
                }
                self.stamp(to.0, to.1);
                self.carry = 0.0;
            }
        }
        self.points.push(to);
    }

    /// One pixel of the pencil.
    fn pixel(&mut self, x: i32, y: i32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let (col, row) = (x as u32 / TILE as u32, y as u32 / TILE as u32);
        let i = (y as usize % TILE) * TILE + x as usize % TILE;
        self.coverage.tile_mut(col, row).values_mut()[i] = 255;
        self.dirty.insert((col, row));
        self.touched.insert((col, row));
    }

    /// A one-pixel Bresenham line between two points (the first already drawn).
    fn line(&mut self, a: (f32, f32), b: (f32, f32)) {
        let (mut x0, mut y0) = (a.0.floor() as i32, a.1.floor() as i32);
        let (x1, y1) = (b.0.floor() as i32, b.1.floor() as i32);
        let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
        let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
        let mut err = dx + dy;
        loop {
            self.pixel(x0, y0);
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }

    /// Stamps one round dab centered at (`x`, `y`).
    fn stamp(&mut self, x: f32, y: f32) {
        let Tip::Round {
            size,
            hardness,
            antialias,
            ..
        } = self.tip
        else {
            return;
        };
        let (mask, left, top) = self.dabs.dab(size, hardness, antialias, x, y);
        let r = Rect::new(left, top, mask.side as i32, mask.side as i32);
        let (c0, r0, c1, r1) = self.coverage.tiles_in(r);
        for row in r0..r1 {
            for col in c0..c1 {
                let b = self.coverage.tile_bounds(col, row);
                let part = b.intersect(r);
                if part.is_empty() {
                    continue;
                }
                let values = self.coverage.tile_mut(col, row).values_mut();
                for y in part.y..part.bottom() {
                    let src = &mask.coverage
                        [(y - top) as usize * mask.side + (part.x - left) as usize..]
                        [..part.w as usize];
                    let start = (y - b.y) as usize * TILE + (part.x - b.x) as usize;
                    for (d, &s) in values[start..start + part.w as usize].iter_mut().zip(src) {
                        *d = (*d).max(s);
                    }
                }
                self.dirty.insert((col, row));
                self.touched.insert((col, row));
            }
        }
    }

    /// The tiles changed since the last call.
    pub fn take_dirty(&mut self) -> Vec<(u32, u32)> {
        let mut v: Vec<_> = self.dirty.drain().collect();
        v.sort_unstable();
        v
    }

    /// Every tile the stroke has changed.
    pub fn touched(&self) -> Vec<(u32, u32)> {
        let mut v: Vec<_> = self.touched.iter().copied().collect();
        v.sort_unstable();
        v
    }

    /// The bounds of a tile, in image pixels.
    pub fn tile_bounds(&self, col: u32, row: u32) -> Rect {
        self.coverage.tile_bounds(col, row)
    }

    /// The layer tile `original` at (`col`, `row`) with the stroke merged in: what the
    /// preview shows during the stroke, and what the layer gets when it ends.
    pub fn apply(&self, original: &Tile, col: u32, row: u32) -> Tile {
        let cov = self.coverage.tile(col, row);
        if matches!(cov, MaskTile::Empty) {
            return original.clone();
        }
        let sel = self.selection.as_ref().map(|m| m.tile(col, row));
        if matches!(sel, Some(MaskTile::Empty)) {
            return original.clone();
        }
        let opacity = u32::from(self.opacity);
        let mut out = original.clone();
        let px = out.pixels_mut();
        for (i, d) in px.iter_mut().enumerate().take(TILE_AREA) {
            let mut a = div255(u32::from(cov.coverage(i % TILE, i / TILE)) * opacity);
            if let Some(s) = sel {
                a = div255(a * u32::from(s.coverage(i % TILE, i / TILE)));
            }
            if a == 0 {
                continue;
            }
            let dst = Px(*d);
            *d = match self.mode {
                StrokeMode::Paint => self.color.scale(a as u8).over(dst).0,
                StrokeMode::Erase => dst.scale(255 - a as u8).0,
            };
        }
        out.demoted()
    }
}

/// A point on the centripetal Catmull-Rom spline from `p1` (t = 0) to `p2` (t = 1).
fn catmull_rom(
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    p3: (f32, f32),
    t: f32,
) -> (f32, f32) {
    let knot = |a: (f32, f32), b: (f32, f32)| {
        ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2))
            .sqrt()
            .sqrt()
            .max(1e-4)
    };
    let t0 = 0.0;
    let t1 = t0 + knot(p0, p1);
    let t2 = t1 + knot(p1, p2);
    let t3 = t2 + knot(p2, p3);
    let t = t1 + (t2 - t1) * t;
    let lerp = |a: (f32, f32), b: (f32, f32), ta: f32, tb: f32| {
        let (wa, wb) = ((tb - t) / (tb - ta), (t - ta) / (tb - ta));
        (a.0 * wa + b.0 * wb, a.1 * wa + b.1 * wb)
    };
    let a1 = lerp(p0, p1, t0, t1);
    let a2 = lerp(p1, p2, t1, t2);
    let a3 = lerp(p2, p3, t2, t3);
    let b1 = lerp(a1, a2, t0, t2);
    let b2 = lerp(a2, a3, t1, t3);
    lerp(b1, b2, t1, t2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brush(size: f32) -> Tip {
        Tip::Round {
            size,
            hardness: 1.0,
            antialias: true,
            spacing: 0.15,
        }
    }

    fn stroke(tip: Tip, opacity: u8) -> Stroke {
        Stroke::new(
            500,
            300,
            tip,
            Px::BLACK,
            opacity,
            StrokeMode::Paint,
            &Selection::None,
        )
    }

    /// The layer (white) with the stroke merged, at a pixel.
    fn painted(s: &Stroke, x: u32, y: u32) -> Px {
        let (col, row) = (x / 64, y / 64);
        s.apply(&Tile::uniform(Px::WHITE), col, row)
            .pixel(x as usize % 64, y as usize % 64)
    }

    #[test]
    fn overlapping_dabs_never_go_past_the_stroke_opacity() {
        let mut s = stroke(brush(20.0), 128);
        // Back and forth over the same spot many times.
        for i in 0..40 {
            s.point(100.0 + (i % 2) as f32 * 30.0, 100.0);
        }
        let p = painted(&s, 115, 100);
        // Black at 50% over white: 127 or 128 whatever the overlap.
        assert!((127..=128).contains(&p.r()), "{p:?}");
    }

    #[test]
    fn a_fast_flick_is_a_line_not_dots() {
        let mut s = stroke(brush(6.0), 255);
        s.point(10.0, 150.0);
        s.point(490.0, 150.0);
        for x in 10..490 {
            assert_eq!(painted(&s, x, 150), Px::BLACK, "gap at {x}");
        }
        // Touched every tile along the way.
        assert_eq!(s.touched().len(), 8);
    }

    #[test]
    fn the_curve_passes_through_the_samples() {
        let mut s = stroke(brush(3.0), 255);
        let pts = [(50.0, 50.0), (150.0, 120.0), (250.0, 60.0), (350.0, 200.0)];
        for &(x, y) in &pts {
            s.point(x, y);
        }
        s.finish();
        for &(x, y) in &pts {
            assert_eq!(painted(&s, x as u32, y as u32), Px::BLACK, "({x}, {y})");
        }
    }

    #[test]
    fn the_pencil_draws_single_pixels() {
        let mut s = stroke(Tip::Pencil, 255);
        s.point(10.5, 10.5);
        s.point(20.5, 15.5);
        let black: usize = (0..30)
            .flat_map(|y| (0..30).map(move |x| (x, y)))
            .filter(|&(x, y)| painted(&s, x, y) == Px::BLACK)
            .count();
        assert_eq!(black, 11, "one pixel per step along the longer axis");
        assert_eq!(painted(&s, 10, 10), Px::BLACK);
        assert_eq!(painted(&s, 20, 15), Px::BLACK);
    }

    #[test]
    fn the_selection_clips_and_erasing_removes() {
        let sel = Selection::rect(Rect::new(0, 0, 100, 300), 500, 300);
        let mut s = Stroke::new(
            500,
            300,
            brush(10.0),
            Px::BLACK,
            255,
            StrokeMode::Paint,
            &sel,
        );
        s.point(50.0, 50.0);
        s.line_to(150.0, 50.0);
        assert_eq!(painted(&s, 90, 50), Px::BLACK);
        assert_eq!(painted(&s, 110, 50), Px::WHITE);
        let mut e = Stroke::new(
            500,
            300,
            brush(10.0),
            Px::BLACK,
            255,
            StrokeMode::Erase,
            &Selection::None,
        );
        e.point(50.0, 50.0);
        assert_eq!(painted(&e, 50, 50), Px::TRANSPARENT);
        assert_eq!(painted(&e, 80, 50), Px::WHITE);
    }
}
