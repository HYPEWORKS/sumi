//! Painting: a stroke of the pencil, brush or eraser, from pointer down to up.
//!
//! The stroke paints into its own buffer; each move merges what changed into a working
//! copy of the document (tiles copied on write), and the composite cache recomposites
//! just those tiles. History sees nothing until the stroke ends, when the working copy is
//! pushed as one entry. Cancelling puts the composite back.

use sumi_brush::Stroke;
use sumi_image::{Document, Px, Rect};

use crate::files::Image;
use crate::tools::{ToolKind, ToolSettings};

pub struct Painting {
    stroke: Stroke,
    layer: usize,
    base: Document,
    working: Document,
    name: &'static str,
    last: (f32, f32),
}

impl Painting {
    /// Starts a stroke at `at` (image coordinates) with `color`, or from `from` in a
    /// straight line (Shift+click). Says why not if the current layer can't be painted.
    pub fn begin(
        image: &mut Image,
        tool: ToolKind,
        settings: &ToolSettings,
        color: Px,
        at: (f32, f32),
        from: Option<(f32, f32)>,
    ) -> Result<(Painting, Vec<Rect>), &'static str> {
        let (tip, opacity, mode) = settings.stroke(tool).ok_or("this tool doesn't paint")?;
        let base = image.doc().clone();
        let layer = base.current();
        let l = base.layer(layer);
        if l.locked {
            return Err("The layer is locked");
        }
        if !l.visible {
            return Err("The layer is hidden");
        }
        let stroke = Stroke::new(
            base.width(),
            base.height(),
            tip,
            color,
            opacity,
            mode,
            base.selection(),
        );
        let mut painting = Painting {
            stroke,
            layer,
            working: base.clone(),
            base,
            name: tool.name(),
            last: at,
        };
        match from {
            Some(f) => {
                painting.stroke.point(f.0, f.1);
                painting.stroke.line_to(at.0, at.1);
            }
            None => painting.stroke.point(at.0, at.1),
        }
        let changed = painting.merge(image);
        Ok((painting, changed))
    }

    /// The pointer moved to `at`: paints up to it, and returns the image rectangles that
    /// changed.
    pub fn to(&mut self, image: &mut Image, at: (f32, f32)) -> Vec<Rect> {
        self.stroke.point(at.0, at.1);
        self.last = at;
        self.merge(image)
    }

    /// Ends the stroke: one history entry. Returns what changed and where it ended (the
    /// start of a Shift+click line).
    pub fn end(mut self, image: &mut Image) -> (Vec<Rect>, (f32, f32)) {
        self.stroke.finish();
        let changed = self.merge(image);
        image.history.push(self.name, self.working);
        image.sync();
        (changed, self.last)
    }

    /// Abandons the stroke: the image is as it was. Returns what to redraw.
    pub fn cancel(self, image: &mut Image) -> Vec<Rect> {
        image.composite.update(&self.base);
        self.stroke
            .touched()
            .into_iter()
            .map(|(c, r)| self.stroke.tile_bounds(c, r))
            .collect()
    }

    /// Merges the tiles the stroke changed since the last time into the working copy,
    /// and recomposites them.
    fn merge(&mut self, image: &mut Image) -> Vec<Rect> {
        let dirty = self.stroke.take_dirty();
        if dirty.is_empty() {
            return Vec::new();
        }
        let original = &self.base.layer(self.layer).tiles;
        let tiles: Vec<_> = dirty
            .iter()
            .map(|&(c, r)| self.stroke.apply(original.tile(c, r), c, r))
            .collect();
        let layer = self.working.layer_mut(self.layer);
        for (&(c, r), t) in dirty.iter().zip(tiles) {
            layer.tiles.set(c, r, t);
        }
        image.composite.update(&self.working);
        dirty
            .iter()
            .map(|&(c, r)| self.stroke.tile_bounds(c, r))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stroke_is_one_history_entry_and_cancelling_leaves_nothing() {
        let mut image = Image::blank(400, 300, Px::WHITE);
        let s = ToolSettings::default();
        let (mut p, changed) = Painting::begin(
            &mut image,
            ToolKind::Brush,
            &s,
            Px::BLACK,
            (50.0, 50.0),
            None,
        )
        .unwrap();
        assert!(!changed.is_empty());
        p.to(&mut image, (200.0, 60.0));
        p.to(&mut image, (300.0, 200.0));
        // Painted in the composite, not yet in history.
        assert_eq!(image.composite.tiles().pixel(200, 60), Px::BLACK);
        assert_eq!(image.history.entries().len(), 1);
        let (_, end) = p.end(&mut image);
        assert_eq!(end, (300.0, 200.0));
        assert_eq!(image.history.entries().len(), 2);
        assert_eq!(image.doc().pixel(200, 60), Px::BLACK);
        // Shift+click from the end, then cancel it.
        let (p, _) = Painting::begin(
            &mut image,
            ToolKind::Brush,
            &s,
            Px::BLACK,
            (380.0, 280.0),
            Some(end),
        )
        .unwrap();
        assert_eq!(image.composite.tiles().pixel(340, 240), Px::BLACK);
        p.cancel(&mut image);
        assert_eq!(image.composite.tiles().pixel(340, 240), Px::WHITE);
        assert_eq!(image.history.entries().len(), 2);
        // A locked layer can't be painted.
        let mut d = image.doc().clone();
        d.layer_mut(0).locked = true;
        image.history.push("Lock", d);
        assert!(
            Painting::begin(
                &mut image,
                ToolKind::Pencil,
                &s,
                Px::BLACK,
                (1.0, 1.0),
                None
            )
            .is_err()
        );
    }
}
