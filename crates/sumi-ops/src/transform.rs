//! Moving pixels: lifting what's selected out of a layer, and placing pixels over a layer
//! at an offset (a floating selection, a paste). Moves are by whole pixels, so nothing is
//! resampled.

use sumi_image::{Px, Rect, Selection, TILE, Tile, TileGrid};

use crate::par;

/// The selected pixels of `layer`, each scaled by how much of it is selected, cut out as a
/// grid of their bounds' size, and where those bounds are. Nothing selected lifts the
/// whole layer.
pub fn lift(layer: &TileGrid, selection: &Selection) -> Option<(TileGrid, Rect)> {
    let (w, h) = (layer.width(), layer.height());
    let bounds = match selection {
        Selection::None => Rect::new(0, 0, w as i32, h as i32),
        s => s.bounds()?,
    };
    let mask = (!selection.is_none()).then(|| selection.to_mask(w, h));
    let out = TileGrid::from_fn(bounds.w as u32, bounds.h as u32, |col, row| {
        let mut t = Tile::Empty;
        let px = t.pixels_mut();
        let (x0, y0) = (
            bounds.x + col as i32 * TILE as i32,
            bounds.y + row as i32 * TILE as i32,
        );
        for y in 0..TILE as i32 {
            for x in 0..TILE as i32 {
                let (sx, sy) = (i64::from(x0 + x), i64::from(y0 + y));
                if sx >= i64::from(bounds.right()) || sy >= i64::from(bounds.bottom()) {
                    continue;
                }
                let p = layer.pixel(sx, sy);
                let cov = mask.as_ref().map_or(255, |m| m.coverage(sx, sy));
                px[(y as usize) * TILE + x as usize] = p.scale(cov).0;
            }
        }
        t.demoted()
    });
    Some((out, bounds))
}

/// `dst` with `src` (its own small grid) placed over it with its top-left at `at`: only
/// the tiles it covers change, done on every core.
pub fn place(dst: &TileGrid, src: &TileGrid, at: (i32, i32)) -> TileGrid {
    let area = Rect::new(at.0, at.1, src.width() as i32, src.height() as i32);
    let (c0, r0, c1, r1) = dst.tiles_in(area);
    let tiles: Vec<(u32, u32)> = (r0..r1)
        .flat_map(|r| (c0..c1).map(move |c| (c, r)))
        .collect();
    let one = |&(col, row): &(u32, u32)| {
        let b = dst.tile_bounds(col, row);
        let mut t = dst.tile(col, row).clone();
        let part = b.intersect(area);
        // A sparse source (such as a long diagonal arrow) can cover many destination
        // tiles without touching their pixels. Keep their storage shared.
        let src_part = Rect::new(part.x - at.0, part.y - at.1, part.w, part.h);
        let (sc0, sr0, sc1, sr1) = src.tiles_in(src_part);
        if (sr0..sr1).all(|r| (sc0..sc1).all(|c| src.tile(c, r).is_empty())) {
            return t;
        }
        let px = t.pixels_mut();
        for y in part.y..part.bottom() {
            for x in part.x..part.right() {
                let s = src.pixel(i64::from(x - at.0), i64::from(y - at.1));
                if s.a() == 0 {
                    continue;
                }
                let i = ((y - b.y) as usize) * TILE + (x - b.x) as usize;
                px[i] = s.over(Px(px[i])).0;
            }
        }
        t.demoted()
    };
    let mut done: Vec<Option<Tile>> = vec![None; tiles.len()];
    let threads = if tiles.len() < 16 { 1 } else { par::threads() };
    par::bands(&mut done, 1, threads, |first, out| {
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = Some(one(&tiles[first + i]));
        }
    });
    let mut out = dst.clone();
    for (&(c, r), t) in tiles.iter().zip(done) {
        out.set(c, r, t.expect("placed"));
    }
    out
}

/// Straight-alpha RGBA rows of a grid (for the clipboard).
pub fn to_rgba(grid: &TileGrid) -> Vec<u8> {
    let (w, h) = (grid.width() as usize, grid.height() as usize);
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            out[(y * w + x) * 4..][..4]
                .copy_from_slice(&grid.pixel(x as i64, y as i64).to_straight());
        }
    }
    out
}

/// A grid from straight-alpha RGBA rows (from the clipboard).
pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> TileGrid {
    TileGrid::from_fn(width, height, |col, row| {
        let mut t = Tile::Empty;
        let px = t.pixels_mut();
        for y in 0..TILE {
            for x in 0..TILE {
                let (ix, iy) = (col as usize * TILE + x, row as usize * TILE + y);
                if ix < width as usize && iy < height as usize {
                    let s = &rgba[(iy * width as usize + ix) * 4..][..4];
                    px[y * TILE + x] = Px::from_straight(s[0], s[1], s[2], s[3]).0;
                }
            }
        }
        t.demoted()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lift_and_place_move_pixels() {
        let mut g = TileGrid::filled(300, 200, Px::WHITE);
        g.fill_rect(Rect::new(10, 10, 20, 20), Px::BLACK);
        let sel = Selection::rect(Rect::new(10, 10, 20, 20), 300, 200);
        let (pixels, bounds) = lift(&g, &sel).unwrap();
        assert_eq!(bounds, Rect::new(10, 10, 20, 20));
        assert_eq!((pixels.width(), pixels.height()), (20, 20));
        let hole = crate::fill::erase(&g, &sel);
        let moved = place(&hole, &pixels, (150, 100));
        assert_eq!(moved.pixel(150, 100), Px::BLACK);
        assert_eq!(moved.pixel(169, 119), Px::BLACK);
        assert_eq!(moved.pixel(170, 100), Px::WHITE);
        assert_eq!(moved.pixel(15, 15), Px::TRANSPARENT, "where it was");
        // Past the edges is cut off.
        let edge = place(&hole, &pixels, (290, -5));
        assert_eq!(edge.pixel(299, 0), Px::BLACK);
    }

    #[test]
    fn rgba_round_trips() {
        let mut g = TileGrid::new(70, 3);
        g.set_pixel(65, 2, Px::from_straight(10, 20, 30, 128));
        let back = from_rgba(70, 3, &to_rgba(&g));
        assert_eq!(back.pixel(65, 2), g.pixel(65, 2));
        assert_eq!(back.pixel(0, 0), Px::TRANSPARENT);
    }
}
