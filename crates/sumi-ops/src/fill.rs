//! The flood fill core the paint bucket and the magic wand share: which pixels are like
//! the one clicked, touching it or anywhere, and painting a color through a mask.

use std::sync::atomic::{AtomicBool, Ordering};

use sumi_image::{
    MaskGrid, MaskTile, Px, Rect, Row, Selection, TILE, TILE_AREA, Tile, TileGrid, div255,
};

/// Whether only pixels connected to the one clicked count, or every similar pixel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reach {
    Contiguous,
    Global,
}

/// How close two pixels have to be: the largest channel difference (premultiplied, so
/// every fully transparent pixel is alike), at most `tolerance` (0 to 255).
#[inline]
fn similar(a: u32, b: u32, tolerance: u32) -> bool {
    let d = |s: u32| ((a >> s) & 0xFF).abs_diff((b >> s) & 0xFF);
    d(0).max(d(8)).max(d(16)).max(d(24)) <= tolerance
}

/// Whether each pixel is like the seed, as bits (a `u64` per tile row of pixels: tiles
/// are 64 wide). Worked out a tile row (64 rows of pixels) at a time on every core, when
/// the fill first reaches it; a tile of one color is a whole word at once.
struct Similar<'a> {
    source: &'a TileGrid,
    seed: u32,
    tol: u32,
    words: usize,
    bits: Vec<u64>,
    ready: Vec<bool>,
}

