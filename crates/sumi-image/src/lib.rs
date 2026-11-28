//! sumi's image model: pixels, tiles and the grids layers are made of.
//!
//! A layer is a sparse grid of 64×64 tiles ([`TileGrid`]); a tile is empty, one color,
//! or 16 KB of premultiplied RGBA8 pixels ([`Tile`]) shared copy-on-write, so snapshots
//! are free and an edit costs only what it touched (`ARCHITECTURE.md`, "The image
//! model"). No UI dependencies: tested headless.

mod grid;
mod mip;
mod px;
mod tile;

pub use grid::{CHUNK, TileGrid};
pub use mip::{MIP_AREA, MIP_LEVELS, Mip, MipGrid, level_size};
pub use px::{Px, div255, scale};
pub use tile::{Row, TILE, TILE_AREA, Tile, TilePixels};
