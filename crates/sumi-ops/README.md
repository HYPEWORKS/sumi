# sumi-ops

Operations over images, split over tiles and cores. For now: building mip chains, and running work over bands of rows in parallel. Effects, adjustments, flood fill, the magic wand, resampling, rotation and the tile job pool come with phases 3 and 4 (`ARCHITECTURE.md`, "Effects and adjustments").

Dependencies: `sumi-image`. Used by `sumi-ui` and `sumi`; tested headless.

## Mips

[`mips::build`] makes a tile's chain: each level a 2×2 box filter of the one above, per channel, rounded to nearest. Premultiplied pixels average correctly as they are, and stay valid (no channel above alpha; a test checks). Edge tiles first repeat their last column and row inside the image over the pixels outside it, so edges zoomed out keep their color instead of fading. A tile of one color gets a chain of that color and no memory.

[`mips::build_grid`] builds every tile's chain in parallel: 9 to 12 ms for the 24 MP benchmark image (30 MB of chains). It uses threads only when there are enough pixel tiles to be worth starting them, so a blank canvas builds in microseconds at startup.

Today chains are built when an image opens; in phase 5 they're built lazily on workers, and the presenter samples tiles directly until they're ready.

## Parallel bands

[`par::bands`] runs a closure over bands of a buffer's rows on scoped threads, the calling thread taking the first band, so the buffer can be borrowed (the frame being drawn). [`par::threads`] is one per core, or `SUMI_THREADS` to measure what a machine with fewer cores would see.

## Modules

| File | |
|---|---|
| `mips.rs` | Mip chains, for a tile and a grid |
| `par.rs` | Work over bands of rows, on every core |

[`mips::build`]: src/mips.rs
[`mips::build_grid`]: src/mips.rs
[`par::bands`]: src/par.rs
[`par::threads`]: src/par.rs
