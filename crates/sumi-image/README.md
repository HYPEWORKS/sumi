# sumi-image

sumi's image model: pixels, tiles, layers, the document tree, history, selection masks and blend modes. It plays the role `fude-buffer`'s rope plays in fude (`ARCHITECTURE.md`, "The image model").

No dependencies (fude-render for its PNG encoder in tests). Used by every other sumi crate; tested headless.

## Pixels

[`Px`] is one pixel, RGBA8, premultiplied, sRGB, packed `0xAARRGGBB` in a `u32`. Premultiplied makes compositing and resampling correct (a transparent pixel's color can't bleed into its neighbors) and cheap; straight alpha exists only at the codec boundary (`from_straight`, `to_straight`). Channel arithmetic works two channels at a time in 16-bit lanes of a `u32`, as fude-render blends, and rounds to nearest exactly (`div255`, `scale`; tests check every input).

## Tiles

A [`Tile`] is 64×64 pixels and one of:

- **Empty:** fully transparent; nothing allocated.
- **Uniform:** one color; 4 bytes.
- **Pixels:** 16 KB in an `Arc`, shared copy-on-write. The first edit through `pixels_mut` copies the pixels if anything else (a snapshot, a history entry) still holds them, and `demoted` turns a tile that came out one color back into Empty or Uniform.

`same` compares tiles by storage, without looking at pixels: how the composite cache, history and (later) incremental backups tell what changed.

## Grids

A [`Grid`] holds an image's tiles in a **persistent** two-level structure: tiles are grouped into chunks of 16×16 (1024×1024 pixels; a 24 MP image has 24), the grid holds an `Arc` of its chunk list, and each chunk is an `Arc` of 256 tile handles. A layer's pixels are a `TileGrid`; a selection's coverage a `MaskGrid`, the same structure.

