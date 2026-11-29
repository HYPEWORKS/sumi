//! `cargo run --release -p sumi-ops --example bench`: the flood fill budget (a 4000×4000
//! region in under 50 ms) and compositing.

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use sumi_image::{Px, Rect, Selection, TileGrid};
use sumi_ops::fill::{Reach, paint, region};

fn main() {
    // A 6000×4000 image: a 4000×4000 white square with grain around it, and a black frame
    // so the fill stays inside.
    let mut g = TileGrid::filled(6000, 4000, Px::opaque(0x808080));
    g.fill_rect(Rect::new(1000, 0, 4000, 4000), Px::WHITE);
    for y in (0..4000).step_by(7) {
        g.set_pixel(999, y, Px::BLACK);
        g.set_pixel(5000, y, Px::BLACK);
    }
    // Pixels everywhere in the square too, so no tile is uniform: the worst case.
    for y in (0..4000).step_by(64) {
        for x in (1000..5000).step_by(64) {
            g.set_pixel(x + 3, y + 3, Px::opaque(0xFEFEFE));
        }
    }
    let no = AtomicBool::new(false);
    for (name, tol) in [("exact", 0.0), ("10%", 0.1)] {
        let mut times = Vec::new();
        let mut filled = None;
        for _ in 0..5 {
            let t = Instant::now();
            let m = region(&g, (3000, 2000), tol, Reach::Contiguous, &no).unwrap();
            times.push(t.elapsed());
            filled = Some(m);
        }
        times.sort();
        let m = filled.unwrap();
        let t = Instant::now();
        let out = paint(&g, &m, Px::opaque(0xE2553F), 255, &Selection::None);
        let painted = t.elapsed();
        assert_eq!(out.pixel(3000, 2000), Px::opaque(0xE2553F));
        println!(
            "contiguous fill of the 4000×4000 square ({name}): {:.1} ms median, painting it {:.1} ms",
            times[2].as_secs_f64() * 1000.0,
            painted.as_secs_f64() * 1000.0
        );
    }
    let t = Instant::now();
    let m = region(&g, (3000, 2000), 0.1, Reach::Global, &no).unwrap();
    println!(
        "global fill of the image: {:.1} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
    drop(m);
}
