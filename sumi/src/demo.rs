//! A generated document for the demo and the canvas benchmark: 24 MP in 10 layers with
//! mixed blend modes. A background of gradients and grain that fades to transparency on
//! the left, with a transparent corner (empty tiles); nine layers of soft translucent
//! blobs, mostly empty tiles; and a solid band (uniform tiles). Made from a fixed seed,
//! so runs compare like with like.

use sumi_image::{BlendMode, Document, Layer, Px, TILE, Tile, TileGrid};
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

/// The background: gradients and grain, fading to transparent over the left 1500
/// pixels.
fn background(x: u32, y: u32) -> Px {
    let (fx, fy) = (x as f32, y as f32);
    let g = grain(x, y);
    let c = [
        128.0 + 110.0 * (fx * 0.0011 + fy * 0.0004).sin() + g,
        128.0 + 110.0 * (fx * 0.0007 - fy * 0.0013 + 1.0).sin() + g,
        128.0 + 110.0 * (fy * 0.0009 + 2.0).sin() + g,
    ];
    let a = (fx / 1500.0).clamp(0.0, 1.0) * 255.0;
    Px::from_straight(q(c[0]), q(c[1]), q(c[2]), q(a))
}

fn q(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Blobs over each other, each a soft-edged disc of its color.
fn blobs_at(x: u32, y: u32, blobs: &[&Blob]) -> Px {
    let (fx, fy) = (x as f32, y as f32);
    let mut acc = Px::TRANSPARENT;
    for b in blobs {
        let d = ((fx - b.x).powi(2) + (fy - b.y).powi(2)).sqrt();
        // Soft edge over the outer fifth of the radius.
        let cover = ((b.r - d) / (b.r * 0.2)).clamp(0.0, 1.0) * b.alpha;
        if cover > 0.0 {
            let [r, g, bl] = b.color.map(|c| q(c * 255.0));
            acc = Px::from_straight(r, g, bl, q(cover * 255.0)).over(acc);
        }
    }
    acc
}

/// The blend mode and opacity of blob layers 1 to 9.
const LAYERS: [(BlendMode, u8); 9] = [
    (BlendMode::Normal, 255),
    (BlendMode::Multiply, 230),
    (BlendMode::Screen, 200),
    (BlendMode::Overlay, 255),
    (BlendMode::Darken, 180),
    (BlendMode::Lighten, 220),
    (BlendMode::Additive, 160),
    (BlendMode::Difference, 140),
    (BlendMode::Normal, 255),
];

/// The document, generated on every core.
pub fn document() -> Document {
    let blobs = blobs();
    let mut layers = vec![Layer::with_tiles("Background", grid(background_tile))];
    for (i, (mode, opacity)) in LAYERS.into_iter().enumerate() {
        let mine: Vec<&Blob> = blobs.iter().skip(i).step_by(LAYERS.len()).collect();
        let last = i == LAYERS.len() - 1;
        let tiles = grid(|col, row| blob_tile(col, row, &mine, last));
        let mut layer = Layer::with_tiles(format!("Layer {}", i + 2), tiles);
        layer.blend = mode;
        layer.opacity = opacity;
        layers.push(layer);
    }
    Document::from_layers(WIDTH, HEIGHT, layers)
}

/// A grid of tiles made by `tile`, in parallel.
fn grid(tile: impl Fn(u32, u32) -> Tile + Sync) -> TileGrid {
    let cols = WIDTH.div_ceil(TILE as u32);
    let rows = HEIGHT.div_ceil(TILE as u32);
    let mut tiles = vec![Tile::Empty; (cols * rows) as usize];
    par::bands(&mut tiles, cols as usize, par::threads(), |first, band| {
        for (i, slot) in band.iter_mut().enumerate() {
            let (col, row) = (
                (i % cols as usize) as u32,
                (first + i / cols as usize) as u32,
            );
            *slot = tile(col, row);
        }
    });
    let mut tiles = tiles.into_iter();
    TileGrid::from_fn(WIDTH, HEIGHT, |_, _| tiles.next().unwrap_or_default())
}

/// A tile of pixels from `px(x, y)`, cut to the image.
fn tile_of(col: u32, row: u32, px: impl Fn(u32, u32) -> Px) -> Tile {
    let (x0, y0) = (col * TILE as u32, row * TILE as u32);
    let mut t = Tile::Empty;
    let p = t.pixels_mut();
    for y in 0..TILE as u32 {
        for x in 0..TILE as u32 {
            let (ix, iy) = (x0 + x, y0 + y);
            if ix < WIDTH && iy < HEIGHT {
                p[(y * TILE as u32 + x) as usize] = px(ix, iy).0;
            }
        }
    }
    t.demoted()
}

fn background_tile(col: u32, row: u32) -> Tile {
    // A transparent corner.
    if col < 10 && row < 10 {
        return Tile::Empty;
    }
    tile_of(col, row, background)
}

fn blob_tile(col: u32, row: u32, blobs: &[&Blob], band: bool) -> Tile {
    let (x0, y0) = (col * TILE as u32, row * TILE as u32);
    // A solid band across the image.
    if band && (3200..3456).contains(&y0) && x0 >= 1536 {
        return Tile::uniform(Px::opaque(0x2B_2A27));
    }
    let side = TILE as f32;
    let near: Vec<&Blob> = blobs
        .iter()
        .copied()
        .filter(|b| {
            let cx = (b.x - x0 as f32).clamp(0.0, side);
            let cy = (b.y - y0 as f32).clamp(0.0, side);
            (b.x - x0 as f32 - cx).powi(2) + (b.y - y0 as f32 - cy).powi(2) < b.r * b.r
        })
        .collect();
    if near.is_empty() {
        return Tile::Empty;
    }
    tile_of(col, row, |x, y| blobs_at(x, y, &near))
}
