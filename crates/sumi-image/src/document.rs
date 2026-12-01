//! The document: a persistent tree of the canvas, its layers, the selection and metadata.
//! A snapshot is an O(1) clone of the root; history is a list of roots.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::blend::{BlendMode, blend, blend_fill, blend_row};
use crate::{Px, Rect, Selection, TILE, Tile, TileGrid};

/// Numbers that are never reused, for versions and layer ids.
fn next_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A layer's identity, kept through edits (and copied into history), so a moved layer is
/// recognized as the same layer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct LayerId(u64);

/// One layer: its pixels and how they composite.
#[derive(Clone, Debug)]
pub struct Layer {
    id: LayerId,
    pub name: String,
    pub visible: bool,
    /// 0 to 255. Applied when compositing, never baked into pixels.
    pub opacity: u8,
    pub blend: BlendMode,
    /// A locked layer can't be painted on or moved.
    pub locked: bool,
    pub tiles: TileGrid,
}

impl Layer {
    /// A transparent layer: no pixel memory.
    pub fn new(name: impl Into<String>, width: u32, height: u32) -> Layer {
        Layer::with_tiles(name, TileGrid::new(width, height))
    }

    /// A layer of one color: no pixel memory.
    pub fn filled(name: impl Into<String>, width: u32, height: u32, px: Px) -> Layer {
        Layer::with_tiles(name, TileGrid::filled(width, height, px))
    }

    pub fn with_tiles(name: impl Into<String>, tiles: TileGrid) -> Layer {
        Layer {
            id: LayerId(next_number()),
            name: name.into(),
            visible: true,
            opacity: 255,
            blend: BlendMode::Normal,
            locked: false,
            tiles,
        }
    }

    pub fn id(&self) -> LayerId {
        self.id
    }

    /// A copy that's a new layer: its own id, the same pixels (shared until edited).
    pub fn duplicate(&self) -> Layer {
        Layer {
            id: LayerId(next_number()),
            name: format!("{} copy", self.name),
            ..self.clone()
        }
    }

    /// Whether it shows in the composite at all.
    pub fn shows(&self) -> bool {
        self.visible && self.opacity > 0
    }

    fn props(&self) -> (bool, u8, BlendMode) {
        (self.visible, self.opacity, self.blend)
    }
}

/// What a file brought that sumi doesn't use, kept to be written back when saving in the
/// same format (ARCHITECTURE.md, principle 6).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metadata {
    pub icc: Option<Arc<[u8]>>,
    pub exif: Option<Arc<[u8]>>,
    /// PNG text chunks: keyword and text.
    pub text: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
struct Root {
    version: u64,
    width: u32,
    height: u32,
    /// Bottom to top.
    layers: Vec<Layer>,
    current: usize,
    selection: Selection,
    metadata: Metadata,
}

/// An image being edited. Cloning is O(1) and gives a snapshot: an immutable view that
/// workers read without locks, and history keeps. Every edit makes a new version.
#[derive(Clone, Debug)]
pub struct Document {
    root: Arc<Root>,
}

/// What changed between two states of a document, for what draws it.
#[derive(Clone, Debug, PartialEq)]
pub enum Changes {
    None,
    /// The size or the layer stack changed: everything.
    All,
    /// These tiles (column, row), each once.
    Tiles(Vec<(u32, u32)>),
}

/// Which part of one axis stays in place when the canvas grows or shrinks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Anchor {
    Start,
    #[default]
    Center,
    End,
}

impl Anchor {
    fn offset(self, old: u32, new: u32) -> i32 {
        let difference = new as i32 - old as i32;
        match self {
            Anchor::Start => 0,
            Anchor::Center => difference / 2,
            Anchor::End => difference,
        }
    }
}

impl Document {
    /// A canvas with one layer, "Background", of one color (transparent for none).
    pub fn new(width: u32, height: u32, background: Px) -> Document {
        let layer = Layer::filled("Background", width, height, background);
        Document::from_layers(width, height, vec![layer])
    }

    /// # Panics
    /// If there are no layers, or a layer isn't `width` × `height`.
    pub fn from_layers(width: u32, height: u32, layers: Vec<Layer>) -> Document {
        assert!(!layers.is_empty(), "a document has a layer");
        for l in &layers {
            assert_eq!(
                (l.tiles.width(), l.tiles.height()),
                (width, height),
                "layer size"
            );
        }
        let current = layers.len() - 1;
        Document {
            root: Arc::new(Root {
                version: next_number(),
                width,
                height,
                layers,
                current,
                selection: Selection::None,
                metadata: Metadata::default(),
            }),
        }
    }

