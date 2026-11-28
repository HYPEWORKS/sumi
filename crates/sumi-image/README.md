# sumi-image

sumi's image model: pixels, tiles and the grids layers are made of. It plays the role `fude-buffer`'s rope plays in fude. Layers, the document tree, history, selection masks and blend modes come in phase 1 (`ARCHITECTURE.md`, "The image model").

No dependencies. Used by every other sumi crate; tested headless.

## Pixels

[`Px`] is one pixel, RGBA8, premultiplied, sRGB, packed `0xAARRGGBB` in a `u32`. Premultiplied makes compositing and resampling correct (a transparent pixel's color can't bleed into its neighbors) and cheap; straight alpha exists only at the codec boundary (`from_straight`, `to_straight`). Channel arithmetic works two channels at a time in 16-bit lanes of a `u32`, as fude-render blends, and rounds to nearest exactly (`div255`, `scale`; tests check every input).

## Tiles

A [`Tile`] is 64×64 pixels and one of:

- **Empty:** fully transparent; nothing allocated.
- **Uniform:** one color; 4 bytes.
- **Pixels:** 16 KB in an `Arc`, shared copy-on-write. The first edit through `pixels_mut` copies the pixels if anything else (a snapshot, a history entry) still holds them, and `demoted` turns a tile that came out one color back into Empty or Uniform.

`same` compares tiles by storage, without looking at pixels: how incremental backups and the composite cache will tell what changed.

## The tile grid

A [`TileGrid`] is a layer's tiles: the image's size, and its tiles in a **persistent** two-level grid. Tiles are grouped into chunks of 16×16 (1024×1024 pixels; a 24 MP image has 24), the grid holds an `Arc` of its chunk list, and each chunk is an `Arc` of 256 tile handles.

- **Cloning is O(1)** and shares everything: snapshots for workers and history entries cost a reference count.
- **An edit copies only the path to what it changes:** the chunk list (one pointer per chunk) and one chunk of tile handles if they're shared, then the tile itself.
- **A new grid costs one chunk**, shared by every chunk slot: a transparent or one-color 24 MP layer is about 4 KB.
- Pixels of edge tiles outside the image are kept transparent (or the tile's color); nothing reads them.

## Mips

A tile's [`Mip`] chain is its levels 1 to 6 (32×32 down to 1×1, 5.3 KB, a third of the tile), or one color for a tile of one color. A [`MipGrid`] holds a chain per tile, or none where it isn't built yet. Building them is `sumi-ops`'s job; the presenter in `sumi-ui` reads them.

## Modules

| File | |
|---|---|
| `px.rs` | [`Px`]: premultiplied pixels and their arithmetic |
| `tile.rs` | [`Tile`]: empty, one color, or shared pixels |
| `grid.rs` | [`TileGrid`]: the persistent grid of a layer's tiles |
| `mip.rs` | [`Mip`] chains and the [`MipGrid`] |

## Decisions

| Date | Decision |
|---|---|
| 2026-11-28 | The grid is persistent (chunks of 16×16 tiles behind `Arc`s) rather than a flat vector of tiles: a snapshot of a 24 MP layer is one reference count instead of 5,922, and an edit copies at most 24 chunk pointers and 256 tile handles. |
| 2026-11-28 | Pixels are `u32` `0xAARRGGBB` rather than `[u8; 4]`: the blending in 16-bit lanes needs whole words, and the presenter's output format (`0x00RRGGBB`) is the same word minus alpha. |

[`Px`]: src/px.rs
[`Tile`]: src/tile.rs
[`TileGrid`]: src/grid.rs
[`Mip`]: src/mip.rs
[`MipGrid`]: src/mip.rs
