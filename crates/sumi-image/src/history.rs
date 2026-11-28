//! Undo history: a list of document roots. Undo and redo swap roots, so they're O(1)
//! whatever the edit was, and entries share every tile they didn't change, so an entry
//! costs only the tiles its edit touched.

use std::collections::HashSet;

use crate::{Document, Selection};

/// The default byte budget: 1 GB of tiles that only past (or undone) states hold.
pub const DEFAULT_BUDGET: usize = 1 << 30;

/// One state in the history, and the name of the edit that made it.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub doc: Document,
    /// Bytes of tiles this entry holds that the one before it doesn't (for the first,
    /// every tile it holds).
    bytes: usize,
    /// Bytes of every tile this entry holds.
    full: usize,
}

#[derive(Clone, Debug)]
pub struct History {
    entries: Vec<Entry>,
    current: usize,
    budget: usize,
}

impl History {
    /// A history whose first entry is `doc` (named for how it began: "Open", "New Image").
    pub fn new(name: impl Into<String>, doc: Document) -> History {
        let bytes = full_bytes(&doc);
        History {
            entries: vec![Entry {
                name: name.into(),
                doc,
                bytes,
                full: bytes,
            }],
            current: 0,
            budget: DEFAULT_BUDGET,
        }
    }

    pub fn set_budget(&mut self, bytes: usize) {
        self.budget = bytes;
        self.trim();
    }

    /// The document as it is now.
    pub fn current(&self) -> &Document {
        &self.entries[self.current].doc
    }

    pub fn current_index(&self) -> usize {
        self.current
    }

    /// Every state, oldest first, for the history panel.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Records an edit: `doc` is the new state, `name` what made it ("Brush", "Gaussian
    /// Blur"). States after the current one (undone edits) are dropped; then the oldest
    /// ones, while the tiles only past states hold are over the budget.
    pub fn push(&mut self, name: impl Into<String>, doc: Document) {
        if doc.same_state(self.current()) {
            return;
        }
        self.entries.truncate(self.current + 1);
        let before = &self.entries[self.current];
        let change = changed_bytes(&before.doc, &doc);
        let full = match change.removed {
            Some(removed) => before.full + change.added - removed,
            None => full_bytes(&doc),
        };
        self.entries.push(Entry {
            name: name.into(),
            doc,
            bytes: change.added,
            full,
        });
        self.current += 1;
        self.trim();
    }

    pub fn can_undo(&self) -> bool {
        self.current > 0
    }

    pub fn can_redo(&self) -> bool {
        self.current + 1 < self.entries.len()
    }

    /// Goes back one state; returns the name of the edit undone.
    pub fn undo(&mut self) -> Option<&str> {
        if !self.can_undo() {
            return None;
        }
        self.current -= 1;
        Some(&self.entries[self.current + 1].name)
    }

    /// Goes forward one state; returns the name of the edit redone.
    pub fn redo(&mut self) -> Option<&str> {
        if !self.can_redo() {
            return None;
        }
        self.current += 1;
        Some(&self.entries[self.current].name)
    }

    /// Jumps to any state (clicking it in the history panel).
    pub fn jump(&mut self, index: usize) {
        if index < self.entries.len() {
            self.current = index;
        }
    }

    /// Bytes of tiles the history holds, each counted once.
    pub fn bytes(&self) -> usize {
        self.entries.iter().map(|e| e.bytes).sum()
    }

    /// Bytes of tiles only other states than the current one hold: what history costs
    /// beyond the image itself, and what the budget limits.
    pub fn overhead(&self) -> usize {
        self.bytes().saturating_sub(self.entries[self.current].full)
    }

    /// Drops the oldest entries while over budget, never the current one.
    fn trim(&mut self) {
        while self.overhead() > self.budget && self.current > 0 {
            self.entries.remove(0);
            self.current -= 1;
            self.entries[0].bytes = self.entries[0].full;
        }
    }
}

/// Tile bytes an edit added and removed (`None` when the layer stack changed, and the
/// new state is counted whole instead).
struct Changed {
    added: usize,
    removed: Option<usize>,
}

/// Bytes of every tile (pixels and selection mask) a document holds, each counted once.
fn full_bytes(doc: &Document) -> usize {
    let mut seen = HashSet::new();
    let mut bytes = 0;
    for l in doc.layers() {
        bytes += l.tiles.count_storage(&mut seen);
    }
    if let Selection::Mask(m) = doc.selection() {
        bytes += m.count_storage(&mut seen);
    }
    bytes
}