impl<'a> Similar<'a> {
    fn new(source: &'a TileGrid, seed: u32, tol: u32) -> Similar<'a> {
        let words = source.cols() as usize;
        Similar {
            source,
            seed,
            tol,
            words,
            bits: vec![0; words * source.height() as usize],
            ready: vec![false; source.rows() as usize],
        }
    }

    fn row(&mut self, y: u32) -> &[u64] {
        let tr = (y / TILE as u32) as usize;
        if !self.ready[tr] {
            self.compute(tr as u32);
        }
        &self.bits[y as usize * self.words..(y as usize + 1) * self.words]
    }

    fn compute(&mut self, tr: u32) {
        let (source, seed, tol, words) = (self.source, self.seed, self.tol, self.words);
        let y0 = tr as usize * TILE;
        let y1 = (y0 + TILE).min(source.height() as usize);
        let band = &mut self.bits[y0 * words..y1 * words];
        let threads = crate::par::threads().min(8);
        crate::par::bands(band, words, threads, |first, rows| {
            for (k, out) in rows.chunks_mut(words).enumerate() {
                let y = y0 + first + k;
                for (col, word) in out.iter_mut().enumerate() {
                    let b = source.tile_bounds(col as u32, tr);
                    let valid = if b.w == 64 {
                        u64::MAX
                    } else {
                        (1u64 << b.w) - 1
                    };
                    *word = match source.tile(col as u32, tr).row(y % TILE) {
                        Row::Fill(px) => {
                            if similar(px.0, seed, tol) {
                                valid
                            } else {
                                0
                            }
                        }
                        Row::Pixels(p) => row_bits(&p[..b.w as usize], seed, tol),
                    };
                }
            }
        });
        self.ready[tr as usize] = true;
    }
}

/// Bit `x` set where `p[x]` is like `seed`.
fn row_bits(p: &[u32], seed: u32, tol: u32) -> u64 {
    let mut flags = [0u8; 64];
    if tol == 0 {
        for (f, &v) in flags.iter_mut().zip(p) {
            *f = u8::from(v == seed);
        }
    } else {
        for (f, &v) in flags.iter_mut().zip(p) {
            *f = u8::from(similar(v, seed, tol));
        }
    }
    flags
        .iter()
        .enumerate()
        .fold(0u64, |acc, (x, &f)| acc | (u64::from(f) << x))
}

/// Bits `[x0, x1)` of word `i` (64 pixels from `64 i`).
fn range_bits(i: usize, x0: u32, x1: u32) -> u64 {
    let (lo, hi) = (64 * i as u32, 64 * i as u32 + 64);
    let (a, b) = (x0.max(lo) - lo, x1.min(hi).saturating_sub(lo));
    if b <= a {
        return 0;
    }
    let upper = if b == 64 { u64::MAX } else { (1u64 << b) - 1 };
    upper & !((1u64 << a) - 1)
}

/// The pixels of `source` like the one at `at`, as a mask (255 in, 0 out). `tolerance` is
/// 0 (only the same color) to 1 (everything). Returns `None` if `at` is outside the image
/// or `cancel` was set (a newer request superseded it).
pub fn region(
    source: &TileGrid,
    at: (u32, u32),
    tolerance: f32,
    reach: Reach,
    cancel: &AtomicBool,
) -> Option<MaskGrid> {
    let (w, h) = (source.width(), source.height());
    if at.0 >= w || at.1 >= h {
        return None;
    }
    let seed = source.pixel(i64::from(at.0), i64::from(at.1)).0;
    let tol = (tolerance.clamp(0.0, 1.0) * 255.0).round() as u32;
    let mut mask = MaskGrid::with_tile(w, h, MaskTile::Empty);
    match reach {
        Reach::Global => {
            let mut sim = Similar::new(source, seed, tol);
            for tr in 0..source.rows() {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                sim.compute(tr);
            }
            bits_to_mask(&sim.bits, sim.words, &mut mask);
        }
        Reach::Contiguous => {
            // Scanline fill over bits: a span is a run of pixels like the seed and not yet
            // visited, found a word at a time; each span seeds the runs in the rows above
            // and below it. Visited pixels are bits too, a word per tile row.
            let words = source.cols() as usize;
            let mut visited = vec![0u64; words * h as usize];
            let mut rows = Similar::new(source, seed, tol);
            let mut stack = vec![at];
            let mut steps = 0u32;
            while let Some((x, y)) = stack.pop() {
                steps += 1;
                if steps.is_multiple_of(1024) && cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let base = y as usize * words;
                let sim = rows.row(y);
                let free = |i: usize| sim[i] & !visited[base + i];
                let (xi, xb) = (x as usize / 64, x % 64);
                if free(xi) >> xb & 1 == 0 {
                    continue;
                }
                // The run of free bits around x: left to its start, right to its end.
                let mut x0 = x;
                loop {
                    let (i, b) = (x0 as usize / 64, x0 % 64);
                    // Free bits at and below b, from b down.
                    let below = !free(i)
                        & if b == 63 {
                            u64::MAX
                        } else {
                            (1u64 << (b + 1)) - 1
                        };
                    if below != 0 {
                        x0 = 64 * i as u32 + (63 - below.leading_zeros()) + 1;
                        break;
                    }
                    if i == 0 {
                        x0 = 0;
                        break;
                    }
                    x0 = 64 * i as u32 - 1;
                }
                let mut x1 = x;
                loop {
                    let (i, b) = (x1 as usize / 64, x1 % 64);
                    let above = !free(i) & !((1u64 << b) - 1);
                    if above != 0 {
                        x1 = 64 * i as u32 + above.trailing_zeros();
                        break;
                    }
                    if i + 1 == words {
                        x1 = w;
                        break;
                    }
                    x1 = 64 * (i as u32 + 1);
                }
                let x1 = x1.min(w);
                for i in x0 as usize / 64..=(x1 as usize - 1) / 64 {
                    visited[base + i] |= range_bits(i, x0, x1);
                }
                for ny in [y.wrapping_sub(1), y + 1] {
                    if ny >= h {
                        continue;
                    }
                    let nbase = ny as usize * words;
                    let next = rows.row(ny);
                    let mut carry = false;
                    for i in x0 as usize / 64..=(x1 as usize - 1) / 64 {
                        let c = next[i] & !visited[nbase + i] & range_bits(i, x0, x1);
                        // Where a run starts: set, and the bit before isn't.
                        let starts = c & !((c << 1) | u64::from(carry));
                        let mut bits = starts;
                        while bits != 0 {
                            let b = bits.trailing_zeros();
                            stack.push((64 * i as u32 + b, ny));
                            bits &= bits - 1;
                        }
                        carry = c >> 63 == 1;
                    }
                }
            }
            bits_to_mask(&visited, words, &mut mask);
        }
    }
    Some(mask)
}

/// Bits (a word per tile row of pixels) to mask tiles: whole tiles of ones are full.
fn bits_to_mask(bits: &[u64], words: usize, mask: &mut MaskGrid) {
    for row in 0..mask.rows() {
        for col in 0..mask.cols() {
            let b = mask.tile_bounds(col, row);
            let full_word = if b.w == 64 {
                u64::MAX
            } else {
                (1u64 << b.w) - 1
            };
            let word = |y: i32| bits[(b.y + y) as usize * words + col as usize] & full_word;
            if (0..b.h).all(|y| word(y) == 0) {
                continue;
            }
            if (0..b.h).all(|y| word(y) == full_word) {
                mask.set(col, row, MaskTile::Full);
                continue;
            }
            let mut t = MaskTile::Empty;
            let v = t.values_mut();
            for y in 0..b.h {
                let bits = word(y);
                for x in 0..b.w {
                    if bits >> x & 1 == 1 {
                        v[y as usize * TILE + x as usize] = 255;
                    }
                }
            }
            mask.set(col, row, t);
        }
    }
}

/// `layer` with `color` painted through `mask` (and `selection`, if anything's selected) at
/// `opacity`: only tiles the mask touches change.
pub fn paint(
    layer: &TileGrid,
    mask: &MaskGrid,
    color: Px,
    opacity: u8,
    selection: &Selection,
) -> TileGrid {
    let sel = (!selection.is_none()).then(|| selection.to_mask(layer.width(), layer.height()));
    let work: Vec<(u32, u32, MaskTile, MaskTile)> = mask
        .tiles()
        .filter_map(|(col, row, m)| {
            let s = sel
                .as_ref()
                .map_or(MaskTile::Full, |s| s.tile(col, row).clone());
            (!matches!(m, MaskTile::Empty) && !matches!(s, MaskTile::Empty))
                .then(|| (col, row, m.clone(), s))
        })
        .collect();
    let one = |(col, row, m, s): &(u32, u32, MaskTile, MaskTile)| {
        let tile = layer.tile(*col, *row);
        let whole = matches!((m, s), (MaskTile::Full, MaskTile::Full)) && opacity == 255;
        match (whole, tile.as_uniform()) {
            // An opaque color covering the whole tile hides what was there.
            (true, _) if color.is_opaque() => Tile::uniform(color),
            (true, Some(px)) => Tile::uniform(color.over(px)),
            _ => paint_tile(tile, m, s, color, opacity),
        }
    };
    let mut done: Vec<Option<Tile>> = vec![None; work.len()];
    let threads = if work.len() < 32 {
        1
    } else {
        crate::par::threads()
    };
    crate::par::bands(&mut done, 1, threads, |first, out| {
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = Some(one(&work[first + i]));
        }
    });
    let mut out = layer.clone();
    for ((col, row, _, _), tile) in work.iter().zip(done) {
        out.set(*col, *row, tile.expect("every tile painted"));
    }
    out
}

