//! Pixel snapshot tests: images rendered from the image model, compared byte for byte
//! with PNGs checked in next to this file. CPU output is deterministic, so any change is
//! a change in behavior. `SUMI_BLESS=1 cargo test` writes them anew after a deliberate
//! change; look at them before committing.

use std::path::PathBuf;

use sumi_image::blend::blend;
use sumi_image::{BlendMode, Px};

/// Compares `pixels` (`0x00RRGGBB`) with the snapshot `name`, or writes it when blessing
/// or when there's none yet.
fn snapshot(name: &str, width: u32, height: u32, pixels: &[u32]) {
    let png = fude_render::png::encode_rgb(width, height, pixels);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/snapshots")
        .join(format!("{name}.png"));
    let bless = std::env::var_os("SUMI_BLESS").is_some();
    match std::fs::read(&path) {
        Ok(old) if !bless => assert!(
            old == png,
            "{name} differs from {}; if that's intended, run with SUMI_BLESS=1 and look at it",
            path.display()
        ),
        _ => {
            std::fs::write(&path, png).expect("writing the snapshot");
            eprintln!("wrote {}", path.display());
        }
    }
}

/// A pixel over the 8-pixel checkerboard the canvas draws transparency on.
fn on_checker(p: Px, x: u32, y: u32) -> u32 {
    let checker = if (x / 8 + y / 8).is_multiple_of(2) {
        Px::WHITE
    } else {
        Px::opaque(0xCC_CCCC)
    };
    p.over(checker).0 & 0x00FF_FFFF
}

/// Each blend mode in a 64×64 cell, four across: below, a red to green ramp across, opaque
/// in the top half and partly transparent in the bottom; above, a dark to light ramp down
/// whose opacity rises across each half of the cell.
#[test]
fn blend_modes() {
    const CELL: u32 = 64;
    let (w, h) = (CELL * 4, CELL * 2);
    let mut pixels = vec![0u32; (w * h) as usize];
    for (k, mode) in BlendMode::ALL.into_iter().enumerate() {
        let (cx, cy) = ((k as u32 % 4) * CELL, (k as u32 / 4) * CELL);
        for y in 0..CELL {
            for x in 0..CELL {
                let below = Px::from_straight(
                    (x * 4) as u8,
                    255 - (x * 4) as u8,
                    128,
                    if y < 32 { 255 } else { 160 },
                );
                let above = Px::from_straight(
                    (y * 4) as u8,
                    (y * 4) as u8,
                    255 - (y * 4) as u8,
                    64 + ((x % 32) * 6) as u8,
                );
                let out = blend(mode, above, below);
                pixels[((cy + y) * w + cx + x) as usize] = on_checker(out, cx + x, cy + y);
            }
        }
    }
    snapshot("blend-modes", w, h, &pixels);
}
