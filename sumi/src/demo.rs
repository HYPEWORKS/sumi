//! A generated image for the demo and the canvas benchmark: 24 MP of gradients, grain,
//! soft translucent blobs, a transparent corner (empty tiles), a fade to transparency and
//! a solid band (uniform tiles). Made from a fixed seed, so runs compare like with like.

use sumi_image::{Px, TILE, Tile, TileGrid};
use sumi_ops::par;

pub const WIDTH: u32 = 6000;
pub const HEIGHT: u32 = 4000;

struct Blob {
    x: f32,
    y: f32,
    r: f32,
    color: [f32; 3],
    alpha: f32,
}

/// A small, fast, deterministic generator (SplitMix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn blobs() -> Vec<Blob> {
    let mut rng = Rng(0x05EE_D0F5_u64);
    (0..60)
        .map(|_| Blob {
            x: rng.unit() * WIDTH as f32,
            y: rng.unit() * HEIGHT as f32,
            r: 80.0 + rng.unit() * 520.0,
            color: [rng.unit(), rng.unit(), rng.unit()],
            alpha: 0.35 + rng.unit() * 0.6,
        })
        .collect()
}

/// Grain: a hash of the position, -8 to 7.
fn grain(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(0x27D4_EB2D) ^ y.wrapping_mul(0x1656_67B1);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    (h & 15) as f32 - 8.0
}

fn pixel(x: u32, y: u32, blobs: &[&Blob]) -> Px {
    let (fx, fy) = (x as f32, y as f32);
    let g = grain(x, y);
    let mut c = [
        128.0 + 110.0 * (fx * 0.0011 + fy * 0.0004).sin() + g,
        128.0 + 110.0 * (fx * 0.0007 - fy * 0.0013 + 1.0).sin() + g,
        128.0 + 110.0 * (fy * 0.0009 + 2.0).sin() + g,
    ];
    for b in blobs {
        let d = ((fx - b.x).powi(2) + (fy - b.y).powi(2)).sqrt();
        // Soft edge over the outer fifth of the radius.
        let cover = ((b.r - d) / (b.r * 0.2)).clamp(0.0, 1.0) * b.alpha;
        if cover > 0.0 {
            for (ch, bc) in c.iter_mut().zip(b.color) {
                *ch += (bc * 255.0 - *ch) * cover;
            }
        }
    }
    // The left 1500 pixels fade to transparent.
    let a = (fx / 1500.0).clamp(0.0, 1.0) * 255.0;
    let q = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    Px::from_straight(q(c[0]), q(c[1]), q(c[2]), q(a))
}

/// The image, generated on every core.
pub fn image() -> TileGrid {
    let blobs = blobs();
    let cols = WIDTH.div_ceil(TILE as u32);
    let rows = HEIGHT.div_ceil(TILE as u32);
    let mut tiles = vec![Tile::Empty; (cols * rows) as usize];
    par::bands(&mut tiles, cols as usize, par::threads(), |first, band| {
        for (i, slot) in band.iter_mut().enumerate() {
            let (col, row) = (
                (i % cols as usize) as u32,
                (first + i / cols as usize) as u32,
            );
            *slot = tile(col, row, &blobs);
        }
    });
    let mut tiles = tiles.into_iter();
    TileGrid::from_fn(WIDTH, HEIGHT, |_, _| tiles.next().unwrap_or_default())
}

fn tile(col: u32, row: u32, blobs: &[Blob]) -> Tile {
    let (x0, y0) = (col * TILE as u32, row * TILE as u32);
    // A transparent corner, and a solid band across the image.
    if x0 < 640 && y0 < 640 {
        return Tile::Empty;
    }
    if (3200..3456).contains(&y0) && x0 >= 1536 {
        return Tile::uniform(Px::opaque(0x2B_2A27));
    }
    let side = TILE as f32;
    let near: Vec<&Blob> = blobs
        .iter()
        .filter(|b| {
            let cx = (b.x - x0 as f32).clamp(0.0, side);
            let cy = (b.y - y0 as f32).clamp(0.0, side);
            (b.x - x0 as f32 - cx).powi(2) + (b.y - y0 as f32 - cy).powi(2) < b.r * b.r
        })
        .collect();
    let mut t = Tile::Empty;
    let p = t.pixels_mut();
    for y in 0..TILE as u32 {
        for x in 0..TILE as u32 {
            let (ix, iy) = (x0 + x, y0 + y);
            if ix < WIDTH && iy < HEIGHT {
                p[(y * TILE as u32 + x) as usize] = pixel(ix, iy, &near).0;
            }
        }
    }
    t.demoted()
}