fn paint_tile(tile: &Tile, mask: &MaskTile, sel: &MaskTile, color: Px, opacity: u8) -> Tile {
    let coverage = |m: &MaskTile| -> [u8; TILE_AREA] {
        match m {
            MaskTile::Empty => [0; TILE_AREA],
            MaskTile::Full => [255; TILE_AREA],
            MaskTile::Coverage(c) => **c,
        }
    };
    let (m, s) = (coverage(mask), coverage(sel));
    let mut t = tile.clone();
    let px = t.pixels_mut();
    for ((p, &m), &s) in px.iter_mut().zip(&m).zip(&s) {
        let a = div255(div255(u32::from(m) * u32::from(opacity)) * u32::from(s));
        if a == 255 && color.is_opaque() {
            *p = color.0;
        } else if a != 0 {
            *p = color.scale(a as u8).over(Px(*p)).0;
        }
    }
    t.demoted()
}

/// `layer` with the selected pixels removed (Delete): each pixel's alpha scaled down by
/// how much of it is selected.
pub fn erase(layer: &TileGrid, selection: &Selection) -> TileGrid {
    let mask = selection.to_mask(layer.width(), layer.height());
    let mut out = layer.clone();
    for (col, row, m) in mask.tiles() {
        match m {
            MaskTile::Empty => {}
            MaskTile::Full => out.set(col, row, Tile::Empty),
            MaskTile::Coverage(c) => {
                let mut t = layer.tile(col, row).clone();
                for (p, &cov) in t.pixels_mut().iter_mut().zip(c.iter()) {
                    *p = Px(*p).scale(255 - cov).0;
                }
                out.set(col, row, t.demoted());
            }
        }
    }
    out
}