    pub fn width(&self) -> u32 {
        self.root.width
    }

    pub fn height(&self) -> u32 {
        self.root.height
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.root.width as i32, self.root.height as i32)
    }

    /// Changes the canvas bounds, keeping artwork at its original pixel scale. Each axis
    /// is anchored independently. New space is transparent and the selection follows the
    /// artwork. Empty, unrepresentable, and unchanged sizes leave the document alone.
    pub fn resize_canvas(&mut self, width: u32, height: u32, horizontal: Anchor, vertical: Anchor) {
        if width == 0
            || height == 0
            || width > i32::MAX as u32
            || height > i32::MAX as u32
            || (width, height) == (self.width(), self.height())
        {
            return;
        }
        let dx = horizontal.offset(self.width(), width);
        let dy = vertical.offset(self.height(), height);
        let root = self.edit();
        for layer in &mut root.layers {
            layer.tiles = layer.tiles.resized(width, height, dx, dy);
        }
        root.selection = root.selection.translate(dx, dy, width, height);
        root.width = width;
        root.height = height;
    }

    /// This state's version: different for every edit, the same for its snapshots.
    pub fn version(&self) -> u64 {
        self.root.version
    }

    /// Whether `other` is this exact state (a snapshot of it).
    pub fn same_state(&self, other: &Document) -> bool {
        Arc::ptr_eq(&self.root, &other.root)
    }

    /// Bottom to top.
    pub fn layers(&self) -> &[Layer] {
        &self.root.layers
    }

    pub fn layer(&self, i: usize) -> &Layer {
        &self.root.layers[i]
    }

    /// The layer edits go to.
    pub fn current(&self) -> usize {
        self.root.current
    }

    pub fn selection(&self) -> &Selection {
        &self.root.selection
    }

    pub fn metadata(&self) -> &Metadata {
        &self.root.metadata
    }

    /// The root to edit, as a new version.
    fn edit(&mut self) -> &mut Root {
        let root = Arc::make_mut(&mut self.root);
        root.version = next_number();
        root
    }

    pub fn set_current(&mut self, i: usize) {
        if i != self.current() && i < self.layers().len() {
            self.edit().current = i;
        }
    }

    /// A layer to edit (its pixels or properties).
    pub fn layer_mut(&mut self, i: usize) -> &mut Layer {
        &mut self.edit().layers[i]
    }

    pub fn set_selection(&mut self, selection: Selection) {
        self.edit().selection = selection;
    }

    pub fn metadata_mut(&mut self) -> &mut Metadata {
        &mut self.edit().metadata
    }

    /// Adds `layer` at `index` (0 is the bottom), and makes it current.
    pub fn add_layer(&mut self, index: usize, layer: Layer) {
        assert_eq!(
            (layer.tiles.width(), layer.tiles.height()),
            (self.width(), self.height())
        );
        let root = self.edit();
        let index = index.min(root.layers.len());
        root.layers.insert(index, layer);
        root.current = index;
    }

    /// Removes layer `i`, unless it's the last one.
    pub fn remove_layer(&mut self, i: usize) -> Option<Layer> {
        if self.layers().len() < 2 || i >= self.layers().len() {
            return None;
        }
        let root = self.edit();
        let layer = root.layers.remove(i);
        root.current = root.current.min(root.layers.len() - 1);
        if root.current > i {
            root.current -= 1;
        }
        Some(layer)
    }

    /// Moves layer `from` to position `to`; it stays current if it was.
    pub fn move_layer(&mut self, from: usize, to: usize) {
        let n = self.layers().len();
        if from >= n || to >= n || from == to {
            return;
        }
        let root = self.edit();
        let layer = root.layers.remove(from);
        root.layers.insert(to, layer);
        if root.current == from {
            root.current = to;
        } else if from < root.current && to >= root.current {
            root.current -= 1;
        } else if from > root.current && to <= root.current {
            root.current += 1;
        }
    }

    /// Adds a copy of layer `i` above it.
    pub fn duplicate_layer(&mut self, i: usize) {
        let copy = self.layer(i).duplicate();
        self.add_layer(i + 1, copy);
    }

    /// Blends layer `i` into the one below with its blend mode and opacity, and removes
    /// it. The layer below keeps its own properties.
    pub fn merge_down(&mut self, i: usize) {
        if i == 0 || i >= self.layers().len() {
            return;
        }
        let upper = self.layer(i).clone();
        let mut lower = self.layer(i - 1).tiles.clone();
        if upper.shows() {
            for (col, row) in nonempty(&upper.tiles) {
                let t = upper.tiles.tile(col, row);
                let merged = blend_tile(lower.tile(col, row), t, upper.blend, upper.opacity);
                lower.set(col, row, merged);
            }
        }
        let root = self.edit();
        root.layers[i - 1].tiles = lower;
        root.layers.remove(i);
        root.current = (i - 1).min(root.layers.len() - 1);
    }

    /// Composites every visible layer into one, "Background".
    pub fn flatten(&mut self) {
        let (w, h) = (self.width(), self.height());
        let layers = self.layers().to_vec();
        let tiles = TileGrid::from_fn(w, h, |col, row| composite_tile(&layers, col, row));
        let root = self.edit();
        root.layers = vec![Layer::with_tiles("Background", tiles)];
        root.current = 0;
    }

    /// The composite of the visible layers at one tile.
    pub fn composite_tile(&self, col: u32, row: u32) -> Tile {
        composite_tile(self.layers(), col, row)
    }

    /// The composite at one pixel; transparent outside the image.
    pub fn pixel(&self, x: i64, y: i64) -> Px {
        let mut acc = Px::TRANSPARENT;
        for l in self.layers().iter().filter(|l| l.shows()) {
            acc = blend(l.blend, l.tiles.pixel(x, y).scale(l.opacity), acc);
        }
        acc
    }

    /// The tiles whose composite differs between `self` and an older (or newer) state.
    pub fn changes_since(&self, old: &Document) -> Changes {
        if self.same_state(old) {
            return Changes::None;
        }
        if (self.width(), self.height()) != (old.width(), old.height())
            || self.layers().len() != old.layers().len()
            || self
                .layers()
                .iter()
                .zip(old.layers())
                .any(|(a, b)| a.id != b.id)
        {
            return Changes::All;
        }
        let mut seen = HashSet::new();
        let mut tiles = Vec::new();
        let mut add = |t: (u32, u32)| {
            if seen.insert(t) {
                tiles.push(t);
            }
        };
        for (new, old) in self.layers().iter().zip(old.layers()) {
            if new.props() != old.props() {
                // Wherever either state of the layer has pixels.
                for t in nonempty(&new.tiles).chain(nonempty(&old.tiles)) {
                    add(t);
                }
            } else if new.shows() {
                for t in new.tiles.diff(&old.tiles) {
                    add(t);
                }
            }
        }
        if tiles.is_empty() {
            Changes::None
        } else {
            Changes::Tiles(tiles)
        }
    }
}

