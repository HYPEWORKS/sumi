//! The composite cache: each tile's flattened result of all visible layers, with its mip
//! chain, kept up to date with the document by recompositing only what changed.

use sumi_image::{Changes, Document, Mip, MipGrid, Tile, TileGrid, composite_tile};

use crate::{mips, par};

/// Tiles below this are recomposited on the calling thread: starting threads costs more.
const PARALLEL_FROM: usize = 32;

/// The flattened image the presenter draws, and the document state it shows.
pub struct Composite {
    doc: Document,
    tiles: TileGrid,
    mips: MipGrid,
}

impl Composite {
    /// Composites every tile, on every core.
    pub fn new(doc: &Document) -> Composite {
        let (cols, rows) = (doc.layer(0).tiles.cols(), doc.layer(0).tiles.rows());
        let all: Vec<(u32, u32)> = (0..rows)
            .flat_map(|r| (0..cols).map(move |c| (c, r)))
            .collect();
        let done = composite_tiles(doc, &all);
        let mut tiles = Vec::with_capacity(done.len());
        let mut chains = Vec::with_capacity(done.len());
        for (tile, mip) in done {
            tiles.push(tile);
            chains.push(Some(mip));
        }
        let mut tiles = tiles.into_iter();
        Composite {
            doc: doc.clone(),
            tiles: TileGrid::from_fn(doc.width(), doc.height(), |_, _| {
                tiles.next().unwrap_or_default()
            }),
            mips: MipGrid::from_vec(cols, rows, chains),
        }
    }

    /// Brings the cache up to `doc`, recompositing only the tiles whose composite can
    /// have changed. Returns how many were.
    pub fn update(&mut self, doc: &Document) -> usize {
        let changed = match doc.changes_since(&self.doc) {
            Changes::None => {
                self.doc = doc.clone();
                return 0;
            }
            Changes::All => {
                *self = Composite::new(doc);
                return (self.tiles.cols() * self.tiles.rows()) as usize;
            }
            Changes::Tiles(t) => t,
        };
        for ((col, row), (tile, mip)) in changed.iter().zip(composite_tiles(doc, &changed)) {
            self.tiles.set(*col, *row, tile);
            self.mips.set(*col, *row, Some(mip));
        }
        self.doc = doc.clone();
        changed.len()
    }

    /// The document state the cache shows.
    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn tiles(&self) -> &TileGrid {
        &self.tiles
    }

    pub fn mips(&self) -> &MipGrid {
        &self.mips
    }
}

/// The composite and mip chain of each of `tiles`, in parallel when there are many.
fn composite_tiles(doc: &Document, tiles: &[(u32, u32)]) -> Vec<(Tile, Mip)> {
    let one = |&(col, row): &(u32, u32)| {
        let tile = composite_tile(doc.layers(), col, row);
        let b = doc.layer(0).tiles.tile_bounds(col, row);
        let mip = mips::build(&tile, b.w as usize, b.h as usize);
        (tile, mip)
    };
    // Threads only for enough tiles with pixels to blend: tiles of one color composite in
    // nanoseconds, and starting threads before the window opens slows the event loop's
    // creation (5 ms for a blank canvas on 32 threads).
    let pixel_tiles = tiles
        .iter()
        .filter(|&&(c, r)| {
            doc.layers()
                .iter()
                .any(|l| l.shows() && l.tiles.tile(c, r).as_uniform().is_none())
        })
        .count();
    if pixel_tiles < PARALLEL_FROM {
        return tiles.iter().map(one).collect();
    }
    let mut out: Vec<Option<(Tile, Mip)>> = vec![None; tiles.len()];
    par::bands(&mut out, 1, par::threads(), |first, band| {
        for (i, slot) in band.iter_mut().enumerate() {
            *slot = Some(one(&tiles[first + i]));
        }
    });
    out.into_iter()
        .map(|t| t.expect("every tile composited"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumi_image::{BlendMode, Layer, Px, Rect};

    fn check(c: &Composite, doc: &Document) {
        for y in (0..doc.height() as i64).step_by(13) {
            for x in (0..doc.width() as i64).step_by(11) {
                assert_eq!(c.tiles().pixel(x, y), doc.pixel(x, y), "({x}, {y})");
            }
        }
    }

    #[test]
    fn follows_edits_recompositing_only_what_changed() {
        let mut doc = Document::new(1000, 700, Px::WHITE);
        doc.add_layer(1, Layer::new("Paint", 1000, 700));
        let mut c = Composite::new(&doc);
        check(&c, &doc);
        doc.layer_mut(1)
            .tiles
            .fill_rect(Rect::new(70, 70, 30, 30), Px::from_straight(200, 0, 0, 128));
        assert_eq!(c.update(&doc), 1);
        check(&c, &doc);
        doc.layer_mut(1).blend = BlendMode::Difference;
        assert_eq!(c.update(&doc), 1, "only where the layer has pixels");
        check(&c, &doc);
        doc.layer_mut(0)
            .tiles
            .fill_rect(Rect::new(0, 0, 1000, 700), Px::BLACK);
        assert_eq!(c.update(&doc), 16 * 11);
        check(&c, &doc);
        assert_eq!(c.update(&doc), 0);
        doc.add_layer(
            2,
            Layer::filled("Top", 1000, 700, Px::from_straight(0, 0, 255, 60)),
        );
        assert_eq!(c.update(&doc), 16 * 11);
        check(&c, &doc);
        assert_eq!(c.document().version(), doc.version());
    }

    #[test]
    fn canvas_resize_rebuilds_the_edge_mips_and_grid() {
        use sumi_image::{Anchor, Row};
        let mut doc = Document::new(3, 2, Px::WHITE);
        let mut cache = Composite::new(&doc);
        doc.resize_canvas(4, 2, Anchor::Start, Anchor::Start);
        assert_eq!(cache.update(&doc), 1);
        assert_eq!(cache.tiles().pixel(3, 1), Px::TRANSPARENT);
        let mip = cache.mips().get(0, 0).unwrap();
        let Row::Pixels(row) = mip.row(1, 0) else {
            panic!("mixed edge")
        };
        assert_eq!(row[1], Px::from_straight(255, 255, 255, 128).0);
        doc.resize_canvas(65, 2, Anchor::End, Anchor::Start);
        assert_eq!(cache.update(&doc), 2);
        assert_eq!(cache.mips().cols(), 2);
        assert_eq!(cache.tiles().pixel(61, 1), Px::WHITE);
        assert_eq!(cache.tiles().pixel(64, 1), Px::TRANSPARENT);
    }
}
