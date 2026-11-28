//! Mip chains: a tile at half, quarter… down to one pixel, for drawing zoomed out.

use std::sync::Arc;

use crate::{Px, Row, TILE, Tile};

/// Levels below the tile itself: 32×32 (level 1) down to 1×1 (level 6).
pub const MIP_LEVELS: usize = 6;

/// Pixels in a tile's levels 1 to 6 together.
pub const MIP_AREA: usize = 1024 + 256 + 64 + 16 + 4 + 1;

/// Where level `l` (1 to 6) starts among a chain's pixels.
const OFFSETS: [usize; MIP_LEVELS + 1] = [0, 0, 1024, 1280, 1344, 1360, 1364];

/// A tile's side at a level: 64 at level 0, 1 at level 6.
pub const fn level_size(level: usize) -> usize {
    TILE >> level
}

/// A tile's mip chain, levels 1 to 6, each box-filtered from the one above.
#[derive(Clone, Debug)]
pub enum Mip {
    /// Every level is this color (the tile is empty or one color).
    Uniform(Px),
    Levels(Arc<[u32; MIP_AREA]>),
}

impl Mip {
    /// The chain of a tile of one color.
    pub fn of_uniform(tile: &Tile) -> Option<Mip> {
        tile.as_uniform().map(Mip::Uniform)
    }

    /// Row `y` of level `level` (1 to 6).
    pub fn row(&self, level: usize, y: usize) -> Row<'_> {
        debug_assert!((1..=MIP_LEVELS).contains(&level));
        match self {
            Mip::Uniform(px) => Row::Fill(*px),
            Mip::Levels(p) => {
                let size = level_size(level);
                let start = OFFSETS[level] + y * size;
                Row::Pixels(&p[start..start + size])
            }
        }
    }

    /// The pixels of a level (1 to 6), to fill in.
    pub fn level_mut(levels: &mut [u32; MIP_AREA], level: usize) -> &mut [u32] {
        let size = level_size(level);
        &mut levels[OFFSETS[level]..OFFSETS[level] + size * size]
    }

    pub fn level(levels: &[u32; MIP_AREA], level: usize) -> &[u32] {
        let size = level_size(level);
        &levels[OFFSETS[level]..OFFSETS[level] + size * size]
    }

    pub fn bytes(&self) -> usize {
        match self {
            Mip::Uniform(_) => 0,
            Mip::Levels(_) => MIP_AREA * 4,
        }
    }
}

/// The mip chains of a grid's tiles. A chain that isn't built yet is `None`: drawing
/// then samples the tile itself (approximate now, exact later).
#[derive(Clone, Debug, Default)]
pub struct MipGrid {
    cols: u32,
    rows: u32,
    mips: Vec<Option<Mip>>,
}

impl MipGrid {
    /// No chains built, for a grid of `cols` × `rows` tiles.
    pub fn new(cols: u32, rows: u32) -> MipGrid {
        MipGrid {
            cols,
            rows,
            mips: vec![None; (cols * rows) as usize],
        }
    }

    pub fn from_vec(cols: u32, rows: u32, mips: Vec<Option<Mip>>) -> MipGrid {
        assert_eq!(mips.len(), (cols * rows) as usize, "mip grid size");
        MipGrid { cols, rows, mips }
    }

    pub fn cols(&self) -> u32 {
        self.cols
    }

    pub fn rows(&self) -> u32 {
        self.rows
    }

    pub fn get(&self, col: u32, row: u32) -> Option<&Mip> {
        if col >= self.cols || row >= self.rows {
            return None;
        }
        self.mips[(row * self.cols + col) as usize].as_ref()
    }

    pub fn set(&mut self, col: u32, row: u32, mip: Option<Mip>) {
        self.mips[(row * self.cols + col) as usize] = mip;
    }

    pub fn bytes(&self) -> usize {
        self.mips.iter().flatten().map(Mip::bytes).sum()
    }
}
