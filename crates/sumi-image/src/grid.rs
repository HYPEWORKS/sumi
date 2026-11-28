//! A layer's tiles: a persistent grid, so a snapshot is O(1) and an edit copies only the
//! path to what it changes.

use std::sync::Arc;

use crate::{Px, TILE, Tile};

/// Tiles per side of a chunk: a chunk is 16×16 tiles, 1024×1024 pixels.
pub const CHUNK: usize = 16;
const CHUNK_AREA: usize = CHUNK * CHUNK;

#[derive(Clone, Debug)]
struct Chunk {
    tiles: [Tile; CHUNK_AREA],
}

impl Chunk {
    fn filled(tile: &Tile) -> Chunk {
        Chunk {
            tiles: std::array::from_fn(|_| tile.clone()),
        }
    }
}

/// The tiles of an image `width` × `height` pixels, in a grid of 64×64 tiles.
///
/// Cloning is O(1) (a reference count), and clones share every tile. An edit copies at
/// most the grid's root (one pointer per chunk: 24 for a 24 MP image), one chunk of 256
/// tile handles, and the tile itself if it was shared. That makes snapshots for workers
/// and history entries free, and an edit's memory only what it touched.
///
/// Pixels of edge tiles that lie outside the image are kept transparent, or the tile's
/// one color; nothing reads them.
#[derive(Clone, Debug)]
pub struct TileGrid {
    width: u32,
    height: u32,
    cols: u32,
    rows: u32,
    chunk_cols: u32,
    chunks: Arc<Vec<Arc<Chunk>>>,
}

impl TileGrid {
    /// A transparent image: one chunk of empty tiles, shared by the whole grid.
    pub fn new(width: u32, height: u32) -> TileGrid {
        TileGrid::filled(width, height, Px::TRANSPARENT)
    }

    /// An image of one color, with no pixel memory.
    pub fn filled(width: u32, height: u32, px: Px) -> TileGrid {
        let cols = width.div_ceil(TILE as u32);
        let rows = height.div_ceil(TILE as u32);
        let chunk_cols = cols.div_ceil(CHUNK as u32);
        let chunk_rows = rows.div_ceil(CHUNK as u32);
        let chunk = Arc::new(Chunk::filled(&Tile::uniform(px)));
        TileGrid {
            width,
            height,
            cols,
            rows,
            chunk_cols,
            chunks: Arc::new(vec![chunk; (chunk_cols * chunk_rows) as usize]),
        }
    }

