//! A model of a document as plain pixel arrays, and edits applied to both it and a real
//! document, for the property tests and the fuzzer: every state the history holds must
//! composite to what the model says.

#![allow(dead_code)]

use sumi_image::blend::blend;
use sumi_image::{BlendMode, Document, History, Layer, Px, Rect};

pub const W: u32 = 300;
pub const H: u32 = 130;

#[derive(Clone, Debug)]
pub struct ModelLayer {
    pub px: Vec<Px>,
    pub visible: bool,
    pub opacity: u8,
    pub blend: BlendMode,
}

impl ModelLayer {
    fn new(fill: Px) -> ModelLayer {
        ModelLayer {
            px: vec![fill; (W * H) as usize],
            visible: true,
            opacity: 255,
            blend: BlendMode::Normal,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Model {
    pub layers: Vec<ModelLayer>,
}

impl Model {
    pub fn new(background: Px) -> Model {
        Model {
            layers: vec![ModelLayer::new(background)],
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> Px {
        let i = (y * W + x) as usize;
        let mut acc = Px::TRANSPARENT;
        for l in self.layers.iter().filter(|l| l.visible && l.opacity > 0) {
            acc = blend(l.blend, l.px[i].scale(l.opacity), acc);
        }
        acc
    }
}

/// An edit, with operands already reduced to what's valid for the document.
#[derive(Clone, Debug)]
pub enum Edit {
    SetPixel {
        layer: usize,
        x: u32,
        y: u32,
        px: Px,
    },
    FillRect {
        layer: usize,
        rect: Rect,
        px: Px,
    },
    AddLayer {
        index: usize,
    },
    RemoveLayer {
        layer: usize,
    },
    MoveLayer {
        from: usize,
        to: usize,
    },
    Duplicate {
        layer: usize,
    },
    Opacity {
        layer: usize,
        opacity: u8,
    },
    Blend {
        layer: usize,
        mode: BlendMode,
    },
    Visible {
        layer: usize,
        visible: bool,
    },
    MergeDown {
        layer: usize,
    },
    Undo,
    Redo,
}

/// Turns raw numbers into an edit that makes sense for `layers` layers.
pub fn edit_from(kind: u8, a: u32, b: u32, c: u32, d: u32, layers: usize) -> Edit {
    let layer = a as usize % layers;
    let px = |v: u32| {
        let a = (v >> 24) as u8;
        Px::from_straight((v >> 16) as u8, (v >> 8) as u8, v as u8, a)
    };
    match kind % 12 {
        0 | 1 => Edit::SetPixel {
            layer,
            x: b % W,
            y: c % H,
            px: px(d),
        },
        2 | 3 => Edit::FillRect {
            layer,
            rect: Rect::new(
                (b % (W + 20)) as i32 - 10,
                (c % (H + 20)) as i32 - 10,
                (b >> 16) as i32 % 200,
                (c >> 16) as i32 % 120,
            ),
            px: px(d),
        },
        4 => Edit::AddLayer {
            index: b as usize % (layers + 1),
        },
        5 => Edit::RemoveLayer { layer },
        6 => Edit::MoveLayer {
            from: layer,
            to: b as usize % layers,
        },
        7 => Edit::Duplicate { layer },
        8 => Edit::Opacity {
            layer,
            opacity: b as u8,
        },
        9 => Edit::Blend {
            layer,
            mode: BlendMode::ALL[b as usize % BlendMode::ALL.len()],
        },
        10 => match b % 3 {
            0 => Edit::Visible {
                layer,
                visible: c.is_multiple_of(2),
            },
            1 => Edit::MergeDown { layer },
            _ => Edit::Undo,
        },
        _ => Edit::Redo,
    }
}

/// A document, its history, and the model of every state the history holds.
pub struct Run {
    pub history: History,
    pub models: Vec<Model>,
}

impl Run {
    pub fn new() -> Run {
        let bg = Px::WHITE;
        Run {
            history: History::new("New Image", Document::new(W, H, bg)),
            models: vec![Model::new(bg)],
        }
    }

    pub fn layers(&self) -> usize {
        self.history.current().layers().len()
    }

    pub fn apply(&mut self, edit: &Edit) {
        let i = self.history.current_index();
        let mut doc = self.history.current().clone();
        let mut model = self.models[i].clone();
        match *edit {
            Edit::Undo => {
                self.history.undo();
                return;
            }
            Edit::Redo => {
                self.history.redo();
                return;
            }
            Edit::SetPixel { layer, x, y, px } => {
                doc.layer_mut(layer)
                    .tiles
                    .set_pixel(i64::from(x), i64::from(y), px);
                model.layers[layer].px[(y * W + x) as usize] = px;
            }
            Edit::FillRect { layer, rect, px } => {
                doc.layer_mut(layer).tiles.fill_rect(rect, px);
                let r = rect.intersect(Rect::new(0, 0, W as i32, H as i32));
                for y in r.y..r.bottom() {
                    for x in r.x..r.right() {
                        model.layers[layer].px[(y as u32 * W + x as u32) as usize] = px;
                    }
                }
            }
            Edit::AddLayer { index } => {
                doc.add_layer(index, Layer::new("Layer", W, H));
                model.layers.insert(
                    index.min(model.layers.len()),
                    ModelLayer::new(Px::TRANSPARENT),
                );
            }
            Edit::RemoveLayer { layer } => {
                if doc.remove_layer(layer).is_some() {
                    model.layers.remove(layer);
                }
            }
            Edit::MoveLayer { from, to } => {
                doc.move_layer(from, to);
                let l = model.layers.remove(from);
                model.layers.insert(to, l);
            }
            Edit::Duplicate { layer } => {
                doc.duplicate_layer(layer);
                let l = model.layers[layer].clone();
                model.layers.insert(layer + 1, l);
            }
            Edit::Opacity { layer, opacity } => {
                doc.layer_mut(layer).opacity = opacity;
                model.layers[layer].opacity = opacity;
            }
            Edit::Blend { layer, mode } => {
                doc.layer_mut(layer).blend = mode;
                model.layers[layer].blend = mode;
            }
            Edit::Visible { layer, visible } => {
                doc.layer_mut(layer).visible = visible;
                model.layers[layer].visible = visible;
            }
            Edit::MergeDown { layer } => {
                if layer == 0 {
                    return;
                }
                doc.merge_down(layer);
                let upper = model.layers.remove(layer);
                let lower = &mut model.layers[layer - 1];
                if upper.visible && upper.opacity > 0 {
                    for (d, s) in lower.px.iter_mut().zip(&upper.px) {
                        *d = blend(upper.blend, s.scale(upper.opacity), *d);
                    }
                }
            }
        }
        let before = self.history.current().version();
        self.history.push("Edit", doc);
        // Unchanged documents aren't pushed.
        if self.history.current().version() != before {
            self.models.truncate(i + 1);
            self.models.push(model);
            // The budget may have dropped the oldest states.
            let keep = self.history.entries().len();
            let len = self.models.len();
            if len > keep {
                self.models.drain(..len - keep);
            }
        }
    }

    /// Every state the history holds composites as its model says, at every `every`-th
    /// pixel across and down.
    pub fn check(&self, every: u32) {
        assert_eq!(self.history.entries().len(), self.models.len());
        for (entry, model) in self.history.entries().iter().zip(&self.models) {
            let doc = &entry.doc;
            assert_eq!(doc.layers().len(), model.layers.len());
            for y in (0..H).step_by(every as usize) {
                for x in (0..W).step_by(every as usize) {
                    let want = model.pixel(x, y);
                    assert_eq!(
                        doc.pixel(i64::from(x), i64::from(y)),
                        want,
                        "pixel ({x}, {y})"
                    );
                }
            }
            // The tile composite agrees with the pixel composite.
            for (col, row) in [(0, 0), (2, 1), (4, 2)] {
                let t = doc.composite_tile(col, row);
                for k in 0..64 {
                    let (x, y) = (col * 64 + k, row * 64 + (k * 7) % 64);
                    if x < W && y < H {
                        assert_eq!(
                            t.pixel(k as usize, ((k * 7) % 64) as usize),
                            model.pixel(x, y)
                        );
                    }
                }
            }
        }
    }
}
