//! Tiles: 64×64 pixels, empty, one color, or pixels shared copy-on-write.

use std::sync::Arc;

use crate::Px;

/// A tile's side in pixels.
pub const TILE: usize = 64;
/// Pixels in a tile.
pub const TILE_AREA: usize = TILE * TILE;

/// A tile's pixels, rows top to bottom.
pub type TilePixels = [u32; TILE_AREA];

/// 64×64 pixels of a layer.
///
/// A new transparent layer is all [`Tile::Empty`] and costs nothing; a canvas filled with
/// one color is all [`Tile::Uniform`] and costs no pixel memory. Pixel tiles are shared:
/// cloning one is a reference count, and the first edit through [`Tile::pixels_mut`]
/// copies it if anything else (a snapshot, a history entry) still holds it.
#[derive(Clone, Debug, Default)]
pub enum Tile {
    /// Fully transparent; nothing allocated.
    #[default]
    Empty,
    /// One color everywhere; 4 bytes.
    Uniform(Px),
    /// 16 KB, shared copy-on-write.
    Pixels(Arc<TilePixels>),
}

/// A row of a tile, for code that walks rows without caring how the tile is stored.
#[derive(Clone, Copy, Debug)]
pub enum Row<'a> {
    Fill(Px),
    Pixels(&'a [u32]),
}

impl Tile {
    /// A tile of one color: [`Tile::Empty`] for transparent.
    pub fn uniform(px: Px) -> Tile {
        if px == Px::TRANSPARENT {
            Tile::Empty
        } else {
            Tile::Uniform(px)
        }
    }

    pub fn from_pixels(pixels: TilePixels) -> Tile {
        Tile::Pixels(Arc::new(pixels)).demoted()
    }

    pub fn pixel(&self, x: usize, y: usize) -> Px {
        match self {
            Tile::Empty => Px::TRANSPARENT,
            Tile::Uniform(px) => *px,
            Tile::Pixels(p) => Px(p[y * TILE + x]),
        }
    }

    pub fn row(&self, y: usize) -> Row<'_> {
        match self {
            Tile::Empty => Row::Fill(Px::TRANSPARENT),
            Tile::Uniform(px) => Row::Fill(*px),
            Tile::Pixels(p) => Row::Pixels(&p[y * TILE..(y + 1) * TILE]),
        }
    }

    /// The one color of the whole tile, if it has one.
    pub fn as_uniform(&self) -> Option<Px> {
        match self {
            Tile::Empty => Some(Px::TRANSPARENT),
            Tile::Uniform(px) => Some(*px),
            Tile::Pixels(_) => None,
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Tile::Empty)
    }

    /// The pixels, to edit: an empty or uniform tile becomes pixels, and pixels something
    /// else shares are copied first.
    pub fn pixels_mut(&mut self) -> &mut TilePixels {
        if let Some(px) = self.as_uniform() {
            *self = Tile::Pixels(Arc::new([px.0; TILE_AREA]));
        }
        match self {
            Tile::Pixels(p) => Arc::make_mut(p),
            _ => unreachable!("just made pixels"),
        }
    }

    /// The same tile, stored as [`Tile::Empty`] or [`Tile::Uniform`] if every pixel is
    /// the same: checked after an edit, so a tile painted over completely costs 4 bytes.
    pub fn demoted(self) -> Tile {
        match &self {
            Tile::Pixels(p) => {
                let first = p[0];
                if p.iter().all(|&x| x == first) {
                    Tile::uniform(Px(first))
                } else {
                    self
                }
            }
            _ => self,
        }
    }

    /// Bytes of pixel memory this tile holds (shared or not).
    pub fn bytes(&self) -> usize {
        match self {
            Tile::Pixels(_) => TILE_AREA * 4,
            _ => 0,
        }
    }

    /// Whether two tiles are the same storage, or the same single color: if so, nothing
    /// changed between them. (Incremental backups and the composite cache compare tiles
    /// this way, without looking at pixels.)
    pub fn same(&self, other: &Tile) -> bool {
        match (self, other) {
            (Tile::Pixels(a), Tile::Pixels(b)) => Arc::ptr_eq(a, b),
            (Tile::Empty, Tile::Empty) => true,
            (Tile::Uniform(a), Tile::Uniform(b)) => a == b,
            _ => false,
        }
    }

    /// The pixels' storage address, for counting shared tiles once.
    pub fn storage_id(&self) -> Option<usize> {
        match self {
            Tile::Pixels(p) => Some(Arc::as_ptr(p) as *const u32 as usize),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_a_shared_tile_copies_it() {
        let mut a = Tile::uniform(Px::WHITE);
        a.pixels_mut()[0] = Px::BLACK.0;
        let snapshot = a.clone();
        assert!(a.same(&snapshot));
        a.pixels_mut()[1] = Px::BLACK.0;
        assert!(!a.same(&snapshot));
        assert_eq!(snapshot.pixel(1, 0), Px::WHITE);
        assert_eq!(a.pixel(1, 0), Px::BLACK);
        assert_eq!(a.pixel(0, 0), Px::BLACK);
    }

    #[test]
    fn a_tile_of_one_color_is_demoted() {
        let mut t = Tile::Empty;
        t.pixels_mut().fill(Px::WHITE.0);
        assert!(matches!(t.clone().demoted(), Tile::Uniform(Px::WHITE)));
        t.pixels_mut().fill(0);
        assert!(t.clone().demoted().is_empty());
        t.pixels_mut()[TILE_AREA - 1] = 1;
        assert!(matches!(t.demoted(), Tile::Pixels(_)));
        assert!(Tile::uniform(Px::TRANSPARENT).is_empty());
    }
}
