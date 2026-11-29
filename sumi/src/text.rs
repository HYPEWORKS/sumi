//! The text tool: a box of text being typed, live until it's committed. Its text is a
//! fude-editor editor, so IME, selection, word motions, undo and the clipboard work as in
//! every fude text field; it's drawn with fude-text (the bundled font, so the layout is
//! monospace and the editor's own layout places the caret).

use std::time::Instant;

use fude_buffer::{Format, Rope};
use fude_editor::{Editor, Layout, MonoLayout, Motion};
use fude_platform::{Key, KeyInput};
use fude_render::{Color, DrawCmd, DrawList, ImageFormat, ImageStore};
use fude_text::{FontId, LineLayout, TextStyle, TextSystem};
use sumi_image::{Document, Px, Rect, Selection, TILE, Tile, TileGrid};
use sumi_ops::transform;

/// What a key did to the text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextKey {
    Changed,
    Moved,
    /// Escape: finished.
    Done,
    Ignored,
}

pub struct TextEdit {
    /// Where the box's top left is, image coordinates.
    pub at: (f32, f32),
    pub editor: Editor,
    pub size: f32,
    pub bold: bool,
    pub antialias: bool,
    pub color: Px,
    layer: usize,
    base: Document,
}

impl TextEdit {
    pub fn new(
        at: (f32, f32),
        size: f32,
        bold: bool,
        antialias: bool,
        color: Px,
        doc: &Document,
    ) -> TextEdit {
        TextEdit {
            at: (at.0.round(), at.1.round()),
            editor: Editor::new(Rope::from(""), Format::default()),
            size,
            bold,
            antialias,
            color,
            layer: doc.current(),
            base: doc.clone(),
        }
    }

