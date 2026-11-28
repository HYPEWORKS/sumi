//! Combining rectangles and ellipses in every mode agrees, pixel by pixel, with combining
//! their coverage directly; masks that are rectangles come back as rectangles.

#![no_main]

use libfuzzer_sys::fuzz_target;
use sumi_image::{Combine, Rect, Selection};

const W: u32 = 200;
const H: u32 = 150;

fuzz_target!(|data: &[u8]| {
    let mut sel = Selection::None;
    let mut model = vec![0u8; (W * H) as usize];
    for op in data.chunks_exact(6) {
        let r = Rect::new(
            i32::from(op[1]) - 20,
            i32::from(op[2]) - 20,
            i32::from(op[3]),
            i32::from(op[4]),
        );
        let shape = if op[5] & 1 == 0 {
            Selection::rect(r, W, H)
        } else {
            Selection::ellipse(r, W, H)
        };
        let mode = [Combine::Replace, Combine::Add, Combine::Subtract, Combine::Intersect][op[0] as usize % 4];
        let next = sel.combine(&shape, mode, W, H);
        for y in 0..H as i64 {
            for x in 0..W as i64 {
                let i = (y as u32 * W + x as u32) as usize;
                // Nothing selected combines as the empty set.
                let a = if sel.is_none() { 0 } else { model[i] };
                let b = if shape.is_none() { 0 } else { shape.coverage(x, y) };
                model[i] = match mode {
                    Combine::Replace => b,
                    Combine::Add => a.max(b),
                    Combine::Subtract => a.min(255 - b),
                    Combine::Intersect => a.min(b),
                };
                let have = if next.is_none() { 0 } else { next.coverage(x, y) };
                assert_eq!(have, model[i], "{mode:?} at ({x}, {y})");
            }
        }
        if let Some(b) = next.bounds() {
            let full = b.area() == (0..H as i64).flat_map(|y| (0..W as i64).map(move |x| (x, y))).filter(|&(x, y)| next.coverage(x, y) == 255).count() as u64;
            let any_outside = (0..H as i64).flat_map(|y| (0..W as i64).map(move |x| (x, y))).any(|(x, y)| !b.contains(x as i32, y as i32) && next.coverage(x, y) != 0);
            assert!(!any_outside);
            if full && (0..H as i64).flat_map(|y| (0..W as i64).map(move |x| (x, y))).all(|(x, y)| matches!(next.coverage(x, y), 0 | 255)) {
                assert!(matches!(next, Selection::Rect(_)), "a rectangular mask is a rectangle");
            }
        }
        sel = next;
    }
});
