//! Pixels: RGBA8, premultiplied, sRGB, one `u32` each.

/// A premultiplied RGBA8 pixel, `0xAARRGGBB`: every color channel is at most the alpha.
///
/// Premultiplied makes compositing and resampling correct (a transparent pixel's color
/// can't bleed into its neighbors) and cheap (blending is one multiply per channel).
/// Conversion to straight alpha happens only at the codec boundary.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Px(pub u32);

impl Px {
    pub const TRANSPARENT: Px = Px(0);
    pub const WHITE: Px = Px(0xFFFF_FFFF);
    pub const BLACK: Px = Px(0xFF00_0000);

    /// An opaque pixel from `0xRRGGBB`.
    pub const fn opaque(rgb: u32) -> Px {
        Px(0xFF00_0000 | (rgb & 0x00FF_FFFF))
    }

    /// From straight (unpremultiplied) components, rounding to nearest.
    pub const fn from_straight(r: u8, g: u8, b: u8, a: u8) -> Px {
        let a32 = a as u32;
        let (r, g, b) = (
            div255(r as u32 * a32),
            div255(g as u32 * a32),
            div255(b as u32 * a32),
        );
        Px((a32 << 24) | (r << 16) | (g << 8) | b)
    }

    /// Straight components `[r, g, b, a]`, rounding to nearest. A fully transparent
    /// pixel has no color, and comes back black.
    pub const fn to_straight(self) -> [u8; 4] {
        let a = self.a() as u32;
        if a == 0 {
            return [0, 0, 0, 0];
        }
        [
            unpremultiply(self.r(), a),
            unpremultiply(self.g(), a),
            unpremultiply(self.b(), a),
            a as u8,
        ]
    }

    pub const fn a(self) -> u8 {
        (self.0 >> 24) as u8
    }

    pub const fn r(self) -> u8 {
        (self.0 >> 16) as u8
    }

    pub const fn g(self) -> u8 {
        (self.0 >> 8) as u8
    }

    pub const fn b(self) -> u8 {
        self.0 as u8
    }

    pub const fn is_opaque(self) -> bool {
        self.a() == 255
    }

    /// Whether the color channels are at most the alpha, as premultiplied pixels' are.
    pub const fn is_valid(self) -> bool {
        let a = self.a();
        self.r() <= a && self.g() <= a && self.b() <= a
    }

    /// This pixel with its alpha (and so its color) scaled by `alpha / 255`.
    pub const fn scale(self, alpha: u8) -> Px {
        Px(scale(self.0, alpha as u32))
    }

    /// `self` over `below` (Porter-Duff source-over).
    pub const fn over(self, below: Px) -> Px {
        let a = self.a() as u32;
        if a == 255 {
            return self;
        }
        Px(self.0 + scale(below.0, 255 - a))
    }
}

impl std::fmt::Debug for Px {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Px({:08X})", self.0)
    }
}

const fn unpremultiply(c: u8, a: u32) -> u8 {
    (((c as u32) * 255 + a / 2) / a) as u8
}

/// `x / 255`, rounded to nearest, for `x` up to 255 × 255.
pub const fn div255(x: u32) -> u32 {
    let x = x + 128;
    (x + (x >> 8)) >> 8
}

/// All four channels of `0xAARRGGBB` times `f / 255`, each rounded to nearest. Two
/// channels at a time, in 16-bit lanes of one `u32`, as fude-render blends.
pub const fn scale(p: u32, f: u32) -> u32 {
    let rb = (p & 0x00FF_00FF) * f + 0x0080_0080;
    let rb = ((rb + ((rb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
    let ag = ((p >> 8) & 0x00FF_00FF) * f + 0x0080_0080;
    let ag = (ag + ((ag >> 8) & 0x00FF_00FF)) & 0xFF00_FF00;
    rb | ag
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn div255_rounds_to_nearest_everywhere() {
        for x in 0..=255 * 255 {
            assert_eq!(div255(x), (x as f64 / 255.0).round() as u32, "{x}");
        }
    }

    #[test]
    fn scale_matches_per_channel_rounding() {
        let samples = [
            0u32,
            0xFF00_0000,
            0x8040_2010,
            0xFFFF_FFFF,
            0x7F7F_7F7F,
            0x0102_0304,
        ];
        for p in samples {
            for f in 0..=255 {
                let expect = (0..4).fold(0, |acc, i| {
                    let c = (p >> (i * 8)) & 0xFF;
                    acc | (div255(c * f) << (i * 8))
                });
                assert_eq!(scale(p, f), expect, "{p:08X} × {f}");
            }
        }
    }

    #[test]
    fn premultiplying_round_trips_where_alpha_allows() {
        for a in [255u8, 128, 64, 1] {
            for c in 0..=255u8 {
                let p = Px::from_straight(c, c / 2, 255 - c, a);
                assert!(p.is_valid());
                let [r, ..] = p.to_straight();
                if a == 255 {
                    assert_eq!(r, c);
                } else {
                    // Low alpha keeps fewer distinct colors (ARCHITECTURE.md, "Risks").
                    let step = 255.0 / f64::from(a);
                    assert!(
                        (f64::from(r) - f64::from(c)).abs() <= step,
                        "{c} at {a}: {r}"
                    );
                }
            }
        }
        assert_eq!(Px::from_straight(10, 20, 30, 0), Px::TRANSPARENT);
    }

    #[test]
    fn over() {
        let half_red = Px::from_straight(255, 0, 0, 128);
        assert_eq!(half_red.over(Px::WHITE), Px(0xFFFF_7F7F));
        assert_eq!(Px::WHITE.over(half_red), Px::WHITE);
        assert_eq!(Px::TRANSPARENT.over(half_red), half_red);
        assert_eq!(half_red.over(Px::TRANSPARENT), half_red);
    }
}
