//! `--bench-save`: sumi's format on the generated 24 MP, 10-layer document: writing it
//! whole, writing it again after a stroke (as a hot-exit backup does: only the touched
//! tiles are compressed again), and reading it.

use std::time::Instant;

use sumi_codec::{EncodeOptions, Format, Limits, TileCache};
use sumi_image::Px;

use crate::demo;

pub fn run() -> Result<(), String> {
    let mut doc = demo::document();
    let composite = sumi_ops::Composite::new(&doc);
    let mut cache = TileCache::default();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let bytes = sumi_codec::encode_document(
        &doc,
        composite.tiles(),
        Format::Sumi,
        &EncodeOptions::default(),
        &mut cache,
    )
    .map_err(|e| e.to_string())?;
    let first = ms(t);
    // A stroke: a few tiles of one layer.
    for x in 1000..1300 {
        doc.layer_mut(3)
            .tiles
            .set_pixel(x, 2000 + (x % 7), Px::BLACK);
    }
    let t = Instant::now();
    let again = sumi_codec::encode_document(
        &doc,
        composite.tiles(),
        Format::Sumi,
        &EncodeOptions::default(),
        &mut cache,
    )
    .map_err(|e| e.to_string())?;
    let second = ms(t);
    let t = Instant::now();
    let back = sumi_codec::decode(&again, Limits::default()).map_err(|e| e.to_string())?;
    let read = ms(t);
    assert_eq!(back.document.layers().len(), doc.layers().len());
    let raw: usize = doc.layers().iter().map(|l| l.tiles.pixel_bytes()).sum();
    println!(
        "sumi save benchmark: {}x{} image, {} layers, {:.0} MB of layer pixels, {} threads",
        demo::WIDTH,
        demo::HEIGHT,
        doc.layers().len(),
        raw as f64 / 1e6,
        sumi_ops::par::threads()
    );
    println!(
        "  write the .sumi file:            {first:>7.0} ms, {:.1} MB",
        bytes.len() as f64 / 1e6
    );
    println!("  write it again after a stroke:   {second:>7.1} ms (the backup's case)");
    println!("  read it:                         {read:>7.0} ms");
    Ok(())
}
