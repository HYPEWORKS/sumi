//! Grids of tiles: a layer's pixels, a selection's coverage. Persistent, so a snapshot is
//! O(1) and an edit copies only the path to what it changes.

use std::collections::HashSet;
use std::sync::Arc;

use crate::{Px, Rect, Row, TILE, Tile};

/// Tiles per side of a chunk: a chunk is 16×16 tiles, 1024×1024 pixels. (2×2 with the
/// `small-chunks` feature, so the fuzzer's small images span many chunks.)
#[cfg(not(feature = "small-chunks"))]
pub const CHUNK: usize = 16;
#[cfg(feature = "small-chunks")]
pub const CHUNK: usize = 2;
const CHUNK_AREA: usize = CHUNK * CHUNK;

/// What a grid holds: a tile that's cheap to clone (its storage shared).
pub trait GridTile: Clone + Default {
    /// Whether two tiles are the same storage, or the same single value: if so, nothing
    /// changed between them. Compared without looking at pixels.
    fn same(&self, other: &Self) -> bool;
    /// Bytes of storage it holds (shared or not).
    fn bytes(&self) -> usize;
    /// Its storage's address, for counting shared storage once.
    fn storage_id(&self) -> Option<usize>;
}

impl GridTile for Tile {
    fn same(&self, other: &Tile) -> bool {
        Tile::same(self, other)
    }

    fn bytes(&self) -> usize {
        Tile::bytes(self)
    }

    fn storage_id(&self) -> Option<usize> {
        Tile::storage_id(self)
    }
}

#[derive(Clone, Debug)]
struct Chunk<T> {
    tiles: [T; CHUNK_AREA],
}

impl<T: Clone> Chunk<T> {
    fn filled(tile: &T) -> Chunk<T> {
        Chunk {
            tiles: std::array::from_fn(|_| tile.clone()),
        }
    }
}

/// The tiles of an image `width` × `height` pixels, in a grid of 64×64 tiles.
///
/// Cloning is O(1) (a reference count), and clones share every tile. Tiles are grouped
/// into chunks of 16×16, and an edit copies at most the grid's root (one pointer per
/// chunk: 24 for a 24 MP image), one chunk of 256 tile handles, and the tile itself if it
/// was shared. That makes snapshots for workers and history entries free, and an edit's
/// memory only what it touched.
///
/// Pixels of edge tiles that lie outside the image are kept transparent, or the tile's
/// one color; nothing reads them.
#[derive(Clone, Debug)]
pub struct Grid<T> {
    width: u32,
    height: u32,
    cols: u32,
    rows: u32,
    chunk_cols: u32,
    chunks: Arc<Vec<Arc<Chunk<T>>>>,
}

/// A layer's pixels.
pub type TileGrid = Grid<Tile>;

impl<T: GridTile> Grid<T> {
    /// A grid with every tile `tile`: one chunk, shared by the whole grid.
    pub fn with_tile(width: u32, height: u32, tile: T) -> Grid<T> {
        let cols = width.div_ceil(TILE as u32);
        let rows = height.div_ceil(TILE as u32);
        let chunk_cols = cols.div_ceil(CHUNK as u32);
        let chunk_rows = rows.div_ceil(CHUNK as u32);
        let chunk = Arc::new(Chunk::filled(&tile));
        Grid {
            width,
            height,
            cols,
            rows,
            chunk_cols,
            chunks: Arc::new(vec![chunk; (chunk_cols * chunk_rows) as usize]),
        }
    }

