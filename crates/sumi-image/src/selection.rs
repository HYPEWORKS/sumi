//! Selections: a rectangle (most of them), or a mask of 8-bit coverage in the same sparse
//! tiles as layers, so selecting everything costs nothing and edges can be soft.

use std::sync::Arc;

use crate::grid::{Grid, GridTile};
use crate::{Rect, TILE, TILE_AREA};

/// 64×64 coverage values: how much of each pixel is selected.
#[derive(Clone, Debug, Default)]
pub enum MaskTile {
    /// Nothing selected.
    #[default]
    Empty,
    /// All selected.
    Full,
    Coverage(Arc<[u8; TILE_AREA]>),
}

impl MaskTile {
    pub fn coverage(&self, x: usize, y: usize) -> u8 {
        match self {
            MaskTile::Empty => 0,
            MaskTile::Full => 255,
            MaskTile::Coverage(c) => c[y * TILE + x],
        }
    }

    /// The values, to edit (an empty or full tile becomes values).
    pub fn values_mut(&mut self) -> &mut [u8; TILE_AREA] {
        let fill = match self {
            MaskTile::Empty => Some(0),
            MaskTile::Full => Some(255),
            MaskTile::Coverage(_) => None,
        };
        if let Some(v) = fill {
            *self = MaskTile::Coverage(Arc::new([v; TILE_AREA]));
        }
        match self {
            MaskTile::Coverage(c) => Arc::make_mut(c),
            _ => unreachable!("just made values"),
        }
    }

    /// Empty or Full if every value is 0 or 255.
    pub fn demoted(self) -> MaskTile {
        match &self {
            MaskTile::Coverage(c) if c.iter().all(|&v| v == 0) => MaskTile::Empty,
            MaskTile::Coverage(c) if c.iter().all(|&v| v == 255) => MaskTile::Full,
            _ => self,
        }
    }

    /// Applies `f(a, b)` to each value of two tiles.
    fn zip(a: &MaskTile, b: &MaskTile, f: impl Fn(u8, u8) -> u8) -> MaskTile {
        let mut out = a.clone();
        let values = out.values_mut();
        for (i, v) in values.iter_mut().enumerate() {
            *v = f(*v, b.coverage(i % TILE, i / TILE));
        }
        out.demoted()
    }
}