- **Cloning is O(1)** and shares everything: snapshots for workers and history entries cost a reference count.
- **An edit copies only the path to what it changes:** the chunk list (one pointer per chunk) and one chunk of tile handles if they're shared, then the tile itself.
- **`diff` costs what changed:** chunks two grids share are skipped whole.
- **A new grid costs one chunk**, shared by every slot: a transparent or one-color 24 MP layer is about 4 KB. `fill_rect` makes the tiles it covers whole one color, with no pixel memory.
- Pixels of edge tiles outside the image are kept transparent (or the tile's color); nothing reads them.

## Layers and the document

A [`Layer`] is its tiles and how they composite: name, visibility, opacity (0 to 255) and [`BlendMode`], never baked into pixels, so they can change at any time; and a lock. Each has a [`LayerId`] that edits keep, so a moved layer is the same layer.

A [`Document`] is a persistent tree: the canvas size, the layers (bottom to top), the current layer, the [`Selection`] and the [`Metadata`] a file brought (ICC profile, EXIF, PNG text), behind one `Arc`.

- **A snapshot is a clone:** O(1), immutable, read by workers without locks.
- **Every edit is a new version:** a number never reused, the same for a state's snapshots, so results computed from a snapshot are tagged with it and dropped if the document moved on.
- **Layer operations:** add, remove (never the last), move, duplicate (the copy shares its tiles until edited), merge down (the upper layer blended into the lower with its mode and opacity), flatten.
- **`changes_since`** says which tiles' composites two states differ in: pixel edits by diffing each layer's grid; a property change (visibility, opacity, blend mode) wherever that layer has pixels; any change to the stack or size, everything.

## Blend modes

Normal, multiply, screen, overlay, darken, lighten, additive and difference ([`blend`](src/blend.rs)), on premultiplied pixels with the W3C compositing formula `co = cs·(1 − ab) + cb·(1 − as) + as·ab·B(Cs, Cb)`, with `as·ab·B` written in premultiplied terms so nothing is divided. Integer arithmetic rounded to nearest: within 2 of the formula in floating point for every pair of sample pixels (a test), always valid premultiplied, and the same on every machine.

## Compositing

[`composite_tile`] flattens the visible layers at one tile, bottom to top. It starts from the highest layer whose tile hides everything below (normal, fully opaque, one opaque color), skips empty tiles, blends one color into one color without touching pixels, and shares a normal layer's tile when nothing is below it, so uniform and sparse regions composite in O(layers). The cache of composited tiles and their mips is `sumi-ops`'s `Composite`.

## History

[`History`] is a list of document roots, each with the name of the edit that made it ("Brush", "Add Layer"). Undo, redo and jumping to any state just move the current index: O(1) whatever the edit was.

- **An entry costs only what its edit touched**, since it shares every other tile with its neighbors. Each entry records the bytes of tiles it holds that the one before doesn't (a duplicated layer's shared tiles aren't new) and the bytes it holds in all.
- **The budget limits history's overhead:** the tiles only past or undone states hold, beyond what the current image needs (default 1 GB). Over it, the oldest states are dropped. Edits to tiles the current state still holds cost history nothing; repeated edits to the same tiles are what the budget catches.
- Each state's total is kept up to date from what each edit added and removed, so pushing an edit costs what changed. Where two layers share storage (a duplicate) and one is edited, the old tiles count as removed though the other layer still holds them; history then trims a little early, never late.
- **One gesture, one entry** is the caller's job: a stroke, an effect, a whole drag push one state.
- *(planned)* Tiles only states older than the 20 most recent hold are compressed with lz4 on a worker.

## Selections

A [`Selection`] is nothing (edits apply everywhere), a rectangle (the fast path: most selections), or a mask of 8-bit coverage in a `MaskGrid`: tiles empty, full, or 4 KB of values, so selecting everything costs nothing and edges can be soft.

- **Shapes:** rectangles, and ellipses antialiased from four rows of samples per pixel (their area comes within 0.5% of πab).
- **Combining** ([`Combine`]): replace, add (the larger coverage), subtract (`min(a, 255 − b)`), intersect (the smaller), tile by tile with empty and full tiles as fast paths. Nothing selected combines as the empty set. A mask that comes out exactly a rectangle becomes one again, and one that selects nothing becomes no selection.
- **Invert** subtracts from the whole image; **translate** moves it by whole pixels (Move Selection).
- **Polygons** (the lasso), filled by the nonzero rule and antialiased like ellipses.
- **The outline** (`outline`): the edges between pixels at least half selected and the rest, as horizontal and vertical segments on pixel boundaries, runs joined. Tiles that can't hold an edge (full among full, empty among empty) are skipped, so a big rectangle-ish mask traces quickly. The app draws them dashed.

## Testing

- **Unit tests** in each module: tiles and copy-on-write, grids and their diffs, every blend mode against the formula, layer operations, compositing's shortcuts, history and its budget, selection combining.
- **Property tests** (`tests/edits.rs`, proptest): random sequences of pixel and rectangle edits, layer additions, removals, moves, duplicates and merges, property changes, undo and redo, against a model of plain pixel arrays ([`tests/support/model.rs`](tests/support/model.rs)): every state the history holds composites exactly as modeled, so undo and redo give back what was there and no edit changes an earlier snapshot. A long session runs under a small budget. (A deliberately broken merge fails it.)
- **Pixel snapshots** (`tests/snapshots.rs`): each blend mode over a ramp, on the checkerboard, compared byte for byte with [`tests/snapshots/blend-modes.png`](tests/snapshots/blend-modes.png). `SUMI_BLESS=1` writes it anew.
- **Fuzzing:** the same model, and blending and selections, in the [fuzz](../../fuzz/README.md) workspace, with chunks of 2×2 tiles so small images span many chunks.

## Modules

| File | |
|---|---|
| `px.rs` | [`Px`]: premultiplied pixels and their arithmetic |
| `tile.rs` | [`Tile`]: empty, one color, or shared pixels |
| `grid.rs` | [`Grid`]: the persistent grid of tiles, `TileGrid` |
| `rect.rs` | [`Rect`]: image rectangles |
| `blend.rs` | [`BlendMode`] and blending |
| `document.rs` | [`Layer`], [`Document`], [`Metadata`], compositing |
| `history.rs` | [`History`] and its budget |
| `selection.rs` | [`Selection`], `MaskTile`, `MaskGrid`, [`Combine`] |
| `mip.rs` | [`Mip`] chains and the [`MipGrid`] |

## Decisions

| Date | Decision |
|---|---|
| 2026-11-28 | Grids are persistent (chunks of 16×16 tiles behind `Arc`s) rather than a flat vector of tiles: a snapshot of a 24 MP layer is one reference count instead of 5,922, and an edit copies at most 24 chunk pointers and 256 tile handles. |
| 2026-11-28 | Pixels are `u32` `0xAARRGGBB` rather than `[u8; 4]`: the blending in 16-bit lanes needs whole words, and the presenter's output format (`0x00RRGGBB`) is the same word minus alpha. |
| 2026-11-28 | Blend modes in integers from the W3C formula in premultiplied terms, rather than unpremultiplying: no division, exact and the same everywhere (within 2 of floating point). |
| 2026-11-28 | The history budget limits what only past states hold, not every byte the history touches: the current image's own tiles aren't history's cost, and counting them would drop undo steps without freeing anything. |
| 2026-11-28 | A history state's total size is kept from what each edit added and removed rather than recounted (which costs the whole image per edit); with layers sharing storage it errs towards trimming early. |
| 2026-11-28 | Selection masks combine with max, `min(a, 255 − b)` and min (the standard fuzzy set operations): idempotent, and exact on hard edges. With nothing selected, combining treats it as the empty set. |
| 2026-11-28 | lz4 compression of old history tiles is deferred until a measured session needs it; the budget already bounds history's memory. |

[`Px`]: src/px.rs
[`Tile`]: src/tile.rs
[`Grid`]: src/grid.rs
[`Rect`]: src/rect.rs
[`BlendMode`]: src/blend.rs
[`Layer`]: src/document.rs
[`LayerId`]: src/document.rs
[`Document`]: src/document.rs
[`Metadata`]: src/document.rs
[`composite_tile`]: src/document.rs
[`History`]: src/history.rs
[`Selection`]: src/selection.rs
[`Combine`]: src/selection.rs
[`Mip`]: src/mip.rs
[`MipGrid`]: src/mip.rs
