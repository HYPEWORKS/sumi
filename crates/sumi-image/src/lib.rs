//! sumi's image model: pixels, tiles, layers, the document tree, history, selection
//! masks and blend modes.
//!
//! A layer is a sparse grid of 64×64 tiles ([`TileGrid`]); a tile is empty, one color,
//! or 16 KB of premultiplied RGBA8 pixels ([`Tile`]) shared copy-on-write. A
//! [`Document`] is a persistent tree of layers, so a snapshot is an O(1) clone and an
//! edit costs only what it touched; [`History`] is a list of document roots
//! (`ARCHITECTURE.md`, "The image model"). No UI dependencies: tested headless.

pub mod blend;
mod document;
mod grid;
mod history;
mod mip;
mod px;
mod rect;
mod selection;
mod tile;

pub use blend::BlendMode;
pub use document::{
    Anchor, Changes, Document, Layer, LayerId, Metadata, TILE_BYTES, composite_tile,
};
pub use grid::{CHUNK, Grid, GridTile, TileGrid};
pub use history::{DEFAULT_BUDGET, Entry, History};
pub use mip::{MIP_AREA, MIP_LEVELS, Mip, MipGrid, level_size};
pub use px::{Px, div255, scale};
pub use rect::Rect;
pub use selection::{Combine, MaskGrid, MaskTile, Selection};
pub use tile::{Row, TILE, TILE_AREA, Tile, TilePixels};
