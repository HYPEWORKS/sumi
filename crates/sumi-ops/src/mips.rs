//! Building a tile's mip chain: each level is a 2×2 box filter of the one above.

use std::sync::Arc;

use sumi_image::{MIP_AREA, MIP_LEVELS, Mip, MipGrid, TILE, TILE_AREA, Tile, TileGrid, level_size};

use crate::par;

/// Every tile's mip chain, built in parallel.
pub fn build_grid(grid: &TileGrid) -> MipGrid {
    let (cols, rows) = (grid.cols(), grid.rows());
    let mut mips: Vec<Option<Mip>> = vec![None; (cols * rows) as usize];
    // Threads only for enough pixel tiles to be worth starting them: a blank canvas
    // (all one color) builds in microseconds on this one.
    let pixel_tiles = grid
        .tiles()
        .filter(|(_, _, t)| t.as_uniform().is_none())
        .count();
    let bands = par::threads().min(pixel_tiles / 64 + 1);
    par::bands(&mut mips, cols as usize, bands, |first, band| {
        for (i, slot) in band.iter_mut().enumerate() {
            let (col, row) = (
                (i % cols as usize) as u32,
                (first + i / cols as usize) as u32,
            );
            let (_, _, w, h) = grid.tile_bounds(col, row);
            *slot = Some(build(grid.tile(col, row), w as usize, h as usize));
        }
    });
    MipGrid::from_vec(cols, rows, mips)
}

/// The mip chain of `tile`, of which the top-left `width` × `height` pixels are inside
/// the image (edge tiles are cut by its right and bottom edges).
///
/// Pixels outside the image don't count: the last column and row inside are repeated
/// over them first, so edge pixels zoomed out keep their color instead of fading.
pub fn build(tile: &Tile, width: usize, height: usize) -> Mip {
    if let Some(mip) = Mip::of_uniform(tile) {
        return mip;
    }
    let Tile::Pixels(pixels) = tile else {
        unreachable!("not uniform")
    };
    let mut levels = Arc::new([0u32; MIP_AREA]);
    let out = Arc::get_mut(&mut levels).expect("new");
    let (width, height) = (width.clamp(1, TILE), height.clamp(1, TILE));
    if width == TILE && height == TILE {
        halve(&pixels[..], TILE, Mip::level_mut(out, 1));
    } else {
        let mut edged = [0u32; TILE_AREA];
        for y in 0..TILE {
            let src = y.min(height - 1) * TILE;
            let row = &mut edged[y * TILE..(y + 1) * TILE];
            row[..width].copy_from_slice(&pixels[src..src + width]);
            row[width..].fill(pixels[src + width - 1]);
        }
        halve(&edged, TILE, Mip::level_mut(out, 1));
    }
    for level in 2..=MIP_LEVELS {
        let above = Mip::level(out, level - 1).to_vec();
        halve(&above, level_size(level - 1), Mip::level_mut(out, level));
    }
    Mip::Levels(levels)
}

/// `src` (`size` × `size`) at half the size into `dst`: each pixel the average of four,
/// per channel, rounded to nearest. Premultiplied pixels average correctly as they are.
fn halve(src: &[u32], size: usize, dst: &mut [u32]) {
    const M: u32 = 0x00FF_00FF;
    let half = size / 2;
    for y in 0..half {
        let (r0, r1) = (
            &src[2 * y * size..][..size],
            &src[(2 * y + 1) * size..][..size],
        );
        for (x, d) in dst[y * half..(y + 1) * half].iter_mut().enumerate() {
            let (a, b, c, e) = (r0[2 * x], r0[2 * x + 1], r1[2 * x], r1[2 * x + 1]);
            let rb = ((a & M) + (b & M) + (c & M) + (e & M) + 0x0002_0002) >> 2;
            let ag = ((a >> 8 & M) + (b >> 8 & M) + (c >> 8 & M) + (e >> 8 & M) + 0x0002_0002) >> 2;
            *d = (rb & M) | ((ag & M) << 8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumi_image::{Px, Row};

    fn row_of(mip: &Mip, level: usize, y: usize) -> Vec<u32> {
        match mip.row(level, y) {
            Row::Fill(px) => vec![px.0; level_size(level)],
            Row::Pixels(p) => p.to_vec(),
        }
    }

    #[test]
    fn a_checkerboard_averages_to_gray() {
        let mut t = Tile::Empty;
        let p = t.pixels_mut();
        for (i, px) in p.iter_mut().enumerate() {
            *px = if (i % TILE + i / TILE).is_multiple_of(2) {
                Px::WHITE.0
            } else {
                Px::BLACK.0
            };
        }
        let mip = build(&t, TILE, TILE);
        for level in 1..=MIP_LEVELS {
            for v in row_of(&mip, level, 0) {
                // (255 + 255 + 0 + 0 + 2) / 4 = 128, then stays.
                assert_eq!(v, 0xFF80_8080, "level {level}");
            }
        }
    }

    #[test]
    fn premultiplied_pixels_stay_valid() {
        let mut t = Tile::Empty;
        for (i, px) in t.pixels_mut().iter_mut().enumerate() {
            let a = (i * 7 % 256) as u8;
            *px = Px::from_straight(255, (i % 256) as u8, 0, a).0;
        }
        let mip = build(&t, TILE, TILE);
        for level in 1..=MIP_LEVELS {
            for y in 0..level_size(level) {
                assert!(row_of(&mip, level, y).iter().all(|&v| Px(v).is_valid()));
            }
        }
    }

    #[test]
    fn edges_ignore_pixels_outside_the_image() {
        let mut t = Tile::Empty;
        let p = t.pixels_mut();
        for y in 0..10 {
            p[y * TILE..y * TILE + 3].fill(Px::WHITE.0);
        }
        // 3 × 10 pixels inside, all white: every level is white.
        let mip = build(&t, 3, 10);
        assert_eq!(row_of(&mip, 6, 0), vec![Px::WHITE.0]);
        assert_eq!(row_of(&mip, 1, 31)[31], Px::WHITE.0);
        assert!(matches!(
            build(&Tile::Empty, 64, 64),
            Mip::Uniform(Px::TRANSPARENT)
        ));
    }
}