/// The tiles of a grid that aren't empty.
fn nonempty(grid: &TileGrid) -> impl Iterator<Item = (u32, u32)> + '_ {
    grid.tiles()
        .filter(|(_, _, t)| !t.is_empty())
        .map(|(c, r, _)| (c, r))
}

/// `src` blended over `dst` with `mode` at `opacity`, as a tile.
fn blend_tile(dst: &Tile, src: &Tile, mode: BlendMode, opacity: u8) -> Tile {
    if src.is_empty() || opacity == 0 {
        return dst.clone();
    }
    if mode == BlendMode::Normal
        && opacity == 255
        && (dst.is_empty() || src.as_uniform().is_some_and(Px::is_opaque))
    {
        return src.clone();
    }
    match (dst.as_uniform(), src.as_uniform()) {
        (Some(d), Some(s)) => Tile::uniform(blend(mode, s.scale(opacity), d)),
        _ => {
            let mut out = dst.clone();
            let px = out.pixels_mut();
            match src {
                Tile::Uniform(s) => blend_fill(mode, opacity, *s, px),
                Tile::Pixels(p) => blend_row(mode, opacity, &p[..], px),
                Tile::Empty => {}
            }
            out.demoted()
        }
    }
}

/// The composite of `layers` (bottom to top) at one tile.
///
/// Starts from the highest layer whose tile hides everything below it (opaque, one color,
/// normal, fully opaque layer), skips empty tiles, and blends one color into one color
/// without touching pixels, so uniform regions composite in O(layers).
pub fn composite_tile(layers: &[Layer], col: u32, row: u32) -> Tile {
    let start = layers
        .iter()
        .rposition(|l| {
            l.shows()
                && l.blend == BlendMode::Normal
                && l.opacity == 255
                && l.tiles
                    .tile(col, row)
                    .as_uniform()
                    .is_some_and(Px::is_opaque)
        })
        .unwrap_or(0);
    let mut acc = Tile::Empty;
    for l in layers[start..].iter().filter(|l| l.shows()) {
        acc = blend_tile(&acc, l.tiles.tile(col, row), l.blend, l.opacity);
    }
    acc
}

