//! Blend modes: how a layer combines with what's below it.
//!
//! Every mode works on premultiplied pixels with the W3C compositing formula
//! `co = cs·(1 − ab) + cb·(1 − as) + as·ab·B(Cs, Cb)`, where `B` is the mode's mix of the
//! unpremultiplied colors; `as·ab·B` is written in premultiplied terms so nothing is
//! divided. Alpha is always `as + ab − as·ab`. Integer arithmetic, rounded to nearest,
//! so results are exact and the same on every machine (pixel snapshot tests compare
//! them byte for byte).

use crate::{Px, div255};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    /// Adds the colors, up to white (linear dodge).
    Additive,
    Difference,
}

impl BlendMode {
    pub const ALL: [BlendMode; 8] = [
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::Darken,
        BlendMode::Lighten,
        BlendMode::Additive,
        BlendMode::Difference,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BlendMode::Normal => "Normal",
            BlendMode::Multiply => "Multiply",
            BlendMode::Screen => "Screen",
            BlendMode::Overlay => "Overlay",
            BlendMode::Darken => "Darken",
            BlendMode::Lighten => "Lighten",
            BlendMode::Additive => "Additive",
            BlendMode::Difference => "Difference",
        }
    }

    /// The name files use (OpenRaster's `composite-op`, the native format).
    pub fn id(self) -> &'static str {
        match self {
            BlendMode::Normal => "svg:src-over",
            BlendMode::Multiply => "svg:multiply",
            BlendMode::Screen => "svg:screen",
            BlendMode::Overlay => "svg:overlay",
            BlendMode::Darken => "svg:darken",
            BlendMode::Lighten => "svg:lighten",
            BlendMode::Additive => "svg:plus",
            BlendMode::Difference => "svg:difference",
        }
    }

    pub fn from_id(id: &str) -> Option<BlendMode> {
        BlendMode::ALL.into_iter().find(|m| m.id() == id)
    }
}

/// `src` (already scaled by its layer's opacity) blended over `dst` with `mode`.
#[inline]
pub fn blend(mode: BlendMode, src: Px, dst: Px) -> Px {
    let sa = u32::from(src.a());
    if sa == 0 {
        return dst;
    }
    let da = u32::from(dst.a());
    if mode == BlendMode::Normal || da == 0 {
        return src.over(dst);
    }
    let a = sa + da - div255(sa * da);
    let ch = |shift: u32| {
        let s = (src.0 >> shift) & 0xFF;
        let d = (dst.0 >> shift) & 0xFF;
        // cs·(1 − ab) + cb·(1 − as), the parts outside the overlap.
        let outside = div255(s * (255 - da)) + div255(d * (255 - sa));
        // as·ab·B(Cs, Cb), in premultiplied terms (all ×255²), then /255.
        let mixed = match mode {
            BlendMode::Normal => unreachable!(),
            BlendMode::Multiply => s * d,
            // Saturating where valid (premultiplied) input can't go below zero anyway.
            BlendMode::Screen => (s * da + d * sa).saturating_sub(s * d),
            BlendMode::Overlay => {
                if 2 * d <= da {
                    2 * s * d
                } else {
                    (sa * da).saturating_sub(2 * da.saturating_sub(d) * sa.saturating_sub(s))
                }
            }
            BlendMode::Darken => (s * da).min(d * sa),
            BlendMode::Lighten => (s * da).max(d * sa),
            BlendMode::Additive => (s * da + d * sa).min(sa * da),
            BlendMode::Difference => (s * da).abs_diff(d * sa),
        };
        (outside + div255(mixed)).min(a)
    };
    Px((a << 24) | (ch(16) << 16) | (ch(8) << 8) | ch(0))
}

/// Blends a row of `src` pixels into `dst` with `mode` at `opacity`.
pub fn blend_row(mode: BlendMode, opacity: u8, src: &[u32], dst: &mut [u32]) {
    match (mode, opacity) {
        (BlendMode::Normal, 255) => {
            for (d, &s) in dst.iter_mut().zip(src) {
                *d = Px(s).over(Px(*d)).0;
            }
        }
        _ => {
            for (d, &s) in dst.iter_mut().zip(src) {
                *d = blend(mode, Px(s).scale(opacity), Px(*d)).0;
            }
        }
    }
}

/// Blends one color into a row.
pub fn blend_fill(mode: BlendMode, opacity: u8, src: Px, dst: &mut [u32]) {
    let s = src.scale(opacity);
    for d in dst.iter_mut() {
        *d = blend(mode, s, Px(*d)).0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The W3C formula in floating point, on unpremultiplied colors.
    fn reference(mode: BlendMode, src: Px, dst: Px) -> [f64; 4] {
        let f = |c: u8| f64::from(c) / 255.0;
        let (sa, da) = (f(src.a()), f(dst.a()));
        let un = |c: u8, a: f64| if a == 0.0 { 0.0 } else { f(c) / a };
        let s = [un(src.r(), sa), un(src.g(), sa), un(src.b(), sa)];
        let d = [un(dst.r(), da), un(dst.g(), da), un(dst.b(), da)];
        let a = sa + da - sa * da;
        let mut out = [0.0; 4];
        for i in 0..3 {
            let (cs, cb) = (s[i], d[i]);
            let b = match mode {
                BlendMode::Normal => cs,
                BlendMode::Multiply => cs * cb,
                BlendMode::Screen => cs + cb - cs * cb,
                BlendMode::Overlay => {
                    if cb <= 0.5 {
                        2.0 * cs * cb
                    } else {
                        1.0 - 2.0 * (1.0 - cs) * (1.0 - cb)
                    }
                }
                BlendMode::Darken => cs.min(cb),
                BlendMode::Lighten => cs.max(cb),
                BlendMode::Additive => (cs + cb).min(1.0),
                BlendMode::Difference => (cs - cb).abs(),
            };
            out[i] = sa * cs * (1.0 - da) + da * cb * (1.0 - sa) + sa * da * b;
        }
        out[3] = a;
        out.map(|v| v * 255.0)
    }

    fn pixels() -> Vec<Px> {
        let mut v = vec![Px::TRANSPARENT, Px::WHITE, Px::BLACK];
        for a in [1u8, 64, 128, 200, 255] {
            for (r, g, b) in [(255, 0, 0), (30, 140, 250), (128, 128, 128), (250, 250, 10)] {
                v.push(Px::from_straight(r, g, b, a));
            }
        }
        v
    }

    #[test]
    fn every_mode_matches_the_formula_and_stays_valid() {
        for mode in BlendMode::ALL {
            for &s in &pixels() {
                for &d in &pixels() {
                    let got = blend(mode, s, d);
                    assert!(got.is_valid(), "{mode:?} {s:?} over {d:?} = {got:?}");
                    let want = reference(mode, s, d);
                    let have = [got.r(), got.g(), got.b(), got.a()].map(f64::from);
                    for (h, w) in have.iter().zip(want) {
                        // Each of up to three rounded terms can be off by half.
                        assert!(
                            (h - w).abs() <= 2.0,
                            "{mode:?} {s:?} over {d:?}: {have:?} vs {want:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn over_transparent_every_mode_is_the_source() {
        for mode in BlendMode::ALL {
            for &s in &pixels() {
                assert_eq!(blend(mode, s, Px::TRANSPARENT), s, "{mode:?}");
                assert_eq!(blend(mode, Px::TRANSPARENT, s), s, "{mode:?}");
            }
        }
    }

    #[test]
    fn ids_round_trip() {
        for mode in BlendMode::ALL {
            assert_eq!(BlendMode::from_id(mode.id()), Some(mode));
        }
    }
}