    /// A grid whose tiles come from `tile(col, row)`.
    pub fn from_fn(width: u32, height: u32, mut tile: impl FnMut(u32, u32) -> T) -> Grid<T> {
        let mut grid = Grid::with_tile(width, height, T::default());
        for row in 0..grid.rows {
            for col in 0..grid.cols {
                grid.set(col, row, tile(col, row));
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
    pub fn tile(&self, col: u32, row: u32) -> &T {
        let (chunk, i) = self.index(col, row);
        &self.chunks[chunk].tiles[i]
    }

    /// The tile to edit, copying what it shares with other grids on the way.
    pub fn tile_mut(&mut self, col: u32, row: u32) -> &mut T {
        let (chunk, i) = self.index(col, row);
        let chunks = Arc::make_mut(&mut self.chunks);
        &mut Arc::make_mut(&mut chunks[chunk]).tiles[i]
    }

    pub fn set(&mut self, col: u32, row: u32, tile: T) {
        if !self.tile(col, row).same(&tile) {
            *self.tile_mut(col, row) = tile;
        }
    }

    /// Every tile with its column and row, row by row.
    pub fn tiles(&self) -> impl Iterator<Item = (u32, u32, &T)> {
        (0..self.rows)
            .flat_map(move |row| (0..self.cols).map(move |col| (col, row, self.tile(col, row))))
    }

    /// The pixel rectangle of a tile, cut to the image.
    pub fn tile_bounds(&self, col: u32, row: u32) -> Rect {
        let (x, y) = (col * TILE as u32, row * TILE as u32);
        Rect::new(
            x as i32,
            y as i32,
            (self.width - x).min(TILE as u32) as i32,
            (self.height - y).min(TILE as u32) as i32,
        )
    }

    /// The tiles a pixel rectangle touches: `(col0, row0, col1, row1)`, exclusive ends,
    /// cut to the grid.
    pub fn tiles_in(&self, r: Rect) -> (u32, u32, u32, u32) {
        let r = r.intersect(Rect::new(0, 0, self.width as i32, self.height as i32));
        if r.is_empty() {
            return (0, 0, 0, 0);
        }
        let t = TILE as i32;
        (
            (r.x / t) as u32,
            (r.y / t) as u32,
            (r.right() as u32).div_ceil(TILE as u32),
            (r.bottom() as u32).div_ceil(TILE as u32),
        )
    }

    /// Whether `other` is this grid, unedited: the same root.
    pub fn ptr_eq(&self, other: &Grid<T>) -> bool {
        Arc::ptr_eq(&self.chunks, &other.chunks)
    }

    /// The tiles that differ from `other`'s, a grid of the same size: chunks they share
    /// are skipped whole, so this costs what changed, not the image.
    pub fn diff(&self, other: &Grid<T>) -> Vec<(u32, u32)> {
        assert_eq!(
            (self.width, self.height),
            (other.width, other.height),
            "diff of grids of different sizes"
        );
        let mut out = Vec::new();
        if self.ptr_eq(other) {
            return out;
        }
        for (k, (a, b)) in self.chunks.iter().zip(other.chunks.iter()).enumerate() {
            if Arc::ptr_eq(a, b) {
                continue;
            }
            let (cc, cr) = (
                (k % self.chunk_cols as usize) * CHUNK,
                (k / self.chunk_cols as usize) * CHUNK,
            );
            for (i, (ta, tb)) in a.tiles.iter().zip(&b.tiles).enumerate() {
                let (col, row) = ((cc + i % CHUNK) as u32, (cr + i / CHUNK) as u32);
                if col < self.cols && row < self.rows && !ta.same(tb) {
                    out.push((col, row));
                }
            }
        }
        out
    }

    /// The ids of every storage the grid's tiles use, into `seen`; returns the bytes of
    /// those not seen before.
    pub fn count_storage(&self, seen: &mut HashSet<usize>) -> usize {
        let mut bytes = 0;
        let mut chunks = HashSet::new();
        for chunk in self.chunks.iter() {
            // A chunk shared by several slots (a new grid) is counted once.
            if !chunks.insert(Arc::as_ptr(chunk) as usize) {
                continue;
            }
            for t in &chunk.tiles {
                if let Some(id) = t.storage_id()
                    && seen.insert(id)
                {
                    bytes += t.bytes();
                }
            }
        }
        bytes
    }

    /// Bytes of storage, counting each tile's storage once even where the grid shares it.
    pub fn storage_bytes(&self) -> usize {
        self.count_storage(&mut HashSet::new())
    }
}

impl Grid<Tile> {
    /// A transparent image: one chunk of empty tiles, shared by the whole grid.
    pub fn new(width: u32, height: u32) -> TileGrid {
        Grid::with_tile(width, height, Tile::Empty)
    }

    /// An image of one color, with no pixel memory.
    pub fn filled(width: u32, height: u32, px: Px) -> TileGrid {
        Grid::with_tile(width, height, Tile::uniform(px))
    }

    /// A different canvas with the same pixels, the old origin at `(dx, dy)`.
    pub(crate) fn resized(&self, width: u32, height: u32, dx: i32, dy: i32) -> TileGrid {
        let mut out = TileGrid::new(width, height);
        let placed = Rect::new(dx, dy, self.width as i32, self.height as i32);
        let (c0, r0, c1, r1) = out.tiles_in(placed);
        for row in r0..r1 {
            for col in c0..c1 {
                let b = out.tile_bounds(col, row);
                let source = Rect::new(b.x - dx, b.y - dy, b.w, b.h);
                out.set(col, row, self.copy_tile(source));
            }
        }
        out
    }

    /// Up to one tile of pixels from `area`, with transparent padding outside the image.
    fn copy_tile(&self, area: Rect) -> Tile {
        let clipped = area.intersect(Rect::new(0, 0, self.width as i32, self.height as i32));
        let (c0, r0, c1, r1) = self.tiles_in(clipped);
        let sources = (r0..r1).flat_map(|r| (c0..c1).map(move |c| (c, r)));
        if clipped == area {
            let first = self.tile(c0, r0);
            if self.tile_bounds(c0, r0) == area
                || (first.as_uniform().is_some()
                    && sources.clone().all(|(c, r)| self.tile(c, r).same(first)))
            {
                return first.clone();
            }
        }
        let mut result = Tile::Empty;
        for (col, row) in sources {
            let tile = self.tile(col, row);
            if tile.is_empty() {
                continue;
            }
            let bounds = self.tile_bounds(col, row);
            let part = clipped.intersect(bounds);
            let pixels = result.pixels_mut();
            for y in part.y..part.bottom() {
                let start = (y - area.y) as usize * TILE + (part.x - area.x) as usize;
                let out = &mut pixels[start..start + part.w as usize];
                match tile.row((y - bounds.y) as usize) {
                    Row::Fill(px) => out.fill(px.0),
                    Row::Pixels(src) => {
                        let x = (part.x - bounds.x) as usize;
                        out.copy_from_slice(&src[x..x + out.len()]);
                    }
                }
            }
        }
        result.demoted()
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

    /// Sets one pixel; nothing outside the image.
    pub fn set_pixel(&mut self, x: i64, y: i64, px: Px) {
        if x < 0 || y < 0 || x >= i64::from(self.width) || y >= i64::from(self.height) {
            return;
        }
        let (x, y) = (x as usize, y as usize);
        let tile = self.tile_mut((x / TILE) as u32, (y / TILE) as u32);
        if tile.pixel(x % TILE, y % TILE) != px {
            tile.pixels_mut()[(y % TILE) * TILE + x % TILE] = px.0;
        }
    }

    /// Fills a rectangle with one color: tiles it covers whole become that color (no pixel
    /// memory), the others are edited and demoted if they come out one color.
    pub fn fill_rect(&mut self, r: Rect, px: Px) {
        let r = r.intersect(Rect::new(0, 0, self.width as i32, self.height as i32));
        let (c0, r0, c1, r1) = self.tiles_in(r);
        for row in r0..r1 {
            for col in c0..c1 {
                let b = self.tile_bounds(col, row);
                let part = b.intersect(r);
                if part == b {
                    self.set(col, row, Tile::uniform(px));
                    continue;
                }
                let tile = self.tile_mut(col, row);
                let p = tile.pixels_mut();
                for y in part.y - b.y..part.bottom() - b.y {
                    let start = y as usize * TILE + (part.x - b.x) as usize;
                    p[start..start + part.w as usize].fill(px.0);
                }
                *tile = std::mem::take(tile).demoted();
            }
        }
    }

    /// Bytes of pixel memory, counting each tile's storage once even where the grid
    /// shares it.
    pub fn pixel_bytes(&self) -> usize {
        self.storage_bytes()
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
        assert_eq!(g.tile_bounds(93, 62), Rect::new(5952, 3968, 48, 32));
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
        let mut changed = g.diff(&snapshot);
        changed.sort_unstable();
        assert_eq!(changed, [(10, 5), (40, 30)]);
    }

    #[test]
    fn from_fn_places_tiles() {
        let g = TileGrid::from_fn(200, 130, |c, r| Tile::uniform(Px::opaque(c << 8 | r)));
        assert_eq!(g.pixel(199, 129), Px::opaque(0x0302));
        assert_eq!(g.pixel(0, 0), Px::BLACK);
        assert_eq!(g.tiles().count(), 4 * 3);
    }

    #[test]
    fn fill_rect_uses_uniform_tiles_where_it_can() {
        let mut g = TileGrid::new(300, 200);
        g.fill_rect(Rect::new(10, 10, 200, 100), Px::WHITE);
        assert_eq!(g.pixel(10, 10), Px::WHITE);
        assert_eq!(g.pixel(209, 109), Px::WHITE);
        assert_eq!(g.pixel(9, 10), Px::TRANSPARENT);
        assert_eq!(g.pixel(210, 50), Px::TRANSPARENT);
        assert!(matches!(g.tile(1, 1), Tile::Pixels(_)));
        g.fill_rect(Rect::new(-50, -50, 1000, 1000), Px::BLACK);
        assert_eq!(g.pixel_bytes(), 0, "every tile is one color");
        g.set_pixel(5, 5, Px::WHITE);
        assert_eq!(g.pixel(5, 5), Px::WHITE);
        assert_eq!(g.pixel_bytes(), 16384);
    }
}