    /// An image whose tiles come from `tile(col, row)`.
    pub fn from_fn(width: u32, height: u32, mut tile: impl FnMut(u32, u32) -> Tile) -> TileGrid {
        let mut grid = TileGrid::new(width, height);
        for row in 0..grid.rows {
            for col in 0..grid.cols {
                let t = tile(col, row);
                if !t.is_empty() {
                    grid.set(col, row, t);
                }
            }
        }
        grid
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Tiles across.
    pub fn cols(&self) -> u32 {
        self.cols
    }

    /// Tiles down.
    pub fn rows(&self) -> u32 {
        self.rows
    }

    fn index(&self, col: u32, row: u32) -> (usize, usize) {
        debug_assert!(
            col < self.cols && row < self.rows,
            "tile ({col}, {row}) out of range"
        );
        let (c, r) = (col as usize, row as usize);
        let chunk = (r / CHUNK) * self.chunk_cols as usize + c / CHUNK;
        (chunk, (r % CHUNK) * CHUNK + c % CHUNK)
    }

    /// # Panics
    /// If the tile is outside the grid.
    pub fn tile(&self, col: u32, row: u32) -> &Tile {
        let (chunk, i) = self.index(col, row);
        &self.chunks[chunk].tiles[i]
    }

    /// The tile to edit, copying what it shares with other grids on the way.
    pub fn tile_mut(&mut self, col: u32, row: u32) -> &mut Tile {
        let (chunk, i) = self.index(col, row);
        let chunks = Arc::make_mut(&mut self.chunks);
        &mut Arc::make_mut(&mut chunks[chunk]).tiles[i]
    }

    pub fn set(&mut self, col: u32, row: u32, tile: Tile) {
        if !self.tile(col, row).same(&tile) {
            *self.tile_mut(col, row) = tile;
        }
    }

    /// The pixel at (`x`, `y`); transparent outside the image.
    pub fn pixel(&self, x: i64, y: i64) -> Px {
        if x < 0 || y < 0 || x >= i64::from(self.width) || y >= i64::from(self.height) {
            return Px::TRANSPARENT;
        }
        let (x, y) = (x as usize, y as usize);
        self.tile((x / TILE) as u32, (y / TILE) as u32)
            .pixel(x % TILE, y % TILE)
    }

    /// Every tile with its column and row, row by row.
    pub fn tiles(&self) -> impl Iterator<Item = (u32, u32, &Tile)> {
        (0..self.rows)
            .flat_map(move |row| (0..self.cols).map(move |col| (col, row, self.tile(col, row))))
    }

    /// The pixel rectangle of a tile, cut to the image: `(x, y, width, height)`.
    pub fn tile_bounds(&self, col: u32, row: u32) -> (u32, u32, u32, u32) {
        let (x, y) = (col * TILE as u32, row * TILE as u32);
        (
            x,
            y,
            (self.width - x).min(TILE as u32),
            (self.height - y).min(TILE as u32),
        )
    }

    /// Whether `other` is this grid, unedited: the same root.
    pub fn ptr_eq(&self, other: &TileGrid) -> bool {
        Arc::ptr_eq(&self.chunks, &other.chunks)
    }

    /// Bytes of pixel memory, counting each tile's storage once even where the grid
    /// shares it.
    pub fn pixel_bytes(&self) -> usize {
        let mut seen = std::collections::HashSet::new();
        self.tiles()
            .filter(|(_, _, t)| t.storage_id().is_some_and(|id| seen.insert(id)))
            .map(|(_, _, t)| t.bytes())
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_and_filled_grids_cost_no_pixels() {
        let g = TileGrid::filled(6000, 4000, Px::WHITE);
        assert_eq!((g.cols(), g.rows()), (94, 63));
        assert_eq!(g.pixel_bytes(), 0);
        assert_eq!(g.pixel(5999, 3999), Px::WHITE);
        assert_eq!(g.pixel(6000, 0), Px::TRANSPARENT);
        assert_eq!(g.pixel(-1, 0), Px::TRANSPARENT);
        assert_eq!(g.tile_bounds(93, 62), (5952, 3968, 48, 32));
    }

    #[test]
    fn an_edit_never_changes_a_snapshot() {
        let mut g = TileGrid::new(3000, 2000);
        g.tile_mut(10, 5).pixels_mut()[0] = Px::BLACK.0;
        let snapshot = g.clone();
        assert!(g.ptr_eq(&snapshot));
        g.tile_mut(10, 5).pixels_mut()[1] = Px::BLACK.0;
        g.tile_mut(40, 30).pixels_mut()[0] = Px::WHITE.0;
        assert!(!g.ptr_eq(&snapshot));
        assert_eq!(snapshot.pixel(641, 320), Px::TRANSPARENT);
        assert_eq!(g.pixel(641, 320), Px::BLACK);
        assert_eq!(snapshot.pixel(640, 320), Px::BLACK);
        assert_eq!(snapshot.pixel(2560, 1920), Px::TRANSPARENT);
        // Untouched tiles are shared.
        assert!(g.tile(0, 0).same(snapshot.tile(0, 0)));
        assert_eq!(g.pixel_bytes(), 2 * 16384);
        assert_eq!(snapshot.pixel_bytes(), 16384);
    }

    #[test]
    fn from_fn_places_tiles() {
        let g = TileGrid::from_fn(200, 130, |c, r| Tile::uniform(Px::opaque(c << 8 | r)));
        assert_eq!(g.pixel(199, 129), Px::opaque(0x0302));
        assert_eq!(g.pixel(0, 0), Px::BLACK);
        assert_eq!(g.tiles().count(), 4 * 3);
    }
}
