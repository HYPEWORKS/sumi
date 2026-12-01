//! Pixel dimensions and the point of the artwork to keep fixed when resizing the canvas.

use std::time::Instant;

use fude_kit::access::{self, AccessTree};
use fude_kit::{Field, Painter, Part, TextInput, button};
use fude_platform::accesskit::{Action, ActionRequest, NodeId, Role, Toggled};
use fude_platform::{Key, KeyInput, Modifiers};
use fude_render::Rect;
use sumi_image::{Anchor, TILE};

use crate::parts;

const FIELDS: [Field; 2] = [Field(1), Field(2)];
const LABELS: [&str; 2] = ["Width (px)", "Height (px)"];
const ANCHORS: [&str; 9] = [
    "Top left",
    "Top",
    "Top right",
    "Left",
    "Center",
    "Right",
    "Bottom left",
    "Bottom",
    "Bottom right",
];
const APPLY: Part = Part::App(parts::DIALOG_BUTTON, 0);
const CANCEL: Part = Part::App(parts::DIALOG_BUTTON, 1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeEvent {
    Edit,
    Apply(u32, u32, Anchor, Anchor),
    Cancel,
}

pub struct ResizeDialog {
    fields: [TextInput; 2],
    max_pixels: u64,
    anchor: usize,
    focus: Part,
    area: Rect,
    anchors: [Rect; 9],
    buttons: [Rect; 2],
}

impl ResizeDialog {
    pub fn new(width: u32, height: u32, max_pixels: u64, now: Instant) -> Self {
        let mut fields = [width, height].map(|n| {
            let mut field = TextInput::new();
            field.set_text(&n.to_string());
            field
        });
        fields[0].set_focused(true, now);
        Self {
            fields,
            max_pixels,
            anchor: 0,
            focus: Part::Field(FIELDS[0]),
            area: Rect::default(),
            anchors: [Rect::default(); 9],
            buttons: [Rect::default(); 2],
        }
    }

    pub fn focus(&self) -> Part {
        self.focus
    }

    pub fn field(&mut self) -> Option<&mut TextInput> {
        let i = FIELDS.iter().position(|&f| Part::Field(f) == self.focus)?;
        Some(&mut self.fields[i])
    }

    pub fn field_at(&self, x: f32, y: f32) -> Option<usize> {
        self.fields.iter().position(|f| f.contains(x, y))
    }

    fn set_focus(&mut self, part: Part, now: Instant) {
        self.focus = part;
        for (i, field) in self.fields.iter_mut().enumerate() {
            field.set_focused(part == Part::Field(FIELDS[i]), now);
        }
        if let Part::App(parts::ANCHOR, i) = part {
            self.anchor = i;
        }
    }

    fn dimensions(&self) -> Result<(u32, u32), &'static str> {
        let parse = |field: &TextInput| field.text().trim().parse::<u32>().ok().filter(|&v| v > 0);
        let (Some(w), Some(h)) = (parse(&self.fields[0]), parse(&self.fields[1])) else {
            return Err("Use whole numbers greater than zero.");
        };
        // Even a thin canvas needs a composite and mip entry for every 64×64 tile.
        let cols = u64::from(w.div_ceil(TILE as u32));
        let rows = u64::from(h.div_ceil(TILE as u32));
        // At maximum zoom the image extent, its screen origin and its border must
        // fit together in a signed screen coordinate. Reserve half the range for placement.
        let max_extent = f64::from(i32::MAX / 2);
        if cols * rows > self.max_pixels / (TILE * TILE) as u64
            || f64::from(w.max(h)) * crate::MAX_ZOOM > max_extent
        {
            return Err("Canvas too large. Enter a smaller size.");
        }
        Ok((w, h))
    }

    fn apply(&self) -> ResizeEvent {
        let axes = [Anchor::Start, Anchor::Center, Anchor::End];
        match self.dimensions() {
            Ok((w, h)) => ResizeEvent::Apply(w, h, axes[self.anchor % 3], axes[self.anchor / 3]),
            Err(_) => ResizeEvent::Edit,
        }
    }

    pub fn key(&mut self, key: &KeyInput, now: Instant) -> ResizeEvent {
        if !key.pressed {
            return ResizeEvent::Edit;
        }
        match key.key {
            Key::Escape => return ResizeEvent::Cancel,
            Key::Enter if self.focus == CANCEL => return ResizeEvent::Cancel,
            Key::Enter => return self.apply(),
            Key::Tab => {
                let order = [
                    Part::Field(FIELDS[0]),
                    Part::Field(FIELDS[1]),
                    Part::App(parts::ANCHOR, self.anchor),
                    APPLY,
                    CANCEL,
                ];
                let i = order.iter().position(|&p| p == self.focus).unwrap_or(0);
                let step = if key.modifiers.shift {
                    order.len() - 1
                } else {
                    1
                };
                self.set_focus(order[(i + step) % order.len()], now);
                if let Some(f) = self.field() {
                    f.select_all();
                }
            }
            Key::Character(ref c) if c == " " && self.focus == APPLY => return self.apply(),
            Key::Character(ref c) if c == " " && self.focus == CANCEL => {
                return ResizeEvent::Cancel;
            }
            _ if matches!(self.focus, Part::App(parts::ANCHOR, _)) => {
                let i = self.anchor;
                let next = match key.key {
                    Key::Left if !i.is_multiple_of(3) => i - 1,
                    Key::Right if i % 3 < 2 => i + 1,
                    Key::Up if i >= 3 => i - 3,
                    Key::Down if i < 6 => i + 3,
                    _ => i,
                };
                self.set_focus(Part::App(parts::ANCHOR, next), now);
            }
            _ => {
                if let Some(f) = self.field() {
                    if key.modifiers.primary() && key.shortcut_char() == Some("a") {
                        f.select_all();
                    } else {
                        f.key(key, now);
                    }
                }
            }
        }
        ResizeEvent::Edit
    }

    pub fn mouse_down(
        &mut self,
        p: &mut Painter,
        x: f32,
        y: f32,
        clicks: u8,
        mods: Modifiers,
        now: Instant,
    ) -> ResizeEvent {
        if let Some(i) = self.field_at(x, y) {
            self.set_focus(Part::Field(FIELDS[i]), now);
            self.fields[i].mouse_down(p, x, clicks, mods, now);
        } else if let Some(i) = self
            .anchors
            .iter()
            .position(|r| r.contains(x as i32, y as i32))
        {
            self.set_focus(Part::App(parts::ANCHOR, i), now);
        } else if self.buttons[0].contains(x as i32, y as i32) {
            return self.apply();
        } else if self.buttons[1].contains(x as i32, y as i32) {
            return ResizeEvent::Cancel;
        }
        ResizeEvent::Edit
    }

    pub fn draw(&mut self, p: &mut Painter, window: Rect, now: Instant) {
        let t = p.theme;
        p.rect(window, t.scrim);
        let (w, h) = (p.px(390.0).min(window.w), p.px(256.0).min(window.h));
        let x = window.x + (window.w - w) / 2;
        let y = window.y + (window.h - h) / 2;
        let pad = p.px(16.0);
        // Keep the controls reachable down to the minimum window height.
        let row = |at: i32| y + h * at / 256;
        self.area = Rect::new(x, y, w, h);
        p.rect(Rect::new(x - 1, y - 1, w + 2, h + 2), t.border);
        p.rect(self.area, t.dialog_bg);
        let title = p.style(15.0);
        let label = p.style(12.0);
        p.text("Resize Canvas", &title, (x + pad) as f32, row(28), t.text);
        let fw = ((w - 3 * pad) / 2).max(1);
        for (i, f) in self.fields.iter_mut().enumerate() {
            let left = x + pad + i as i32 * (fw + pad);
            p.text(LABELS[i], &label, left as f32, row(54), t.chrome_text);
            let r = Rect::new(left, row(60), fw, p.px(28.0));
            f.draw(p, r, now, "", false);
        }
        let cell = (h * 25 / 256).max(1);
        for (i, r) in self.anchors.iter_mut().enumerate() {
            *r = Rect::new(
                x + pad + (i % 3) as i32 * cell,
                row(105) + (i / 3) as i32 * cell,
                cell - 1,
                cell - 1,
            );
            let on = i == self.anchor;
            p.rect(*r, if on { t.accent } else { t.button_bg });
            let dot = p.px(5.0);
            p.rect(
                Rect::new(r.x + (r.w - dot) / 2, r.y + (r.h - dot) / 2, dot, dot),
                if on {
                    t.accent_text
                } else {
                    t.chrome_text_muted
                },
            );
        }
        let left = (x + 2 * pad + 3 * cell) as f32;
        p.text("Anchor", &label, left, row(135), t.chrome_text_muted);
        p.text(ANCHORS[self.anchor], &label, left, row(154), t.text);
        let dimensions = self.dimensions();
        if let Err(error) = dimensions {
            let fitted = p.fit(error, &label, (w - 2 * pad) as f32);
            p.text(&fitted, &label, (x + pad) as f32, row(201), t.error);
        }
        let bw = p.px(82.0);
        let by = row(212);
        for (i, (part, name)) in [(APPLY, "Resize"), (CANCEL, "Cancel")]
            .into_iter()
            .enumerate()
        {
            let r = Rect::new(
                x + w - pad - bw - (1 - i as i32) * (bw + p.px(8.0)),
                by,
                bw,
                p.px(28.0),
            );
            self.buttons[i] = r;
            button(p, r, name, false, false, i == 0 && dimensions.is_ok());
            if part == self.focus {
                p.rect(Rect::new(r.x, r.bottom() + 1, r.w, p.px(2.0)), t.accent);
            }
        }
        if let Part::App(parts::ANCHOR, i) = self.focus {
            let r = self.anchors[i];
            p.rect(
                Rect::new(r.x, r.bottom() - p.px(2.0), r.w, p.px(2.0)),
                t.text,
            );
        }
    }

    pub fn access(&mut self, p: &mut Painter, tree: &mut AccessTree) -> NodeId {
        let mut children = Vec::new();
        for (i, f) in self.fields.iter_mut().enumerate() {
            children.push(f.access(p, tree, FIELDS[i], LABELS[i], "", false));
        }
        for (i, r) in self.anchors.iter().enumerate() {
            let mut n = access::clickable(Role::RadioButton, &format!("Anchor {}", ANCHORS[i]), *r);
            n.set_toggled(if self.anchor == i {
                Toggled::True
            } else {
                Toggled::False
            });
            n.add_action(Action::Focus);
            children.push(tree.push(Part::App(parts::ANCHOR, i), n));
        }
        for (i, (part, name)) in [(APPLY, "Resize"), (CANCEL, "Cancel")]
            .into_iter()
            .enumerate()
        {
            let mut n = access::clickable(Role::Button, name, self.buttons[i]);
            if part == APPLY && self.dimensions().is_err() {
                n.set_disabled();
            }
            n.add_action(Action::Focus);
            children.push(tree.push(part, n));
        }
        let mut d = access::labeled(Role::Dialog, "Resize Canvas", self.area);
        if let Err(error) = self.dimensions() {
            d.set_description(error);
        }
        d.set_modal();
        d.set_children(children);
        tree.push(Part::App(parts::RESIZE_DIALOG, 0), d)
    }

    pub fn access_action(
        &mut self,
        part: Part,
        request: &ActionRequest,
        now: Instant,
    ) -> ResizeEvent {
        match (part, request.action) {
            (APPLY, Action::Click) => return self.apply(),
            (CANCEL, Action::Click) => return ResizeEvent::Cancel,
            (Part::Field(f), _) if FIELDS.contains(&f) => {
                self.set_focus(part, now);
                if let Some(input) = self.field() {
                    input.access_action(f, request, now);
                }
            }
            (Part::App(parts::ANCHOR, i), Action::Focus | Action::Click) if i < 9 => {
                self.set_focus(part, now)
            }
            (APPLY | CANCEL, Action::Focus) => self.set_focus(part, now),
            _ => {}
        }
        ResizeEvent::Edit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_resize_validates_the_size_and_positions_the_anchor() {
        let now = Instant::now();
        let mut d = ResizeDialog::new(1920, 1080, 1 << 30, now);
        let press = |d: &mut ResizeDialog, key| {
            d.key(
                &KeyInput {
                    key,
                    pressed: true,
                    repeat: false,
                    text: None,
                    base: None,
                    modifiers: Modifiers::default(),
                },
                now,
            )
        };
        for invalid in ["0", "-4", "2.5", "99999999999", "90000000"] {
            d.field().unwrap().set_text(invalid);
            assert_eq!(press(&mut d, Key::Enter), ResizeEvent::Edit);
        }
        // A single row or column can fit the tile budget while overflowing the viewport.
        let max_side = (f64::from(i32::MAX / 2) / crate::MAX_ZOOM) as u32;
        for (w, h) in [(max_side + 1, 1), (1, max_side + 1), (16_777_216, 1)] {
            d.fields[0].set_text(&w.to_string());
            d.fields[1].set_text(&h.to_string());
            assert_eq!(press(&mut d, Key::Enter), ResizeEvent::Edit);
        }
        d.fields[0].set_text(&max_side.to_string());
        d.fields[1].set_text("1");
        assert_eq!(
            press(&mut d, Key::Enter),
            ResizeEvent::Apply(max_side, 1, Anchor::Start, Anchor::Start)
        );
        d.field().unwrap().set_text("640");
        press(&mut d, Key::Tab);
        d.field().unwrap().paste("480", now);
        press(&mut d, Key::Tab);
        press(&mut d, Key::Right);
        press(&mut d, Key::Down);
        press(&mut d, Key::Down);
        assert_eq!(
            press(&mut d, Key::Enter),
            ResizeEvent::Apply(640, 480, Anchor::Center, Anchor::End)
        );
        assert_eq!(press(&mut d, Key::Escape), ResizeEvent::Cancel);
    }
}
