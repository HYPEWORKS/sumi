//! Dabs: the round coverage masks a brush stamps along its path.

use std::collections::HashMap;
use std::sync::Arc;

/// One dab's coverage, `side` × `side`, with its top-left at `origin` from the integer
/// pixel the dab was placed at.
#[derive(Debug)]
pub struct DabMask {
    pub side: usize,
    pub origin: i32,
    pub coverage: Vec<u8>,
}

/// What a dab mask depends on.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Key {
    /// Diameter in quarter pixels.
    size: u32,
    hardness: u8,
    /// Subpixel offset of the center, in quarter pixels (0 to 3).
    dx: u8,
    dy: u8,
    antialias: bool,
}

/// Dab masks, generated on first use and kept: a stroke at one size and hardness stamps
/// the same 16 masks (one per quarter-pixel offset) over and over.
#[derive(Default)]
pub struct DabCache {
    masks: HashMap<Key, Arc<DabMask>>,
}

impl DabCache {
    /// The mask of a dab of diameter `size` and `hardness` (0 to 1) centered at
    /// (`x`, `y`), and the pixel its top-left lands on.
    pub fn dab(
        &mut self,
        size: f32,
        hardness: f32,
        antialias: bool,
        x: f32,
        y: f32,
    ) -> (Arc<DabMask>, i32, i32) {
        let size = size.clamp(1.0, 2000.0);
        let (fx, fy) = (x.floor(), y.floor());
        let q = |f: f32| (((f * 4.0).round() as i32).clamp(0, 3)) as u8;
        let key = Key {
            size: (size * 4.0).round() as u32,
            hardness: (hardness.clamp(0.0, 1.0) * 255.0).round() as u8,
            dx: q(x - fx),
            dy: q(y - fy),
            antialias,
        };
        if self.masks.len() > 512 {
            self.masks.clear();
        }
        let mask = self
            .masks
            .entry(key)
            .or_insert_with(|| Arc::new(make(key)))
            .clone();
        (
            mask.clone(),
            fx as i32 + mask.origin,
            fy as i32 + mask.origin,
        )
    }
}

/// The coverage of a round dab at distance `d` from its center, for radius `r`.
fn coverage(d: f32, r: f32, hardness: f32, antialias: bool) -> f32 {
    if !antialias {
        return if d <= r { 1.0 } else { 0.0 };
    }
    // Antialiased edge at the radius, and a soft falloff from `hardness` of it outwards.
    let edge = (r + 0.5 - d).clamp(0.0, 1.0);
    let inner = r * hardness;
    let soft = if d <= inner || hardness >= 1.0 {
        1.0
    } else {
        let t = ((d - inner) / (r - inner)).clamp(0.0, 1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    };
    edge * soft
}

fn make(key: Key) -> DabMask {
    let size = key.size as f32 / 4.0;
    let r = size / 2.0;
    let hardness = f32::from(key.hardness) / 255.0;
    let (cx, cy) = (f32::from(key.dx) / 4.0, f32::from(key.dy) / 4.0);
    // The pixels within r + 1 of the center, which is in pixel (0, 0) at (cx, cy).
    let reach = r.ceil() as i32 + 1;
    let side = (2 * reach + 1) as usize;
    let mut coverage_px = vec![0u8; side * side];
    for j in 0..side {
        for i in 0..side {
            let px = (i as i32 - reach) as f32 + 0.5 - cx;
            let py = (j as i32 - reach) as f32 + 0.5 - cy;
            let d = (px * px + py * py).sqrt();
            coverage_px[j * side + i] =
                (coverage(d, r, hardness, key.antialias) * 255.0).round() as u8;
        }
    }
    DabMask {
        side,
        origin: -reach,
        coverage: coverage_px,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(m: &DabMask) -> f32 {
        m.coverage.iter().map(|&c| f32::from(c) / 255.0).sum()
    }

    #[test]
    fn a_hard_dab_covers_its_area() {
        let mut cache = DabCache::default();
        for size in [4.0f32, 10.0, 31.0, 100.0] {
            let (m, _, _) = cache.dab(size, 1.0, true, 50.5, 50.5);
            let area = std::f32::consts::PI * size * size / 4.0;
            assert!(
                (sum(&m) - area).abs() / area < 0.05,
                "{size}: {} vs {area}",
                sum(&m)
            );
        }
    }

    #[test]
    fn softer_dabs_cover_less_and_fade_out() {
        let mut cache = DabCache::default();
        let (hard, _, _) = cache.dab(40.0, 1.0, true, 0.0, 0.0);
        let (soft, _, _) = cache.dab(40.0, 0.0, true, 0.5, 0.5);
        assert!(sum(&soft) < sum(&hard) * 0.6);
        // The center is fully covered either way.
        let c = soft.side / 2;
        assert_eq!(soft.coverage[c * soft.side + c], 255);
    }

    #[test]
    fn aliased_dabs_are_all_or_nothing_and_masks_are_reused() {
        let mut cache = DabCache::default();
        let (m, x, y) = cache.dab(9.0, 0.3, false, 10.0, 20.0);
        assert!(m.coverage.iter().all(|&c| c == 0 || c == 255));
        assert_eq!((x, y), (10 + m.origin, 20 + m.origin));
        let (again, _, _) = cache.dab(9.0, 0.3, false, 33.0, 7.0);
        assert!(Arc::ptr_eq(&m, &again));
    }
}
