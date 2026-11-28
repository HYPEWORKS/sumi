//! Blending any two valid pixels in any mode at any opacity gives a valid premultiplied
//! pixel, and blending over or under nothing changes nothing.

#![no_main]

use libfuzzer_sys::fuzz_target;
use sumi_image::blend::{blend, blend_row};
use sumi_image::{BlendMode, Px};

fuzz_target!(|data: &[u8]| {
    let Some((head, rest)) = data.split_first() else {
        return;
    };
    let mode = BlendMode::ALL[*head as usize % BlendMode::ALL.len()];
    for chunk in rest.chunks_exact(9) {
        let s = Px::from_straight(chunk[0], chunk[1], chunk[2], chunk[3]);
        let d = Px::from_straight(chunk[4], chunk[5], chunk[6], chunk[7]);
        let opacity = chunk[8];
        let out = blend(mode, s.scale(opacity), d);
        assert!(out.is_valid(), "{mode:?} {s:?} over {d:?} at {opacity}: {out:?}");
        assert!(out.a() >= d.a(), "blending never makes a pixel more transparent");
        assert_eq!(blend(mode, Px::TRANSPARENT, d), d);
        assert_eq!(blend(mode, s, Px::TRANSPARENT), s);
        let mut row = [d.0];
        blend_row(mode, opacity, &[s.0], &mut row);
        assert_eq!(row[0], out.0);
    }
});
