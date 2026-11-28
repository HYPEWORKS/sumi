//! The color dialog, drawn in the window: a saturation and value square, hue and alpha
//! bars, a hex field, the new color against the old, OK and Cancel.

use std::time::Instant;

use fude_kit::access::{self, AccessTree};
use fude_kit::{Field, InputKey, Painter, Part, TextInput, button};
use fude_platform::accesskit::{Action, ActionData, ActionRequest, NodeId, Role};
use fude_platform::{Key, KeyInput, Modifiers};
use fude_render::{Image, ImageFormat, ImageId, Rect};
use sumi_image::Px;

use crate::parts;
use crate::toolbox::{Which, swatch};

/// The hex field's accessibility number.
pub const HEX_FIELD: Field = Field(0);

/// Hue (0 to 360), saturation and value (0 to 1) of straight RGB.
pub fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max == 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let q = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    (q(r), q(g), q(b))
}

/// `#RRGGBB` or `#RRGGBBAA` (the `#` optional; three digits for short colors).
pub fn parse_hex(s: &str) -> Option<[u8; 4]> {
    let s = s.trim().trim_start_matches('#');
    let digit = |i: usize| u8::from_str_radix(s.get(i..i + 1)?, 16).ok();
    let byte = |i: usize| u8::from_str_radix(s.get(i..i + 2)?, 16).ok();
    match s.len() {
        3 => Some([digit(0)? * 17, digit(1)? * 17, digit(2)? * 17, 255]),
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 255]),
        8 => Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
        _ => None,
    }
}

pub fn hex(rgba: [u8; 4]) -> String {
    let [r, g, b, a] = rgba;
    if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Drag {
    Square,
    Hue,
    Alpha,
}

/// What an input did to the dialog.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ColorEvent {
    Redraw,
    /// Closed with OK: the new color.
    Ok(Px),
    Cancel,
    Ignored,
}

pub struct ColorDialog {
    pub which: Which,
    original: Px,
    /// Hue, saturation, value and alpha: kept apart from the color, so a gray keeps the
    /// hue it was given.
    h: f32,
    s: f32,
    v: f32,
    a: u8,
    hex: TextInput,
    hex_focused: bool,
    area: Rect,
    square: Rect,
    hue: Rect,
    alpha: Rect,
    ok: Rect,
    cancel: Rect,
    drag: Option<Drag>,
    hover: Option<usize>,
    /// Generated images and what they were made for.
    square_image: Option<(ImageId, i32, u32)>,
    hue_image: Option<(ImageId, i32)>,
    alpha_image: Option<(ImageId, i32, u32)>,
}

impl ColorDialog {
    pub fn new(which: Which, color: Px, now: Instant) -> ColorDialog {
        let [r, g, b, a] = color.to_straight();
        let (h, s, v) = rgb_to_hsv(r, g, b);
        let mut hex = TextInput::new();
        hex.set_text(&self::hex([r, g, b, a]));
        hex.set_focused(false, now);
        ColorDialog {
            which,
            original: color,
            h,
            s,
            v,
            a,
            hex,
            hex_focused: false,
            area: Rect::default(),
            square: Rect::default(),
            hue: Rect::default(),
            alpha: Rect::default(),
            ok: Rect::default(),
            cancel: Rect::default(),
            drag: None,
            hover: None,
            square_image: None,
            hue_image: None,
            alpha_image: None,
        }
    }

    /// The color as it is now.
    pub fn color(&self) -> Px {
        let (r, g, b) = hsv_to_rgb(self.h, self.s, self.v);
        Px::from_straight(r, g, b, self.a)
    }

    fn straight(&self) -> [u8; 4] {
        let (r, g, b) = hsv_to_rgb(self.h, self.s, self.v);
        [r, g, b, self.a]
    }