    /// Whether the document is still the one the text was started on.
    pub fn on(&self, doc: &Document) -> bool {
        doc.same_state(&self.base)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.editor.text().to_vec()).into_owned()
    }

    pub fn is_empty(&self) -> bool {
        self.editor.text().len() == 0
    }

    pub fn style(&self) -> TextStyle {
        TextStyle::new(
            if self.bold {
                FontId::MONO_BOLD
            } else {
                FontId::MONO
            },
            self.size.round().max(1.0),
        )
    }

    /// A line's height, and the baseline's distance from its top.
    fn line_box(&self, text: &TextSystem) -> (f32, f32) {
        let style = self.style();
        let m = text.metrics(style.font, style.px);
        (
            (m.ascent + m.descent + m.line_gap).round(),
            m.ascent.round(),
        )
    }

    /// The box the text takes, image coordinates (at least a caret's worth).
    pub fn bounds(&self, text: &mut TextSystem) -> Rect {
        let style = self.style();
        let (lh, _) = self.line_box(text);
        let mut layout = LineLayout::default();
        let mut w: f32 = 0.0;
        let content = self.text();
        let lines: Vec<&str> = content.split('\n').collect();
        for line in &lines {
            text.layout_line(line, &style, &mut layout);
            w = w.max(layout.width);
        }
        let cell = text.metrics(style.font, style.px).space_advance;
        Rect::new(
            self.at.0 as i32,
            self.at.1 as i32,
            (w + cell).ceil() as i32,
            (lh * lines.len() as f32).ceil() as i32,
        )
    }

    /// Where the caret is, image coordinates: its top and its height.
    pub fn caret(&self, text: &TextSystem) -> ((f32, f32), f32) {
        let style = self.style();
        let (lh, _) = self.line_box(text);
        let cell = text.metrics(style.font, style.px).space_advance;
        let rope = self.editor.text();
        let head = self.editor.selections().primary().head;
        let line = rope.byte_to_line(head);
        let col = MonoLayout { tab_width: 4 }.x_of(rope, line, head);
        ((self.at.0 + col * cell, self.at.1 + line as f32 * lh), lh)
    }

    /// The selected ranges as rectangles, image coordinates, for the highlight.
    pub fn selection_rects(&self, text: &TextSystem) -> Vec<Rect> {
        let style = self.style();
        let (lh, _) = self.line_box(text);
        let cell = text.metrics(style.font, style.px).space_advance;
        let rope = self.editor.text();
        let r = self.editor.selections().primary().range();
        if r.is_empty() {
            return Vec::new();
        }
        let mut layout = MonoLayout { tab_width: 4 };
        let (l0, l1) = (rope.byte_to_line(r.start), rope.byte_to_line(r.end));
        (l0..=l1)
            .map(|line| {
                let span = rope.line_span(line);
                let a = if line == l0 { r.start } else { span.start };
                let b = if line == l1 { r.end } else { span.end };
                let (x0, x1) = (
                    layout.x_of(rope, line, a),
                    layout
                        .x_of(rope, line, b)
                        .max(layout.x_of(rope, line, a) + 0.5),
                );
                Rect::new(
                    (self.at.0 + x0 * cell) as i32,
                    (self.at.1 + line as f32 * lh) as i32,
                    ((x1 - x0) * cell).ceil() as i32,
                    lh as i32,
                )
            })
            .collect()
    }

    /// Places the caret at image point `at`, inside the box.
    pub fn click(&mut self, text: &TextSystem, at: (f32, f32), extend: bool) {
        let style = self.style();
        let (lh, _) = self.line_box(text);
        let cell = text.metrics(style.font, style.px).space_advance;
        let rope = self.editor.text().clone();
        let line = (((at.1 - self.at.1) / lh).floor().max(0.0) as usize).min(rope.line_count() - 1);
        let offset = MonoLayout { tab_width: 4 }.offset_at(&rope, line, (at.0 - self.at.0) / cell);
        let anchor = if extend {
            self.editor.selections().primary().anchor
        } else {
            offset
        };
        self.editor.select(anchor.min(offset)..anchor.max(offset));
        if !extend {
            self.editor.select(offset..offset);
        }
    }

    /// A key while typing. Clipboard text comes in `paste`; `copied` gets text copied.
    pub fn key(&mut self, key: &KeyInput, now: Instant, copied: &mut Option<String>) -> TextKey {
        if !key.pressed {
            return TextKey::Ignored;
        }
        let m = key.modifiers;
        let mut layout = MonoLayout { tab_width: 4 };
        let mut motion = |e: &mut Editor, motion: Motion| {
            e.move_cursors(motion, m.shift, &mut layout);
            TextKey::Moved
        };
        if m.primary() {
            return match key.shortcut_char() {
                Some("a") => {
                    self.editor.select_all();
                    TextKey::Moved
                }
                Some("c") => {
                    *copied = Some(self.editor.copy());
                    TextKey::Ignored
                }
                Some("x") => {
                    *copied = Some(self.editor.cut(now));
                    TextKey::Changed
                }
                Some("z") if !m.shift => {
                    self.editor.undo();
                    TextKey::Changed
                }
                Some("z" | "y") => {
                    self.editor.redo();
                    TextKey::Changed
                }
                _ => match key.key {
                    Key::Left => motion(&mut self.editor, Motion::WordLeft),
                    Key::Right => motion(&mut self.editor, Motion::WordRight),
                    Key::Backspace => {
                        self.editor.delete_word_left(now);
                        TextKey::Changed
                    }
                    _ => TextKey::Ignored,
                },
            };
        }
        match &key.key {
            Key::Escape => TextKey::Done,
            Key::Enter => {
                self.editor.insert("\n", now);
                TextKey::Changed
            }
            Key::Backspace => {
                self.editor.backspace(now);
                TextKey::Changed
            }
            Key::Delete => {
                self.editor.delete(now);
                TextKey::Changed
            }
            Key::Left => motion(&mut self.editor, Motion::Left),
            Key::Right => motion(&mut self.editor, Motion::Right),
            Key::Up => motion(&mut self.editor, Motion::Up),
            Key::Down => motion(&mut self.editor, Motion::Down),
            Key::Home => motion(&mut self.editor, Motion::LineStart),
            Key::End => motion(&mut self.editor, Motion::LineEnd),
            _ => match &key.text {
                Some(t) if !t.is_empty() && t.chars().all(|c| !c.is_control()) && !m.alt => {
                    self.editor.insert(t, now);
                    TextKey::Changed
                }
                _ => TextKey::Ignored,
            },
        }
    }

    pub fn paste(&mut self, s: &str, now: Instant) {
        self.editor.paste(s, now);
    }

    /// The document with the text drawn on the layer, clipped by the selection.
    pub fn render(&self, text: &mut TextSystem, images: &mut ImageStore) -> Document {
        let mut doc = self.base.clone();
        if self.is_empty() {
            return doc;
        }
        let grid = self.rasterize(text, images);
        let at = (self.at.0 as i32, self.at.1 as i32);
        let grid = match self.base.selection() {
            Selection::None => grid,
            s => {
                let mut g = grid.clone();
                for y in 0..grid.height() as i64 {
                    for x in 0..grid.width() as i64 {
                        let p = grid.pixel(x, y);
                        let cov = s.coverage(x + i64::from(at.0), y + i64::from(at.1));
                        if p.a() != 0 && cov != 255 {
                            g.set_pixel(x, y, p.scale(cov));
                        }
                    }
                }
                g
            }
        };
        let layer = &self.base.layer(self.layer).tiles;
        doc.layer_mut(self.layer).tiles = transform::place(layer, &grid, at);
        doc
    }

    /// The text as pixels: glyph masks in the color (color glyphs as they are), in a grid
    /// the size of its box.
    fn rasterize(&self, text: &mut TextSystem, images: &mut ImageStore) -> TileGrid {
        let style = self.style();
        let (lh, ascent) = self.line_box(text);
        let b = self.bounds(text);
        let (w, h) = (b.w.max(1) as usize, b.h.max(1) as usize);
        let mut list = DrawList::new();
        let mut layout = LineLayout::default();
        for (i, line) in self.text().split('\n').enumerate() {
            text.layout_line(line, &style, &mut layout);
            let baseline = (i as f32 * lh + ascent) as i32;
            text.draw_line(
                &layout,
                &style,
                0.0,
                baseline,
                Color::rgb(0xFFFFFF),
                (f32::MIN, f32::MAX),
                &mut list,
                images,
            );
        }
        let mut px = vec![0u32; w * h];
        for cmd in list.commands() {
            let (id, x0, y0, tint) = match *cmd {
                DrawCmd::Mask { image, x, y, .. } => (image, x, y, true),
                DrawCmd::Image { image, x, y } => (image, x, y, false),
                _ => continue,
            };
            let Some(img) = images.get(id) else { continue };
            for gy in 0..img.height as i32 {
                for gx in 0..img.width as i32 {
                    let (x, y) = (x0 + gx, y0 + gy);
                    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                        continue;
                    }
                    let i = (gy as u32 * img.width + gx as u32) as usize;
                    let src = match (img.format, tint) {
                        (ImageFormat::Alpha, _) => {
                            let a = img.data[i];
                            let a = if self.antialias {
                                a
                            } else if a >= 128 {
                                255
                            } else {
                                0
                            };
                            self.color.scale(a)
                        }
                        (ImageFormat::Rgba, _) => {
                            let d = &img.data[i * 4..i * 4 + 4];
                            Px(u32::from(d[3]) << 24
                                | u32::from(d[0]) << 16
                                | u32::from(d[1]) << 8
                                | u32::from(d[2]))
                        }
                    };
                    let d = &mut px[y as usize * w + x as usize];
                    *d = src.over(Px(*d)).0;
                }
            }
        }
        TileGrid::from_fn(w as u32, h as u32, |col, row| {
            let mut t = Tile::Empty;
            let tp = t.pixels_mut();
            for y in 0..TILE {
                let sy = row as usize * TILE + y;
                if sy >= h {
                    break;
                }
                for x in 0..TILE {
                    let sx = col as usize * TILE + x;
                    if sx < w {
                        tp[y * TILE + x] = px[sy * w + sx];
                    }
                }
            }
            t.demoted()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fude_platform::Modifiers;

    fn press(c: &str) -> KeyInput {
        KeyInput {
            key: Key::Character(c.into()),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::default(),
            text: Some(c.into()),
            base: Some(c.into()),
        }
    }

    #[test]
    fn typing_draws_text_in_the_color() {
        let doc = Document::new(400, 200, Px::WHITE);
        let mut t = TextEdit::new((20.0, 20.0), 40.0, true, true, Px::BLACK, &doc);
        let now = Instant::now();
        let mut copied = None;
        for c in ["H", "i"] {
            assert_eq!(t.key(&press(c), now, &mut copied), TextKey::Changed);
        }
        let mut text = TextSystem::new();
        let mut images = ImageStore::new();
        let d = t.render(&mut text, &mut images);
        let b = t.bounds(&mut text);
        let mut dark = 0;
        for y in b.y..b.bottom() {
            for x in b.x..b.right() {
                dark += u32::from(d.pixel(i64::from(x), i64::from(y)).r() < 100);
            }
        }
        assert!(dark > 100, "{dark} dark pixels");
        assert_eq!(d.pixel(10, 10), Px::WHITE, "outside the box");
        // Enter starts a line below; the caret follows.
        let enter = KeyInput {
            key: Key::Enter,
            text: None,
            base: None,
            ..press("x")
        };
        t.key(&enter, now, &mut copied);
        let ((cx, cy), lh) = t.caret(&text);
        assert_eq!(cx, 20.0);
        assert!((cy - (20.0 + lh)).abs() < 0.5);
    }
}