/// Bytes a tile's pixels take, for budgets: a tile of pixels is 16 KB.
pub const TILE_BYTES: usize = TILE * TILE * 4;

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Document {
        let mut d = Document::new(300, 200, Px::WHITE);
        d.add_layer(1, Layer::new("Layer 2", 300, 200));
        d
    }

    #[test]
    fn edits_make_versions_and_never_change_snapshots() {
        let mut d = doc();
        let snap = d.clone();
        assert!(d.same_state(&snap));
        d.layer_mut(1).tiles.set_pixel(10, 10, Px::BLACK);
        assert!(!d.same_state(&snap));
        assert_ne!(d.version(), snap.version());
        assert_eq!(d.pixel(10, 10), Px::BLACK);
        assert_eq!(snap.pixel(10, 10), Px::WHITE);
        assert_eq!(d.changes_since(&snap), Changes::Tiles(vec![(0, 0)]));
        assert_eq!(snap.changes_since(&snap.clone()), Changes::None);
    }

    #[test]
    fn resize_moves_every_layer_and_the_mask_together() {
        use Anchor::{Center, End, Start};
        let mut before = Document::new(139, 97, Px::WHITE);
        let mut ink = Layer::new("Ink", 139, 97);
        for y in 0..97 {
            for x in 0..139 {
                ink.tiles
                    .set_pixel(x, y, Px::from_straight(x as u8, y as u8, 200, 128));
            }
        }
        ink.visible = false;
        ink.locked = true;
        ink.opacity = 167;
        ink.blend = BlendMode::Multiply;
        before.add_layer(1, ink);
        before.set_current(0);
        before.set_selection(Selection::ellipse(Rect::new(5, 2, 99, 89), 139, 97));
        before
            .metadata_mut()
            .text
            .push(("title".into(), "Test".into()));
        for (w, h, horizontal, vertical, dx, dy) in [
            (204, 31, End, Center, 65, -33),
            (201, 164, Center, End, 31, 67),
            (64, 80, Start, Center, 0, -8),
            (70, 181, End, Start, -69, 0),
        ] {
            let mut doc = before.clone();
            doc.resize_canvas(w, h, horizontal, vertical);
            assert_eq!((doc.width(), doc.height()), (w, h));
            assert_eq!(doc.changes_since(&before), Changes::All);
            assert_eq!(doc.metadata(), before.metadata());
            assert_eq!(doc.current(), before.current());
            assert_eq!(doc.layers().len(), before.layers().len());
            for (layer, old) in doc.layers().iter().zip(before.layers()) {
                assert_eq!((layer.tiles.width(), layer.tiles.height()), (w, h));
                assert_eq!(layer.id(), old.id());
                assert_eq!(
                    (&layer.name, layer.locked, layer.props()),
                    (&old.name, old.locked, old.props())
                );
                for y in 0..i64::from(h) {
                    for x in 0..i64::from(w) {
                        assert_eq!(layer.tiles.pixel(x, y), old.tiles.pixel(x - dx, y - dy));
                        assert_eq!(
                            doc.selection().coverage(x, y),
                            before.selection().coverage(x - dx, y - dy)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn cropping_then_expanding_never_reveals_trimmed_pixels() {
        let mut doc = Document::new(77, 10, Px::WHITE);
        doc.layer_mut(0).tiles.set_pixel(1, 1, Px::BLACK);
        doc.layer_mut(0).tiles.set_pixel(74, 1, Px::BLACK);
        doc.set_selection(Selection::rect(Rect::new(70, 0, 7, 2), 77, 10));
        let mut history = crate::History::new("Open", doc.clone());
        for (w, h) in [(77, 10), (0, 10), (77, 0)] {
            doc.resize_canvas(w, h, Anchor::Center, Anchor::End);
            assert!(doc.same_state(history.current()));
        }
        doc.resize_canvas(71, 10, Anchor::Start, Anchor::Start);
        assert!(
            doc.layer(0)
                .tiles
                .tile(0, 0)
                .same(history.current().layer(0).tiles.tile(0, 0))
        );
        assert_eq!(doc.selection().bounds(), Some(Rect::new(70, 0, 1, 2)));
        history.push("Resize Canvas", doc.clone());
        assert_eq!(history.overhead(), TILE_BYTES, "only the old edge tile");
        let cropped = doc.clone();
        doc.resize_canvas(80, 11, Anchor::Start, Anchor::Start);
        assert_eq!(doc.pixel(70, 1), Px::WHITE);
        assert_eq!(doc.pixel(71, 1), Px::TRANSPARENT);
        assert_eq!(doc.pixel(74, 1), Px::TRANSPARENT);
        assert_eq!(doc.pixel(0, 10), Px::TRANSPARENT);
        history.push("Resize Canvas", doc.clone());
        history.undo();
        assert!(history.current().same_state(&cropped));
        history.undo();
        assert_eq!(history.current().pixel(74, 1), Px::BLACK);
        history.redo();
        history.redo();
        assert!(history.current().same_state(&doc));
    }

    #[test]
    fn layer_stack_edits() {
        let mut d = doc();
        assert_eq!(d.current(), 1);
        d.duplicate_layer(1);
        assert_eq!(d.layers().len(), 3);
        assert_eq!(d.layer(2).name, "Layer 2 copy");
        assert_eq!(d.current(), 2);
        d.move_layer(2, 0);
        assert_eq!(d.current(), 0);
        assert_eq!(d.layer(0).name, "Layer 2 copy");
        let id = d.layer(0).id();
        d.remove_layer(0);
        assert!(d.layers().iter().all(|l| l.id() != id));
        assert_eq!(d.current(), 0);
        assert!(d.remove_layer(0).is_some());
        assert!(d.remove_layer(0).is_none(), "the last layer stays");
    }

    #[test]
    fn merge_down_and_flatten_keep_the_composite() {
        let mut d = doc();
        d.layer_mut(1).tiles.fill_rect(
            Rect::new(20, 20, 100, 50),
            Px::from_straight(255, 0, 0, 128),
        );
        d.layer_mut(1).blend = BlendMode::Multiply;
        d.layer_mut(1).opacity = 200;
        let before: Vec<Px> = (0..200).map(|i| d.pixel(i, i / 2)).collect();
        let mut merged = d.clone();
        merged.merge_down(1);
        assert_eq!(merged.layers().len(), 1);
        let mut flat = d.clone();
        flat.flatten();
        for (i, &p) in before.iter().enumerate() {
            let (x, y) = (i as i64, i as i64 / 2);
            assert_eq!(merged.pixel(x, y), p);
            assert_eq!(flat.pixel(x, y), p);
        }
    }

    #[test]
    fn composite_shares_and_skips_what_it_can() {
        let mut d = Document::new(128, 64, Px::TRANSPARENT);
        d.add_layer(1, Layer::filled("Opaque", 128, 64, Px::opaque(0x336699)));
        d.add_layer(2, Layer::new("Paint", 128, 64));
        d.layer_mut(2).tiles.set_pixel(1, 1, Px::BLACK);
        // One color under nothing: stays one color, no pixels.
        assert!(matches!(d.composite_tile(1, 0), Tile::Uniform(p) if p == Px::opaque(0x336699)));
        let t = d.composite_tile(0, 0);
        assert_eq!(t.pixel(1, 1), Px::BLACK);
        assert_eq!(t.pixel(0, 0), Px::opaque(0x336699));
        // A normal layer over nothing shares its tile.
        let mut d = Document::new(64, 64, Px::TRANSPARENT);
        d.layer_mut(0).tiles.set_pixel(3, 3, Px::WHITE);
        assert!(d.composite_tile(0, 0).same(d.layer(0).tiles.tile(0, 0)));
    }

    #[test]
    fn property_changes_dirty_where_the_layer_has_pixels() {
        let mut d = Document::new(300, 200, Px::TRANSPARENT);
        d.layer_mut(0).tiles.set_pixel(200, 100, Px::BLACK);
        let old = d.clone();
        d.layer_mut(0).opacity = 100;
        assert_eq!(d.changes_since(&old), Changes::Tiles(vec![(3, 1)]));
        let old = d.clone();
        d.move_layer(0, 0);
        assert_eq!(d.changes_since(&old), Changes::None);
        d.add_layer(1, Layer::new("x", 300, 200));
        assert_eq!(d.changes_since(&old), Changes::All);
    }
}
