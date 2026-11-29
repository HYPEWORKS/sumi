# sumi-ops

Operations over images, split over tiles and cores: the composite cache, flood fill (the bucket and the magic wand), moving pixels, mip chains, and running work over bands of rows in parallel. Effects, adjustments, resampling and rotation come with phase 4 (`ARCHITECTURE.md`, "Effects and adjustments").

Dependencies: `sumi-image`. Used by `sumi-ui` and `sumi`; tested headless.

## The composite cache

[`Composite`] holds each tile's flattened result of all visible layers (sumi-image's `composite_tile`) and its mip chain: what the presenter draws. `update` brings it to a new document state, recompositing only the tiles `changes_since` names: a stroke recomposites the tiles it touched, a layer's opacity change the tiles where that layer has pixels, an added or removed layer everything. More than 32 tiles are done on every core.

The generated 10-layer, 24 MP benchmark document composites with its mips in 21 ms (32 threads). Today a big update runs on the UI thread; in later phases it moves to a worker, showing the old composite until the new one is ready (`ARCHITECTURE.md`, principles 1 and 2).

## Flood fill

[`fill::region`] finds the pixels like the one clicked: within a tolerance (the largest difference of any channel, premultiplied, so every fully transparent pixel is alike), touching it ([`Reach::Contiguous`]) or anywhere (`Global`). It runs on a worker (the app's), cancelled by a newer request, and answers a mask.

- **Similarity as bits:** each pixel's likeness to the seed is a bit, a `u64` per tile row of pixels (tiles are 64 wide), worked out a tile row (64 rows of pixels) at a time on every core when the fill first reaches it. A tile of one color is a whole word at once, and with no tolerance a comparison is one equality.
- **Spans a word at a time:** the scanline fill finds each span's ends with leading and trailing zeros, and the runs that seed the rows above and below with `c & !(c << 1)`, 64 pixels per operation. Visited pixels are bits too, and become mask tiles a word per tile row (whole tiles full).
- [`fill::paint`] paints a color through the mask (and the selection) in parallel; an opaque color covering a whole tile makes it that color, with no pixels. [`fill::erase`] makes what's selected transparent (Delete); [`fill::sample`] is the color picker's average.

The budget is 50 ms for a 4000×4000 region (`cargo run --release -p sumi-ops --example bench`, a 4000×4000 square of a 24 MP image with a pixel in every tile, the worst case for uniform tiles): finding it takes 12 to 15 ms and painting it 1 ms (6 to 7 ms when every tile has a hole), the same on 8 threads. Before the bits, 69 ms and 47 ms.

## Moving pixels

[`transform::lift`] cuts the selected pixels out of a layer (each scaled by how much of it is selected) into a grid of their own; [`transform::place`] puts such a grid over a layer at an offset, by whole pixels, in parallel over the tiles it covers. A floating selection and a paste are these two ([sumi](../../sumi/README.md#selections-and-moving-pixels)). `to_rgba` and `from_rgba` convert for the clipboard.

## Mips

[`mips::build`] makes a tile's chain: each level a 2×2 box filter of the one above, per channel, rounded to nearest. Premultiplied pixels average correctly as they are, and stay valid (no channel above alpha; a test checks). Edge tiles first repeat their last column and row inside the image over the pixels outside it, so edges zoomed out keep their color instead of fading. A tile of one color gets a chain of that color and no memory.

[`mips::build_grid`] builds every tile's chain in parallel: 9 to 12 ms for the 24 MP benchmark image (30 MB of chains). It uses threads only when there are enough pixel tiles to be worth starting them, so a blank canvas builds in microseconds at startup.

Today chains are built when an image opens; in phase 5 they're built lazily on workers, and the presenter samples tiles directly until they're ready.

## Parallel bands

[`par::bands`] runs a closure over bands of a buffer's rows on scoped threads, the calling thread taking the first band, so the buffer can be borrowed (the frame being drawn). [`par::threads`] is one per core, or `SUMI_THREADS` to measure what a machine with fewer cores would see.

## Modules

| File | |
|---|---|
| `composite.rs` | [`Composite`]: the composite cache |
| `fill.rs` | Flood fill, painting through a mask, erasing, sampling |
| `transform.rs` | Lifting and placing pixels; clipboard conversions |
| `mips.rs` | Mip chains, for a tile and a grid |
| `par.rs` | Work over bands of rows, on every core |

[`Composite`]: src/composite.rs
[`fill::region`]: src/fill.rs
[`fill::paint`]: src/fill.rs
[`fill::erase`]: src/fill.rs
[`fill::sample`]: src/fill.rs
[`Reach::Contiguous`]: src/fill.rs
[`transform::lift`]: src/transform.rs
[`transform::place`]: src/transform.rs
[`mips::build`]: src/mips.rs
[`mips::build_grid`]: src/mips.rs
[`par::bands`]: src/par.rs
[`par::threads`]: src/par.rs