impl GridTile for MaskTile {
    fn same(&self, other: &MaskTile) -> bool {
        match (self, other) {
            (MaskTile::Empty, MaskTile::Empty) | (MaskTile::Full, MaskTile::Full) => true,
            (MaskTile::Coverage(a), MaskTile::Coverage(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    fn bytes(&self) -> usize {
        match self {
            MaskTile::Coverage(_) => TILE_AREA,
            _ => 0,
        }
    }

    fn storage_id(&self) -> Option<usize> {
        match self {
            MaskTile::Coverage(c) => Some(Arc::as_ptr(c) as *const u8 as usize),
            _ => None,
        }
    }
}

/// A selection's coverage, tile by tile.
pub type MaskGrid = Grid<MaskTile>;

impl Grid<MaskTile> {
    pub fn coverage(&self, x: i64, y: i64) -> u8 {
        if x < 0 || y < 0 || x >= i64::from(self.width()) || y >= i64::from(self.height()) {
            return 0;
        }
        let (x, y) = (x as usize, y as usize);
        self.tile((x / TILE) as u32, (y / TILE) as u32)
            .coverage(x % TILE, y % TILE)
    }

    /// The pixels with any coverage, as the rectangle around them.
    pub fn bounds(&self) -> Option<Rect> {
        let mut r = Rect::default();
        for (col, row, t) in self.tiles() {
            let b = self.tile_bounds(col, row);
            match t {
                MaskTile::Empty => {}
                MaskTile::Full => r = r.union(b),
                MaskTile::Coverage(c) => {
                    for y in 0..b.h {
                        for x in 0..b.w {
                            if c[(y as usize) * TILE + x as usize] != 0 {
                                r = r.union(Rect::new(b.x + x, b.y + y, 1, 1));
                            }
                        }
                    }
                }
            }
        }
        (!r.is_empty()).then_some(r)
    }
}

/// How a new selection combines with the one there is (Paint.NET's modifiers: none
/// replaces, Ctrl adds, Alt subtracts, Alt+right-click intersects).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Combine {
    #[default]
    Replace,
    Add,
    Subtract,
    Intersect,
}

/// What's selected. Edits apply to the selected part of a layer; with nothing selected,
/// to all of it.
#[derive(Clone, Debug, Default)]
pub enum Selection {
    /// Nothing selected: edits apply everywhere.
    #[default]
    None,
    Rect(Rect),
    Mask(MaskGrid),
}

impl Selection {
    /// A rectangle, cut to the image; nothing if that leaves nothing.
    pub fn rect(r: Rect, width: u32, height: u32) -> Selection {
        let r = r.intersect(Rect::new(0, 0, width as i32, height as i32));
        if r.is_empty() {
            Selection::None
        } else {
            Selection::Rect(r)
        }
    }

    /// The whole image.
    pub fn all(width: u32, height: u32) -> Selection {
        Selection::rect(Rect::new(0, 0, width as i32, height as i32), width, height)
    }

    /// The ellipse inside `r`, with antialiased edges (each pixel's coverage measured on
    /// four rows of samples).
    pub fn ellipse(r: Rect, width: u32, height: u32) -> Selection {
        if r.is_empty() {
            return Selection::None;
        }
        let (cx, cy) = (
            f64::from(r.x) + f64::from(r.w) / 2.0,
            f64::from(r.y) + f64::from(r.h) / 2.0,
        );
        let (rx, ry) = (f64::from(r.w) / 2.0, f64::from(r.h) / 2.0);
        // The inside of sample row `y`: [left, right).
        let span = |y: f64| {
            let t = (y - cy) / ry;
            if t.abs() >= 1.0 {
                None
            } else {
                let half = rx * (1.0 - t * t).sqrt();
                Some((cx - half, cx + half))
            }
        };
        let mut mask = MaskGrid::with_tile(width, height, MaskTile::Empty);
        let (c0, r0, c1, r1) = mask.tiles_in(r);
        for row in r0..r1 {
            for col in c0..c1 {
                let b = mask.tile_bounds(col, row);
                let mut tile = MaskTile::Empty;
                let values = tile.values_mut();
                for y in b.y..b.bottom() {
                    let spans: Vec<_> = (0..4)
                        .map(|k| span(f64::from(y) + (f64::from(k) + 0.5) / 4.0))
                        .collect();
                    for x in b.x..b.right() {
                        let (x0, x1) = (f64::from(x), f64::from(x) + 1.0);
                        let covered: f64 = spans
                            .iter()
                            .flatten()
                            .map(|&(l, r)| (x1.min(r) - x0.max(l)).max(0.0))
                            .sum();
                        values[((y - b.y) as usize) * TILE + (x - b.x) as usize] =
                            (covered / 4.0 * 255.0).round() as u8;
                    }
                }
                mask.set(col, row, tile.demoted());
            }
        }
        Selection::Mask(mask).normalized()
    }

    /// The polygon through `points` (image coordinates, closed back to the first), filled
    /// by the nonzero rule, antialiased from four rows of samples per pixel (the lasso).
    pub fn polygon(points: &[(f32, f32)], width: u32, height: u32) -> Selection {
        if points.len() < 3 {
            return Selection::None;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in points {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        let bounds = Rect::from_corners(
            x0.floor() as i32,
            y0.floor() as i32,
            x1.ceil() as i32 + 1,
            y1.ceil() as i32 + 1,
        )
        .intersect(Rect::new(0, 0, width as i32, height as i32));
        if bounds.is_empty() {
            return Selection::None;
        }
        let edges: Vec<((f32, f32), (f32, f32))> = (0..points.len())
            .map(|i| (points[i], points[(i + 1) % points.len()]))
            .collect();
        // The spans of sample row `y` inside the polygon, by the nonzero winding rule.
        let spans = |y: f32| -> Vec<(f32, f32)> {
            let mut crossings: Vec<(f32, i32)> = edges
                .iter()
                .filter(|(a, b)| (a.1 <= y) != (b.1 <= y))
                .map(|(a, b)| {
                    let x = a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0);
                    (x, if b.1 > a.1 { 1 } else { -1 })
                })
                .collect();
            crossings.sort_by(|p, q| p.0.total_cmp(&q.0));
            let mut out = Vec::new();
            let mut winding = 0;
            for w in crossings.windows(2) {
                winding += w[0].1;
                if winding != 0 {
                    out.push((w[0].0, w[1].0));
                }
            }
            out
        };
        let mut mask = MaskGrid::with_tile(width, height, MaskTile::Empty);
        let (c0, r0, c1, r1) = mask.tiles_in(bounds);
        for row in r0..r1 {
            for col in c0..c1 {
                let b = mask.tile_bounds(col, row).intersect(bounds);
                if b.is_empty() {
                    continue;
                }
                let tb = mask.tile_bounds(col, row);
                let mut tile = MaskTile::Empty;
                let values = tile.values_mut();
                for y in b.y..b.bottom() {
                    let rows: Vec<Vec<(f32, f32)>> = (0..4)
                        .map(|k| spans(y as f32 + (k as f32 + 0.5) / 4.0))
                        .collect();
                    for x in b.x..b.right() {
                        let (px0, px1) = (x as f32, x as f32 + 1.0);
                        let covered: f32 = rows
                            .iter()
                            .flatten()
                            .map(|&(l, r)| (px1.min(r) - px0.max(l)).max(0.0))
                            .sum();
                        values[((y - tb.y) as usize) * TILE + (x - tb.x) as usize] =
                            (covered / 4.0 * 255.0).round() as u8;
                    }
                }
                mask.set(col, row, tile.demoted());
            }
        }
        Selection::Mask(mask).normalized()
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Selection::None)
    }

    /// The selection moved by (`dx`, `dy`) pixels, cut to the image.
    pub fn translate(&self, dx: i32, dy: i32, width: u32, height: u32) -> Selection {
        match self {
            Selection::None => Selection::None,
            Selection::Rect(r) => {
                Selection::rect(Rect::new(r.x + dx, r.y + dy, r.w, r.h), width, height)
            }
            Selection::Mask(m) => {
                let Some(b) = m.bounds() else {
                    return Selection::None;
                };
                let target = Rect::new(b.x + dx, b.y + dy, b.w, b.h);
                let mut out = MaskGrid::with_tile(width, height, MaskTile::Empty);
                let (c0, r0, c1, r1) = out.tiles_in(target);
                for row in r0..r1 {
                    for col in c0..c1 {
                        let tb = out.tile_bounds(col, row);
                        let mut tile = MaskTile::Empty;
                        let v = tile.values_mut();
                        for y in tb.y..tb.bottom() {
                            for x in tb.x..tb.right() {
                                v[((y - tb.y) as usize) * TILE + (x - tb.x) as usize] =
                                    m.coverage(i64::from(x - dx), i64::from(y - dy));
                            }
                        }
                        out.set(col, row, tile.demoted());
                    }
                }
                Selection::Mask(out).normalized()
            }
        }
    }

    /// The selection's outline: the edges between pixels at least half selected and the
    /// rest, as horizontal and vertical segments `(x0, y0, x1, y1)` in image coordinates
    /// (on pixel boundaries), with runs along a row or column joined. What the canvas
    /// draws as the selection's outline.
    pub fn outline(&self, width: u32, height: u32) -> Vec<(i32, i32, i32, i32)> {
        match self {
            Selection::None => Vec::new(),
            Selection::Rect(r) => vec![
                (r.x, r.y, r.right(), r.y),
                (r.x, r.bottom(), r.right(), r.bottom()),
                (r.x, r.y, r.x, r.bottom()),
                (r.right(), r.y, r.right(), r.bottom()),
            ],
            Selection::Mask(m) => {
                let inside = |x: i64, y: i64| m.coverage(x, y) >= 128;
                let (w, h) = (i64::from(width), i64::from(height));
                let mut out = Vec::new();
                // Rows of horizontal edges (between y - 1 and y), then columns of vertical
                // ones; tiles that can't hold an edge are skipped.
                let busy = |col: u32, row: u32| {
                    let t = |c: i64, r: i64| {
                        if c < 0 || r < 0 || c >= i64::from(m.cols()) || r >= i64::from(m.rows()) {
                            MaskTile::Empty
                        } else {
                            m.tile(c as u32, r as u32).clone()
                        }
                    };
                    let me = t(i64::from(col), i64::from(row));
                    let around = [
                        t(i64::from(col) - 1, i64::from(row)),
                        t(i64::from(col), i64::from(row) - 1),
                        t(i64::from(col) + 1, i64::from(row)),
                        t(i64::from(col), i64::from(row) + 1),
                    ];
                    match me {
                        MaskTile::Coverage(_) => true,
                        MaskTile::Full => around.iter().any(|a| !matches!(a, MaskTile::Full)),
                        MaskTile::Empty => around.iter().any(|a| !matches!(a, MaskTile::Empty)),
                    }
                };
                for (col, row, _) in m.tiles() {
                    if !busy(col, row) {
                        continue;
                    }
                    let b = m.tile_bounds(col, row);
                    let (bx, by) = (i64::from(b.x), i64::from(b.y));
                    // Horizontal edges on the tile's rows (and its bottom edge at the image's).
                    let last_y = if b.bottom() == height as i32 {
                        by + i64::from(b.h) + 1
                    } else {
                        by + i64::from(b.h)
                    };
                    for y in by..last_y.min(h + 1) {
                        let mut start: Option<i64> = None;
                        for x in bx..=bx + i64::from(b.w) {
                            let edge = x < bx + i64::from(b.w)
                                && x < w
                                && inside(x, y) != inside(x, y - 1);
                            match (edge, start) {
                                (true, None) => start = Some(x),
                                (false, Some(s)) => {
                                    out.push((s as i32, y as i32, x as i32, y as i32));
                                    start = None;
                                }
                                _ => {}
                            }
                        }
                    }
                    let last_x = if b.right() == width as i32 {
                        bx + i64::from(b.w) + 1
                    } else {
                        bx + i64::from(b.w)
                    };
                    for x in bx..last_x.min(w + 1) {
                        let mut start: Option<i64> = None;
                        for y in by..=by + i64::from(b.h) {
                            let edge = y < by + i64::from(b.h)
                                && y < h
                                && inside(x, y) != inside(x - 1, y);
                            match (edge, start) {
                                (true, None) => start = Some(y),
                                (false, Some(s)) => {
                                    out.push((x as i32, s as i32, x as i32, y as i32));
                                    start = None;
                                }
                                _ => {}
                            }
                        }
                    }
                }
                out
            }
        }
    }

    /// How much of a pixel edits may change: everything with nothing selected.
    pub fn coverage(&self, x: i64, y: i64) -> u8 {
        match self {
            Selection::None => 255,
            Selection::Rect(r) => {
                if x >= i64::from(r.x)
                    && y >= i64::from(r.y)
                    && x < i64::from(r.right())
                    && y < i64::from(r.bottom())
                {
                    255
                } else {
                    0
                }
            }
            Selection::Mask(m) => m.coverage(x, y),
        }
    }

    /// The selected pixels' bounds; `None` when nothing is selected.
    pub fn bounds(&self) -> Option<Rect> {
        match self {
            Selection::None => None,
            Selection::Rect(r) => Some(*r),
            Selection::Mask(m) => m.bounds(),
        }
    }

    /// The coverage as a mask of an image's size.
    pub fn to_mask(&self, width: u32, height: u32) -> MaskGrid {
        match self {
            Selection::None => MaskGrid::with_tile(width, height, MaskTile::Full),
            Selection::Mask(m) => m.clone(),
            Selection::Rect(r) => {
                let mut mask = MaskGrid::with_tile(width, height, MaskTile::Empty);
                let (c0, r0, c1, r1) = mask.tiles_in(*r);
                for row in r0..r1 {
                    for col in c0..c1 {
                        let b = mask.tile_bounds(col, row);
                        let part = b.intersect(*r);
                        if part == b {
                            mask.set(col, row, MaskTile::Full);
                            continue;
                        }
                        let mut tile = MaskTile::Empty;
                        let v = tile.values_mut();
                        for y in part.y - b.y..part.bottom() - b.y {
                            let start = y as usize * TILE + (part.x - b.x) as usize;
                            v[start..start + part.w as usize].fill(255);
                        }
                        mask.set(col, row, tile);
                    }
                }
                mask
            }
        }
    }

    /// This selection combined with `other`, for an image `width` × `height`.
    pub fn combine(&self, other: &Selection, mode: Combine, width: u32, height: u32) -> Selection {
        // Nothing selected is the empty set here.
        match (mode, self, other) {
            (Combine::Replace, _, _) | (Combine::Add, Selection::None, _) => other.clone(),
            (Combine::Add | Combine::Subtract, _, Selection::None) => self.clone(),
            (Combine::Subtract | Combine::Intersect, Selection::None, _)
            | (Combine::Intersect, _, Selection::None) => Selection::None,
            (Combine::Intersect, Selection::Rect(a), Selection::Rect(b)) => {
                Selection::rect(a.intersect(*b), width, height)
            }
            (Combine::Add, Selection::Rect(a), Selection::Rect(b)) if a.union(*b) == *a => {
                self.clone()
            }
            (Combine::Add, Selection::Rect(a), Selection::Rect(b)) if a.union(*b) == *b => {
                other.clone()
            }
            _ => {
                let a = self.to_mask(width, height);
                let b = other.to_mask(width, height);
                let combined = Grid::from_fn(width, height, |col, row| {
                    let (ta, tb) = (a.tile(col, row), b.tile(col, row));
                    match mode {
                        Combine::Add => match (ta, tb) {
                            (MaskTile::Full, _) | (_, MaskTile::Empty) => ta.clone(),
                            (_, MaskTile::Full) | (MaskTile::Empty, _) => tb.clone(),
                            _ => MaskTile::zip(ta, tb, u8::max),
                        },
                        Combine::Subtract => match (ta, tb) {
                            (MaskTile::Empty, _) | (_, MaskTile::Full) => MaskTile::Empty,
                            (_, MaskTile::Empty) => ta.clone(),
                            _ => MaskTile::zip(ta, tb, |x, y| x.min(255 - y)),
                        },
                        Combine::Intersect | Combine::Replace => match (ta, tb) {
                            (MaskTile::Empty, _) | (_, MaskTile::Empty) => MaskTile::Empty,
                            (MaskTile::Full, _) => tb.clone(),
                            (_, MaskTile::Full) => ta.clone(),
                            _ => MaskTile::zip(ta, tb, u8::min),
                        },
                    }
                });
                Selection::Mask(combined).normalized()
            }
        }
    }

    /// Everything not selected (with nothing selected, still nothing).
    pub fn invert(&self, width: u32, height: u32) -> Selection {
        match self {
            Selection::None => Selection::None,
            _ => Selection::all(width, height).combine(self, Combine::Subtract, width, height),
        }
    }

    /// A mask that selects nothing is no selection; one that's exactly a rectangle (every
    /// pixel in its bounds fully selected, none outside) is that rectangle.
    fn normalized(self) -> Selection {
        let Selection::Mask(m) = &self else {
            return self;
        };
        let Some(bounds) = m.bounds() else {
            return Selection::None;
        };
        let total: u64 = m
            .tiles()
            .map(|(col, row, t)| {
                let b = m.tile_bounds(col, row);
                match t {
                    MaskTile::Empty => 0,
                    MaskTile::Full => 255 * b.area(),
                    MaskTile::Coverage(v) => (0..b.h as usize)
                        .map(|y| {
                            v[y * TILE..y * TILE + b.w as usize]
                                .iter()
                                .map(|&c| u64::from(c))
                                .sum::<u64>()
                        })
                        .sum(),
                }
            })
            .sum();
        if total == 255 * bounds.area() {
            Selection::Rect(bounds)
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 300;
    const H: u32 = 200;

    fn count(s: &Selection) -> u64 {
        let mut n = 0;
        for y in 0..H as i64 {
            for x in 0..W as i64 {
                n += u64::from(s.coverage(x, y) == 255);
            }
        }
        n
    }

    #[test]
    fn rectangles_combine() {
        let a = Selection::rect(Rect::new(10, 10, 100, 100), W, H);
        let b = Selection::rect(Rect::new(60, 60, 100, 100), W, H);
        let i = a.combine(&b, Combine::Intersect, W, H);
        assert!(matches!(i, Selection::Rect(r) if r == Rect::new(60, 60, 50, 50)));
        let u = a.combine(&b, Combine::Add, W, H);
        assert_eq!(count(&u), 100 * 100 * 2 - 50 * 50);
        assert_eq!(u.bounds(), Some(Rect::new(10, 10, 150, 150)));
        let d = a.combine(&b, Combine::Subtract, W, H);
        assert_eq!(count(&d), 100 * 100 - 50 * 50);
        assert_eq!(d.coverage(60, 60), 0);
        assert_eq!(d.coverage(59, 60), 255);
        let back = d.combine(&b, Combine::Add, W, H).combine(
            &Selection::rect(Rect::new(110, 60, 50, 50), W, H),
            Combine::Subtract,
            W,
            H,
        );
        assert_eq!(count(&back), count(&u) - 50 * 50);
        // Whole tiles make a rectangle again.
        let tiles = Selection::rect(Rect::new(0, 0, 64, 64), W, H).combine(
            &Selection::rect(Rect::new(64, 0, 64, 64), W, H),
            Combine::Add,
            W,
            H,
        );
        assert!(matches!(tiles, Selection::Rect(r) if r == Rect::new(0, 0, 128, 64)));
    }

    #[test]
    fn subtracting_everything_selects_nothing_and_invert_flips() {
        let a = Selection::rect(Rect::new(10, 10, 100, 100), W, H);
        assert!(a.combine(&a, Combine::Subtract, W, H).is_none());
        let inv = a.invert(W, H);
        assert_eq!(count(&inv), u64::from(W * H) - 100 * 100);
        assert_eq!(inv.coverage(10, 10), 0);
        assert_eq!(inv.coverage(0, 0), 255);
        let back = inv.invert(W, H);
        assert!(matches!(back, Selection::Rect(r) if r == Rect::new(10, 10, 100, 100)));
        assert!(Selection::None.invert(W, H).is_none());
        assert_eq!(Selection::None.coverage(5, 5), 255);
    }

    #[test]
    fn polygons_fill_by_winding_and_outlines_trace_edges() {
        // A triangle with half the area of its box.
        let tri = Selection::polygon(&[(10.0, 10.0), (110.0, 10.0), (10.0, 110.0)], W, H);
        let mut total = 0.0;
        for y in 0..H as i64 {
            for x in 0..W as i64 {
                total += f64::from(tri.coverage(x, y)) / 255.0;
            }
        }
        assert!((total - 5000.0).abs() < 50.0, "{total}");
        // A rectangle made as a polygon is a rectangle.
        let r = Selection::polygon(
            &[(20.0, 20.0), (60.0, 20.0), (60.0, 50.0), (20.0, 50.0)],
            W,
            H,
        );
        assert!(
            matches!(r, Selection::Rect(b) if b == Rect::new(20, 20, 40, 30)),
            "{r:?}"
        );
        // An L-shaped mask's outline is six segments long in all, around its edges.
        let l = Selection::rect(Rect::new(10, 10, 100, 20), W, H).combine(
            &Selection::rect(Rect::new(10, 10, 20, 100), W, H),
            Combine::Add,
            W,
            H,
        );
        let edges = l.outline(W, H);
        let length: i32 = edges
            .iter()
            .map(|&(x0, y0, x1, y1)| (x1 - x0) + (y1 - y0))
            .sum();
        assert_eq!(length, 2 * 100 + 2 * 100);
        assert!(edges.iter().all(|&(x0, y0, x1, y1)| x0 == x1 || y0 == y1));
    }

    #[test]
    fn translating_moves_and_cuts() {
        let r = Selection::rect(Rect::new(10, 10, 50, 50), W, H).translate(270, 0, W, H);
        assert!(matches!(r, Selection::Rect(b) if b == Rect::new(280, 10, 20, 50)));
        let e = Selection::ellipse(Rect::new(10, 10, 40, 40), W, H);
        let moved = e.translate(100, 50, W, H);
        assert_eq!(moved.coverage(130, 80), e.coverage(30, 30));
        assert_eq!(moved.coverage(111, 61), e.coverage(11, 11));
        assert_eq!(moved.bounds(), Some(Rect::new(110, 60, 40, 40)));
    }

    #[test]
    fn ellipses_are_antialiased_and_their_area_is_right() {
        let e = Selection::ellipse(Rect::new(20, 20, 200, 120), W, H);
        let mut total = 0.0;
        let mut soft = 0;
        for y in 0..H as i64 {
            for x in 0..W as i64 {
                let c = e.coverage(x, y);
                total += f64::from(c) / 255.0;
                soft += u32::from(c != 0 && c != 255);
            }
        }
        let area = std::f64::consts::PI * 100.0 * 60.0;
        assert!((total - area).abs() / area < 0.005, "{total} vs {area}");
        assert!(soft > 300, "{soft} edge pixels");
        assert_eq!(e.coverage(120, 80), 255);
        assert_eq!(e.coverage(20, 20), 0);
        assert_eq!(e.bounds(), Some(Rect::new(20, 20, 200, 120)));
    }
}