/// Bytes of the tiles `new` holds that `old` doesn't, and of those `old` held that `new`
/// doesn't. Layers that were there before are compared tile by tile (skipping shared
/// chunks), so this costs what changed; a new layer's tiles are looked up among
/// everything `old` holds (a duplicate shares them).
fn changed_bytes(old: &Document, new: &Document) -> Changed {
    let mut bytes = 0;
    let mut removed = 0;
    let mut old_storage: Option<HashSet<usize>> = None;
    let size = (old.width(), old.height()) == (new.width(), new.height());
    let same_stack = size
        && old.layers().len() == new.layers().len()
        && old
            .layers()
            .iter()
            .zip(new.layers())
            .all(|(a, b)| a.id() == b.id());
    for l in new.layers() {
        let before = old.layers().iter().find(|o| o.id() == l.id());
        match before {
            Some(o) if size => {
                for (col, row) in l.tiles.diff(&o.tiles) {
                    bytes += l.tiles.tile(col, row).bytes();
                    removed += o.tiles.tile(col, row).bytes();
                }
            }
            _ => {
                let seen = old_storage.get_or_insert_with(|| {
                    let mut seen = HashSet::new();
                    for o in old.layers() {
                        o.tiles.count_storage(&mut seen);
                    }
                    seen
                });
                bytes += l.tiles.count_storage(seen);
            }
        }
    }
    let mask = |d: &Document| match d.selection() {
        Selection::Mask(m) => Some(m.clone()),
        _ => None,
    };
    match (mask(old), mask(new)) {
        (Some(o), Some(n)) if o.ptr_eq(&n) => {}
        (o, n) => {
            bytes += n.map_or(0, |m| m.storage_bytes());
            removed += o.map_or(0, |m| m.storage_bytes());
        }
    }
    Changed {
        added: bytes,
        removed: same_stack.then_some(removed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Layer, Px, Rect};

    #[test]
    fn undo_and_redo_swap_states() {
        let d0 = Document::new(300, 200, Px::WHITE);
        let mut h = History::new("New Image", d0.clone());
        let mut d1 = d0.clone();
        d1.layer_mut(0).tiles.set_pixel(5, 5, Px::BLACK);
        h.push("Pencil", d1.clone());
        let mut d2 = d1.clone();
        d2.add_layer(1, Layer::new("Layer 2", 300, 200));
        h.push("Add Layer", d2.clone());
        assert_eq!(h.undo(), Some("Add Layer"));
        assert!(h.current().same_state(&d1));
        assert_eq!(h.undo(), Some("Pencil"));
        assert!(h.current().same_state(&d0));
        assert_eq!(h.undo(), None);
        assert_eq!(h.redo(), Some("Pencil"));
        // A new edit drops what was undone.
        let mut d3 = d1.clone();
        d3.layer_mut(0).opacity = 10;
        h.push("Layer Properties", d3.clone());
        assert!(!h.can_redo());
        assert_eq!(h.entries().len(), 3);
        h.jump(0);
        assert!(h.current().same_state(&d0));
    }

    #[test]
    fn entries_cost_only_the_tiles_they_changed() {
        let mut d = Document::new(1000, 1000, Px::WHITE);
        let mut h = History::new("New Image", d.clone());
        assert_eq!(h.bytes(), 0, "one color everywhere");
        d.layer_mut(0)
            .tiles
            .fill_rect(Rect::new(10, 10, 100, 20), Px::BLACK);
        h.push("Rectangle", d.clone());
        // Two tiles touched, not filled whole.
        assert_eq!(h.bytes(), 2 * 16384);
        d.duplicate_layer(0);
        h.push("Duplicate Layer", d.clone());
        assert_eq!(h.bytes(), 2 * 16384, "the copy shares its tiles");
        d.layer_mut(1).tiles.set_pixel(500, 500, Px::BLACK);
        h.push("Pencil", d.clone());
        assert_eq!(h.bytes(), 3 * 16384);
    }

    #[test]
    fn the_budget_drops_the_oldest_entries() {
        let mut d = Document::new(640, 640, Px::WHITE);
        let mut h = History::new("New Image", d.clone());
        h.set_budget(5 * 16384);
        // Edits to tiles the current state still holds cost history nothing.
        for i in 0..10 {
            d.layer_mut(0).tiles.set_pixel(i * 64, 0, Px::BLACK);
            h.push("Pencil", d.clone());
        }
        assert_eq!(h.entries().len(), 11);
        assert_eq!(h.overhead(), 0);
        // Each of these copies the same tile: every past version is history's alone.
        for i in 0..10 {
            d.layer_mut(0).tiles.set_pixel(1, i, Px::BLACK);
            h.push("Pencil", d.clone());
        }
        assert!(h.overhead() <= 5 * 16384, "{}", h.overhead());
        assert!(h.entries().len() <= 6 + 1);
        assert!(h.current().same_state(&d));
        // Counting from scratch agrees.
        let recount: usize = full_bytes(&h.entries()[0].doc)
            + h.entries()
                .windows(2)
                .map(|w| changed_bytes(&w[0].doc, &w[1].doc).added)
                .sum::<usize>();
        assert_eq!(h.bytes(), recount);
        assert_eq!(h.entries()[h.current_index()].full, full_bytes(&d));
    }
}
