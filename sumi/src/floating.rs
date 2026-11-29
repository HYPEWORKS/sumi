//! A floating selection: pixels lifted out of a layer, or pasted, moved by whole pixels
//! until something else happens to the image.
//!
//! The layer underneath is kept as it was before the pixels were lifted, so moving them
//! again never loses what they passed over. Each drag is one history entry; the floating
//! state lasts while the image is at the version its last move made.

use sumi_image::{Document, Rect, Selection, TileGrid};
use sumi_ops::transform;

pub struct Floating {
    layer: usize,
    /// The document before the pixels were lifted or pasted.
    base: Document,
    /// The layer without the lifted pixels (for a paste, as it was).
    hole: TileGrid,
    /// The floating pixels, as a grid of their own, and where they started.
    pixels: TileGrid,
    origin: (i32, i32),
    /// The selection where it started.
    selection: Selection,
    /// How far they've moved.
    pub offset: (i32, i32),
    /// The document version the last move made: the floating state is current only while
    /// the image is at it.
    pub version: u64,
}

impl Floating {
    /// Lifts the selected pixels of the current layer (all of it, with nothing selected).
    pub fn lift(doc: &Document) -> Option<Floating> {
        let layer = doc.current();
        let tiles = &doc.layer(layer).tiles;
        let (pixels, bounds) = transform::lift(tiles, doc.selection())?;
        let hole = if doc.selection().is_none() {
            TileGrid::new(doc.width(), doc.height())
        } else {
            sumi_ops::fill::erase(tiles, doc.selection())
        };
        Some(Floating {
            layer,
            base: doc.clone(),
            hole,
            pixels,
            origin: (bounds.x, bounds.y),
            selection: doc.selection().clone(),
            offset: (0, 0),
            version: doc.version(),
        })
    }

    /// Pixels pasted at `at`, selected, over the current layer.
    pub fn paste(doc: &Document, pixels: TileGrid, at: (i32, i32)) -> Floating {
        let (w, h) = (doc.width(), doc.height());
        let selection = Selection::rect(
            Rect::new(at.0, at.1, pixels.width() as i32, pixels.height() as i32),
            w,
            h,
        );
        Floating {
            layer: doc.current(),
            base: doc.clone(),
            hole: doc.layer(doc.current()).tiles.clone(),
            pixels,
            origin: at,
            selection,
            offset: (0, 0),
            version: 0,
        }
    }

    /// The document with the pixels at `offset` from where they started, and the selection
    /// moved with them.
    pub fn render(&self, offset: (i32, i32)) -> Document {
        let at = (self.origin.0 + offset.0, self.origin.1 + offset.1);
        let mut doc = self.base.clone();
        let (w, h) = (doc.width(), doc.height());
        doc.layer_mut(self.layer).tiles = transform::place(&self.hole, &self.pixels, at);
        // A pasted selection is the paste's rectangle, wherever it goes (even partly off
        // the image); a lifted one moves.
        let selection = Selection::rect(
            Rect::new(
                at.0,
                at.1,
                self.pixels.width() as i32,
                self.pixels.height() as i32,
            ),
            w,
            h,
        );
        let moved = match &self.selection {
            Selection::Rect(_) | Selection::None => selection,
            s => s.translate(offset.0, offset.1, w, h),
        };
        doc.set_selection(moved);
        doc
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumi_image::Px;

    #[test]
    fn moving_twice_keeps_what_was_underneath() {
        let mut doc = Document::new(300, 200, Px::WHITE);
        doc.layer_mut(0)
            .tiles
            .fill_rect(Rect::new(10, 10, 20, 20), Px::BLACK);
        doc.layer_mut(0)
            .tiles
            .fill_rect(Rect::new(100, 10, 20, 20), Px::opaque(0xFF0000));
        doc.set_selection(Selection::rect(Rect::new(10, 10, 20, 20), 300, 200));
        let f = Floating::lift(&doc).unwrap();
        // Over the red square, then past it.
        let over = f.render((90, 0));
        assert_eq!(over.pixel(105, 15), Px::BLACK);
        assert_eq!(over.pixel(15, 15), Px::TRANSPARENT);
        let past = f.render((150, 0));
        assert_eq!(
            past.pixel(105, 15),
            Px::opaque(0xFF0000),
            "the red square is back"
        );
        assert_eq!(past.pixel(165, 15), Px::BLACK);
        assert!(matches!(past.selection(), Selection::Rect(r) if *r == Rect::new(160, 10, 20, 20)));
    }

    #[test]
    fn a_paste_floats_over_the_layer() {
        let doc = Document::new(300, 200, Px::WHITE);
        let pixels = TileGrid::filled(50, 40, Px::BLACK);
        let f = Floating::paste(&doc, pixels, (0, 0));
        let at = f.render((20, 30));
        assert_eq!(at.pixel(20, 30), Px::BLACK);
        assert_eq!(at.pixel(10, 10), Px::WHITE);
        assert!(matches!(at.selection(), Selection::Rect(r) if *r == Rect::new(20, 30, 50, 40)));
    }
}