/// The color at `at` of `source`, or the average of the `size` × `size` square around it
/// (the color picker), straight from premultiplied.
pub fn sample(source: &TileGrid, at: (i64, i64), size: u32) -> Px {
    let r = i64::from(size / 2);
    let (mut sum, mut n) = ([0u64; 4], 0u64);
    for y in at.1 - r..=at.1 + r {
        for x in at.0 - r..=at.0 + r {
            if x < 0 || y < 0 || x >= i64::from(source.width()) || y >= i64::from(source.height()) {
                continue;
            }
            let p = source.pixel(x, y);
            for (s, v) in sum.iter_mut().zip([p.a(), p.r(), p.g(), p.b()]) {
                *s += u64::from(v);
            }
            n += 1;
        }
    }
    if n == 0 {
        return Px::TRANSPARENT;
    }
    let avg = sum.map(|s| ((s + n / 2) / n) as u32);
    Px(avg[0] << 24 | avg[1] << 16 | avg[2] << 8 | avg[3])
}

/// The bounds of what a mask covers.
pub fn mask_bounds(mask: &MaskGrid) -> Option<Rect> {
    mask.bounds()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rings() -> TileGrid {
        // White, with a black ring between radius 60 and 70 around (150, 100), and a black
        // dot in the middle.
        let mut g = TileGrid::filled(300, 200, Px::WHITE);
        for y in 0..200 {
            for x in 0..300 {
                let d = (((x - 150) * (x - 150) + (y - 100) * (y - 100)) as f64).sqrt();
                if (60.0..70.0).contains(&d) || d < 5.0 {
                    g.set_pixel(x, y, Px::BLACK);
                }
            }
        }
        g
    }

    fn count(m: &MaskGrid) -> u64 {
        let mut n = 0;
        for y in 0..m.height() as i64 {
            for x in 0..m.width() as i64 {
                n += u64::from(m.coverage(x, y) == 255);
            }
        }
        n
    }

    #[test]
    fn contiguous_stops_at_edges_and_global_does_not() {
        let g = rings();
        let no = AtomicBool::new(false);
        let inside = region(&g, (150, 80), 0.0, Reach::Contiguous, &no).unwrap();
        // The disc inside the ring, less the dot.
        assert_eq!(inside.coverage(150, 50), 255);
        assert_eq!(inside.coverage(150, 100), 0, "the dot");
        assert_eq!(inside.coverage(10, 10), 0, "outside the ring");
        let outside = region(&g, (5, 5), 0.0, Reach::Contiguous, &no).unwrap();
        assert_eq!(outside.coverage(150, 50), 0);
        let all_white = region(&g, (5, 5), 0.0, Reach::Global, &no).unwrap();
        assert_eq!(count(&all_white), count(&inside) + count(&outside));
        // Everything, at full tolerance.
        let all = region(&g, (5, 5), 1.0, Reach::Contiguous, &no).unwrap();
        assert_eq!(count(&all), 300 * 200);
        // Cancelled.
        assert!(region(&g, (5, 5), 0.0, Reach::Global, &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn painting_through_a_mask_and_the_selection() {
        let g = rings();
        let no = AtomicBool::new(false);
        let m = region(&g, (150, 80), 0.0, Reach::Contiguous, &no).unwrap();
        let red = Px::opaque(0xFF0000);
        let filled = paint(&g, &m, red, 255, &Selection::None);
        assert_eq!(filled.pixel(150, 50), red);
        assert_eq!(filled.pixel(150, 100), Px::BLACK);
        assert_eq!(filled.pixel(10, 10), Px::WHITE);
        let half = Selection::rect(Rect::new(0, 0, 300, 100), 300, 200);
        let clipped = paint(&g, &m, red, 255, &half);
        assert_eq!(clipped.pixel(150, 50), red);
        assert_eq!(clipped.pixel(150, 120), Px::WHITE);
    }

    #[test]
    fn erasing_the_selection() {
        let g = TileGrid::filled(200, 100, Px::WHITE);
        let out = erase(&g, &Selection::rect(Rect::new(10, 10, 100, 50), 200, 100));
        assert_eq!(out.pixel(50, 30), Px::TRANSPARENT);
        assert_eq!(out.pixel(5, 5), Px::WHITE);
        assert_eq!(out.pixel(150, 30), Px::WHITE);
    }

    #[test]
    fn samples_average() {
        let mut g = TileGrid::filled(10, 10, Px::WHITE);
        g.set_pixel(5, 5, Px::BLACK);
        assert_eq!(sample(&g, (5, 5), 1), Px::BLACK);
        let avg = sample(&g, (5, 5), 3);
        assert_eq!(avg.r(), ((255 * 8 + 4) / 9) as u8);
        assert_eq!(sample(&g, (0, 0), 3), Px::WHITE, "only pixels inside count");
    }
}