    fn sync_hex(&mut self) {
        let text = hex(self.straight());
        if self.hex.text() != text {
            self.hex.set_text(&text);
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.area.contains(x as i32, y as i32)
    }

    fn drag_to(&mut self, d: Drag, x: f32, y: f32) {
        let frac = |v: f32, r: Rect, horizontal: bool| {
            // The last pixel is the end of the range, as the markers are drawn.
            if horizontal {
                ((v - r.x as f32) / (r.w - 1).max(1) as f32).clamp(0.0, 1.0)
            } else {
                ((v - r.y as f32) / (r.h - 1).max(1) as f32).clamp(0.0, 1.0)
            }
        };
        match d {
            Drag::Square => {
                self.s = frac(x, self.square, true);
                self.v = 1.0 - frac(y, self.square, false);
            }
            Drag::Hue => self.h = 360.0 * (1.0 - frac(y, self.hue, false)),
            Drag::Alpha => self.a = ((1.0 - frac(y, self.alpha, false)) * 255.0).round() as u8,
        }
        self.sync_hex();
    }

    pub fn mouse_down(
        &mut self,
        p: &mut Painter,
        x: f32,
        y: f32,
        clicks: u8,
        modifiers: Modifiers,
        now: Instant,
    ) -> ColorEvent {
        let (xi, yi) = (x as i32, y as i32);
        if !self.area.contains(xi, yi) {
            return ColorEvent::Ignored;
        }
        if self.ok.contains(xi, yi) {
            return ColorEvent::Ok(self.color());
        }
        if self.cancel.contains(xi, yi) {
            return ColorEvent::Cancel;
        }
        if self.hex.contains(x, y) {
            self.hex_focused = true;
            self.hex.set_focused(true, now);
            self.hex.mouse_down(p, x, clicks, modifiers, now);
            return ColorEvent::Redraw;
        }
        let d = if self.square.contains(xi, yi) {
            Drag::Square
        } else if self.hue.contains(xi, yi) {
            Drag::Hue
        } else if self.alpha.contains(xi, yi) {
            Drag::Alpha
        } else {
            return ColorEvent::Redraw;
        };
        self.focus_hex(false, now);
        self.drag = Some(d);
        self.drag_to(d, x, y);
        ColorEvent::Redraw
    }

    fn focus_hex(&mut self, on: bool, now: Instant) {
        self.hex_focused = on;
        self.hex.set_focused(on, now);
    }

    pub fn mouse_move(&mut self, p: &mut Painter, x: f32, y: f32) -> bool {
        if let Some(d) = self.drag {
            self.drag_to(d, x, y);
            return true;
        }
        if self.hex.mouse_move(p, x) {
            return true;
        }
        let hover = [self.ok, self.cancel]
            .iter()
            .position(|r| r.contains(x as i32, y as i32));
        let changed = hover != self.hover;
        self.hover = hover;
        changed
    }

    pub fn mouse_up(&mut self) {
        self.drag = None;
        self.hex.mouse_up();
    }

    pub fn key(&mut self, key: &KeyInput, now: Instant) -> ColorEvent {
        if !key.pressed {
            return ColorEvent::Ignored;
        }
        match key.key {
            Key::Escape => return ColorEvent::Cancel,
            Key::Enter => {
                self.apply_hex();
                return ColorEvent::Ok(self.color());
            }
            Key::Tab => {
                self.focus_hex(!self.hex_focused, now);
                return ColorEvent::Redraw;
            }
            _ => {}
        }
        if self.hex_focused {
            return match self.hex.key(key, now) {
                InputKey::Changed => {
                    self.apply_hex();
                    ColorEvent::Redraw
                }
                InputKey::Moved => ColorEvent::Redraw,
                InputKey::Ignored => ColorEvent::Ignored,
            };
        }
        ColorEvent::Ignored
    }

    /// Input method text for the hex field.
    pub fn ime(&mut self, ime: fude_platform::Ime, now: Instant) {
        if self.hex_focused && self.hex.ime(ime, now) == fude_kit::ImeChange::Text {
            self.apply_hex();
        }
    }

    /// Text typed or pasted into the hex field.
    pub fn paste(&mut self, text: &str, now: Instant) {
        if self.hex_focused {
            self.hex.paste(text, now);
            self.apply_hex();
        }
    }

    /// Takes the hex field's color, if it's one.
    fn apply_hex(&mut self) {
        if let Some([r, g, b, a]) = parse_hex(&self.hex.text()) {
            let (h, s, v) = rgb_to_hsv(r, g, b);
            // A gray keeps the hue it had.
            if s > 0.0 {
                self.h = h;
            }
            (self.s, self.v, self.a) = (s, v, a);
        }
    }

    pub fn caret_rect(&self) -> Option<Rect> {
        self.hex_focused.then(|| self.hex.caret_rect()).flatten()
    }

    pub fn draw(&mut self, p: &mut Painter, window: Rect, now: Instant) {
        let t = p.theme;
        p.rect(window, t.scrim);
        let (w, h) = (p.px(424.0), p.px(318.0));
        let x0 = window.x + (window.w - w) / 2;
        let y0 = window.y + (window.h - h) / 2;
        self.area = Rect::new(x0, y0, w, h);
        p.rect(self.area, t.border);
        let one = p.px(1.0).max(1);
        p.rect(
            Rect::new(x0 + one, y0 + one, w - 2 * one, h - 2 * one),
            t.dialog_bg,
        );
        let pad = p.px(18.0);
        let title = match self.which {
            Which::Primary => "Primary Color",
            Which::Secondary => "Secondary Color",
        };
        let style = p.style(14.0);
        let baseline = y0 + pad + p.px(12.0);
        p.text(title, &style, (x0 + pad) as f32, baseline, t.chrome_text);
        let top = y0 + pad + p.px(26.0);
        let side = p.px(200.0);
        let bar = p.px(22.0);
        self.square = Rect::new(x0 + pad, top, side, side);
        self.hue = Rect::new(self.square.right() + p.px(12.0), top, bar, side);
        self.alpha = Rect::new(self.hue.right() + p.px(10.0), top, bar, side);
        self.draw_square(p);
        self.draw_hue(p);
        self.draw_alpha(p);
        // Markers: a ring in the square, lines across the bars.
        let (mx, my) = (
            self.square.x + (self.s * (side - 1) as f32).round() as i32,
            self.square.y + ((1.0 - self.v) * (side - 1) as f32).round() as i32,
        );
        let r = p.px(5.0);
        let ring = Rect::new(mx - r, my - r, 2 * r, 2 * r);
        outline(p, ring, fude_render::Color::rgb(0xFFFFFF), one);
        outline(
            p,
            Rect::new(
                ring.x - one,
                ring.y - one,
                ring.w + 2 * one,
                ring.h + 2 * one,
            ),
            fude_render::Color::rgb(0x000000),
            one,
        );
        let hy = self.hue.y + ((1.0 - self.h / 360.0) * (side - 1) as f32).round() as i32;
        marker(p, self.hue, hy, one);
        let ay =
            self.alpha.y + ((1.0 - f32::from(self.a) / 255.0) * (side - 1) as f32).round() as i32;
        marker(p, self.alpha, ay, one);
        // The new color over the old, the hex field, the values.
        let right = self.alpha.right() + p.px(16.0);
        let cw = x0 + w - pad - right;
        let small = p.style(12.0);
        p.text(
            "New",
            &small,
            right as f32,
            top + p.px(10.0),
            t.chrome_text_muted,
        );
        swatch(
            p,
            Rect::new(right, top + p.px(16.0), cw, p.px(34.0)),
            self.color(),
            t.border,
        );
        swatch(
            p,
            Rect::new(right, top + p.px(50.0), cw, p.px(34.0)),
            self.original,
            t.border,
        );
        p.text(
            "Old",
            &small,
            right as f32,
            top + p.px(98.0),
            t.chrome_text_muted,
        );
        let hex_rect = Rect::new(right, top + p.px(116.0), cw, p.px(28.0));
        self.hex.draw(
            p,
            hex_rect,
            now,
            "#RRGGBB",
            parse_hex(&self.hex.text()).is_none(),
        );
        let [r8, g8, b8, a8] = self.straight();
        let values = [
            format!("R {r8}  G {g8}"),
            format!("B {b8}  A {a8}"),
            format!("H {}° S {}%", self.h.round(), (self.s * 100.0).round()),
            format!("V {}%", (self.v * 100.0).round()),
        ];
        for (i, line) in values.iter().enumerate() {
            p.text(
                line,
                &small,
                right as f32,
                top + p.px(164.0) + i as i32 * p.px(16.0),
                t.chrome_text_muted,
            );
        }
        // OK and Cancel.
        let bh = p.px(30.0);
        let bw = p.px(84.0);
        let by = y0 + h - pad - bh;
        self.cancel = Rect::new(x0 + w - pad - bw, by, bw, bh);
        self.ok = Rect::new(self.cancel.x - p.px(10.0) - bw, by, bw, bh);
        button(p, self.ok, "OK", false, self.hover == Some(0), true);
        button(
            p,
            self.cancel,
            "Cancel",
            false,
            self.hover == Some(1),
            false,
        );
    }

    fn draw_square(&mut self, p: &mut Painter) {
        let side = self.square.w;
        let hue_key = (self.h * 10.0).round() as u32;
        let image = |h: f32| {
            let n = side as usize;
            let mut data = vec![0u8; n * n * 4];
            for y in 0..n {
                for x in 0..n {
                    let (r, g, b) = hsv_to_rgb(
                        h,
                        x as f32 / (n - 1).max(1) as f32,
                        1.0 - y as f32 / (n - 1).max(1) as f32,
                    );
                    data[(y * n + x) * 4..][..4].copy_from_slice(&[r, g, b, 255]);
                }
            }
            Image {
                width: n as u32,
                height: n as u32,
                format: ImageFormat::Rgba,
                data,
            }
        };
        let id = match self.square_image {
            Some((id, s, k)) if s == side && k == hue_key => id,
            Some((id, _, _)) => {
                p.images.replace(id, image(self.h));
                id
            }
            None => p.images.insert(image(self.h)),
        };
        self.square_image = Some((id, side, hue_key));
        p.list.image(id, self.square.x, self.square.y);
    }

    fn draw_hue(&mut self, p: &mut Painter) {
        let (w, h) = (self.hue.w as usize, self.hue.h as usize);
        let make = || {
            let mut data = vec![0u8; w * h * 4];
            for y in 0..h {
                let (r, g, b) =
                    hsv_to_rgb(360.0 * (1.0 - y as f32 / (h - 1).max(1) as f32), 1.0, 1.0);
                for x in 0..w {
                    data[(y * w + x) * 4..][..4].copy_from_slice(&[r, g, b, 255]);
                }
            }
            Image {
                width: w as u32,
                height: h as u32,
                format: ImageFormat::Rgba,
                data,
            }
        };
        let id = match self.hue_image {
            Some((id, s)) if s == self.hue.h => id,
            Some((id, _)) => {
                p.images.replace(id, make());
                id
            }
            None => p.images.insert(make()),
        };
        self.hue_image = Some((id, self.hue.h));
        p.list.image(id, self.hue.x, self.hue.y);
    }

    fn draw_alpha(&mut self, p: &mut Painter) {
        let (w, h) = (self.alpha.w as usize, self.alpha.h as usize);
        let (r, g, b) = hsv_to_rgb(self.h, self.s, self.v);
        let key = u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
        let cell = (w / 2).max(1);
        let make = || {
            let mut data = vec![0u8; w * h * 4];
            for y in 0..h {
                let a = (255.0 * (1.0 - y as f32 / (h - 1).max(1) as f32)).round() as u8;
                let c = Px::from_straight(r, g, b, a);
                for x in 0..w {
                    let back = if (x / cell + y / cell) % 2 == 0 {
                        Px::WHITE
                    } else {
                        Px::opaque(0xCC_CCCC)
                    };
                    let o = c.over(back);
                    data[(y * w + x) * 4..][..4].copy_from_slice(&[o.r(), o.g(), o.b(), 255]);
                }
            }
            Image {
                width: w as u32,
                height: h as u32,
                format: ImageFormat::Rgba,
                data,
            }
        };
        let id = match self.alpha_image {
            Some((id, s, k)) if s == self.alpha.h && k == key => id,
            Some((id, _, _)) => {
                p.images.replace(id, make());
                id
            }
            None => p.images.insert(make()),
        };
        self.alpha_image = Some((id, self.alpha.h, key));
        p.list.image(id, self.alpha.x, self.alpha.y);
    }

    /// Describes the dialog: sliders for hue, saturation, value and alpha, the hex field,
    /// and the buttons.
    pub fn access(&mut self, p: &mut Painter, tree: &mut AccessTree) -> NodeId {
        let mut children = Vec::new();
        let sliders = [
            ("Hue", self.h, 360.0, "°", self.hue),
            ("Saturation", self.s * 100.0, 100.0, "%", self.square),
            ("Value", self.v * 100.0, 100.0, "%", self.square),
            (
                "Alpha",
                f32::from(self.a) * 100.0 / 255.0,
                100.0,
                "%",
                self.alpha,
            ),
        ];
        for (i, (label, value, max, unit, r)) in sliders.into_iter().enumerate() {
            let mut n = access::labeled(Role::Slider, label, r);
            n.set_numeric_value(f64::from(value.round()));
            n.set_min_numeric_value(0.0);
            n.set_max_numeric_value(max);
            n.set_value(format!("{}{unit}", value.round()));
            n.add_action(Action::Increment);
            n.add_action(Action::Decrement);
            n.add_action(Action::SetValue);
            children.push(tree.push(Part::App(parts::COLOR_SLIDER, i), n));
        }
        children.push(self.hex.access(
            p,
            tree,
            HEX_FIELD,
            "Hex",
            "#RRGGBB",
            parse_hex(&self.hex.text()).is_none(),
        ));
        children.push(tree.push(
            Part::App(parts::DIALOG_BUTTON, 0),
            access::clickable(Role::DefaultButton, "OK", self.ok),
        ));
        children.push(tree.push(
            Part::App(parts::DIALOG_BUTTON, 1),
            access::clickable(Role::Button, "Cancel", self.cancel),
        ));
        let title = match self.which {
            Which::Primary => "Primary Color",
            Which::Secondary => "Secondary Color",
        };
        let mut dialog = access::labeled(Role::Dialog, title, self.area);
        dialog.set_modal();
        dialog.set_children(children);
        tree.push(Part::App(parts::COLOR_DIALOG, 0), dialog)
    }

    /// Where keyboard focus is, for the accessibility tree.
    pub fn access_focus(&self) -> Part {
        if self.hex_focused {
            Part::Field(HEX_FIELD)
        } else {
            Part::App(parts::COLOR_SLIDER, 0)
        }
    }

    pub fn access_action(
        &mut self,
        part: Part,
        request: &ActionRequest,
        now: Instant,
    ) -> ColorEvent {
        match part {
            Part::App(parts::DIALOG_BUTTON, 0) if request.action == Action::Click => {
                ColorEvent::Ok(self.color())
            }
            Part::App(parts::DIALOG_BUTTON, 1) if request.action == Action::Click => {
                ColorEvent::Cancel
            }
            Part::Field(f) if f == HEX_FIELD => {
                self.focus_hex(true, now);
                if self.hex.access_action(HEX_FIELD, request, now) == InputKey::Changed {
                    self.apply_hex();
                }
                ColorEvent::Redraw
            }
            Part::App(parts::COLOR_SLIDER, i) => {
                let (value, max) = match i {
                    0 => (self.h, 360.0),
                    1 => (self.s * 100.0, 100.0),
                    2 => (self.v * 100.0, 100.0),
                    _ => (f32::from(self.a) * 100.0 / 255.0, 100.0),
                };
                let v = match (request.action, &request.data) {
                    (Action::Increment, _) => value + max / 20.0,
                    (Action::Decrement, _) => value - max / 20.0,
                    (Action::SetValue, Some(ActionData::NumericValue(v))) => *v as f32,
                    _ => return ColorEvent::Ignored,
                };
                let v = v.clamp(0.0, max);
                match i {
                    0 => self.h = v,
                    1 => self.s = v / 100.0,
                    2 => self.v = v / 100.0,
                    _ => self.a = (v * 255.0 / 100.0).round() as u8,
                }
                self.sync_hex();
                ColorEvent::Redraw
            }
            _ => ColorEvent::Ignored,
        }
    }
}

fn outline(p: &mut Painter, r: Rect, color: fude_render::Color, w: i32) {
    p.rect(Rect::new(r.x, r.y, r.w, w), color);
    p.rect(Rect::new(r.x, r.bottom() - w, r.w, w), color);
    p.rect(Rect::new(r.x, r.y, w, r.h), color);
    p.rect(Rect::new(r.right() - w, r.y, w, r.h), color);
}

/// A marker across a bar at `y`: dark and light lines, visible on any color.
fn marker(p: &mut Painter, bar: Rect, y: i32, one: i32) {
    let over = p.px(3.0);
    p.rect(
        Rect::new(bar.x - over, y - one, bar.w + 2 * over, one),
        fude_render::Color::rgb(0x000000),
    );
    p.rect(
        Rect::new(bar.x - over, y, bar.w + 2 * over, one),
        fude_render::Color::rgb(0xFFFFFF),
    );
    p.rect(
        Rect::new(bar.x - over, y + one, bar.w + 2 * over, one),
        fude_render::Color::rgb(0x000000),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_round_trips() {
        for &(r, g, b) in &[
            (255, 0, 0),
            (12, 200, 99),
            (128, 128, 128),
            (0, 0, 0),
            (250, 250, 10),
            (1, 2, 3),
        ] {
            let (h, s, v) = rgb_to_hsv(r, g, b);
            assert_eq!(hsv_to_rgb(h, s, v), (r, g, b));
        }
    }

    #[test]
    fn hex_parses_and_prints() {
        assert_eq!(parse_hex("#FF8000"), Some([255, 128, 0, 255]));
        assert_eq!(parse_hex("ff800080"), Some([255, 128, 0, 128]));
        assert_eq!(parse_hex("#f80"), Some([255, 136, 0, 255]));
        assert_eq!(parse_hex("#ggg"), None);
        assert_eq!(parse_hex("12345"), None);
        assert_eq!(hex([255, 128, 0, 255]), "#FF8000");
        assert_eq!(hex([255, 128, 0, 128]), "#FF800080");
    }

    #[test]
    fn the_dialog_edits_and_returns_a_color() {
        let now = Instant::now();
        let mut p = Painter::new(&fude_kit::SUMI);
        p.begin(1.0);
        let mut d = ColorDialog::new(Which::Primary, Px::opaque(0xFF0000), now);
        d.draw(&mut p, Rect::new(0, 0, 1000, 700), now);
        // The square's top-right corner: full saturation and value.
        let sq = d.square;
        d.mouse_down(
            &mut p,
            (sq.right() - 1) as f32,
            sq.y as f32,
            1,
            Modifiers::default(),
            now,
        );
        d.mouse_up();
        assert_eq!(d.color(), Px::opaque(0xFF0000));
        // Bottom of the square: black.
        d.mouse_down(
            &mut p,
            sq.x as f32 + 10.0,
            (sq.bottom() - 1) as f32,
            1,
            Modifiers::default(),
            now,
        );
        d.mouse_up();
        assert_eq!(d.color().to_straight()[..3], [0, 0, 0]);
        let enter = KeyInput {
            key: Key::Enter,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::default(),
            text: None,
            base: None,
        };
        assert!(matches!(d.key(&enter, now), ColorEvent::Ok(_)));
    }
}
