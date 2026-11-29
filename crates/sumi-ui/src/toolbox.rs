//! The toolbox: a narrow strip on the left with the tools, the primary and secondary
//! colors, and a palette.

use fude_kit::access::{self, AccessTree};
use fude_kit::{Painter, Part};
use fude_platform::MouseButton;
use fude_platform::accesskit::{Action, ActionRequest, NodeId, Role};
use fude_render::{Color, Rect};
use sumi_image::Px;

use crate::icons::{Icon, Icons};
use crate::parts;

/// The toolbox's width, logical pixels: two columns of tools.
pub const TOOLBOX_WIDTH: f32 = 76.0;

/// A tool's button.
#[derive(Clone, Debug)]
pub struct ToolButton {
    pub icon: Icon,
    /// What it's called, with its shortcut: "Brush (B)".
    pub label: String,
}

/// Which of the two colors.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Which {
    Primary,
    Secondary,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ToolboxEvent {
    Tool(usize),
    /// Open the color dialog for a color.
    EditColor(Which),
    Swap,
    /// A palette color was clicked: left sets the primary color, right the secondary.
    Pick(Px, Which),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Tool(usize),
    Color(Which),
    Swap,
    Palette(usize),
}

/// What the toolbox shows.
pub struct ToolboxState<'a> {
    pub tools: &'a [ToolButton],
    pub active: usize,
    pub primary: Px,
    pub secondary: Px,
    pub palette: &'a [Px],
}

#[derive(Default)]
pub struct Toolbox {
    area: Rect,
    tools: Vec<Rect>,
    primary: Rect,
    secondary: Rect,
    swap: Rect,
    palette: Vec<(Rect, Px)>,
    hover: Option<Hit>,
    labels: Vec<String>,
}

/// A color as fude-render draws it (straight alpha).
pub fn color_of(px: Px) -> Color {
    let [r, g, b, a] = px.to_straight();
    Color::rgba(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b), a)
}

/// A swatch: the color over a small checkerboard (so transparency shows), with a border.
pub fn swatch(p: &mut Painter, r: Rect, px: Px, border: Color) {
    let one = p.px(1.0).max(1);
    p.rect(r, border);
    let inner = Rect::new(r.x + one, r.y + one, r.w - 2 * one, r.h - 2 * one);
    if !px.is_opaque() {
        p.rect(inner, Color::rgb(0xFFFFFF));
        let cell = p.px(4.0).max(1);
        let mut y = inner.y;
        while y < inner.bottom() {
            let mut x = inner.x
                + if ((y - inner.y) / cell) % 2 == 0 {
                    0
                } else {
                    cell
                };
            while x < inner.right() {
                let c = Rect::new(x, y, cell, cell).intersect(inner);
                p.rect(c, Color::rgb(0xCCCCCC));
                x += 2 * cell;
            }
            y += cell;
        }
    }
    p.rect(inner, color_of(px));
}

impl Toolbox {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.area.contains(x as i32, y as i32)
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let (x, y) = (x as i32, y as i32);
        if let Some(i) = self.tools.iter().position(|r| r.contains(x, y)) {
            return Some(Hit::Tool(i));
        }
        if self.swap.contains(x, y) {
            return Some(Hit::Swap);
        }
        // The primary swatch is drawn over the secondary.
        if self.primary.contains(x, y) {
            return Some(Hit::Color(Which::Primary));
        }
        if self.secondary.contains(x, y) {
            return Some(Hit::Color(Which::Secondary));
        }
        self.palette
            .iter()
            .position(|(r, _)| r.contains(x, y))
            .map(Hit::Palette)
    }

    pub fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        let hover = if self.contains(x, y) {
            self.hit(x, y)
        } else {
            None
        };
        let changed = hover != self.hover;
        self.hover = hover;
        changed
    }

    pub fn mouse_down(&mut self, x: f32, y: f32, button: MouseButton) -> Option<ToolboxEvent> {
        let right = button == MouseButton::Right;
        Some(match self.hit(x, y)? {
            Hit::Tool(i) => ToolboxEvent::Tool(i),
            Hit::Color(w) => ToolboxEvent::EditColor(w),
            Hit::Swap => ToolboxEvent::Swap,
            Hit::Palette(i) => ToolboxEvent::Pick(
                self.palette[i].1,
                if right {
                    Which::Secondary
                } else {
                    Which::Primary
                },
            ),
        })
    }

    pub fn draw(
        &mut self,
        p: &mut Painter,
        icons: &mut Icons,
        area: Rect,
        state: &ToolboxState<'_>,
    ) {
        let ToolboxState {
            tools,
            active,
            primary,
            secondary,
            palette,
        } = *state;
        let t = p.theme;
        self.area = area;
        p.rect(area, t.chrome_bg);
        p.rect(
            Rect::new(area.right() - p.px(1.0), area.y, p.px(1.0), area.h),
            t.border,
        );
        let pad = p.px(6.0);
        let gap = p.px(4.0);
        let button = (area.w - 2 * pad - gap - p.px(1.0)) / 2;
        let icon = p.px(20.0) as u32;
        self.tools.clear();
        self.labels = tools.iter().map(|b| b.label.clone()).collect();
        let top = area.y + pad;
        for (i, b) in tools.iter().enumerate() {
            let (cx, cy) = (i as i32 % 2, i as i32 / 2);
            let r = Rect::new(
                area.x + pad + cx * (button + gap),
                top + cy * (button + gap),
                button,
                button,
            );
            let on = i == active;
            if on {
                p.rect(r, t.selection);
                p.rect(Rect::new(r.x, r.y, p.px(2.0), r.h), t.accent);
            } else if self.hover == Some(Hit::Tool(i)) {
                p.rect(r, t.button_bg);
            }
            let color = if on { t.text } else { t.chrome_text };
            icons.draw(
                p,
                b.icon,
                r.x + (r.w - icon as i32) / 2,
                r.y + (r.h - icon as i32) / 2,
                icon,
                color,
            );
            self.tools.push(r);
        }
        let mut y = top + tools.len().div_ceil(2) as i32 * (button + gap);
        // The two colors, overlapping, with the swap button at their corner.
        y += p.px(10.0);
        let sw = p.px(26.0);
        let off = p.px(12.0);
        let x0 = area.x + (area.w - sw - off) / 2;
        self.secondary = Rect::new(x0 + off, y + off, sw, sw);
        self.primary = Rect::new(x0, y, sw, sw);
        swatch(p, self.secondary, secondary, t.border);
        swatch(p, self.primary, primary, t.chrome_text_muted);
        let s = p.px(12.0);
        self.swap = Rect::new(
            self.primary.right() + p.px(1.0),
            self.primary.y - p.px(2.0),
            s,
            s,
        );
        let swap_color = if self.hover == Some(Hit::Swap) {
            t.text
        } else {
            t.chrome_text_muted
        };
        icons.draw(
            p,
            Icon::Swap,
            self.swap.x,
            self.swap.y,
            s as u32,
            swap_color,
        );
        // The palette, two columns.
        y = self.secondary.bottom() + p.px(14.0);
        let cell = (area.w - 2 * pad) / 2 - p.px(1.0);
        let cell = cell.min(p.px(18.0));
        let x0 = area.x + (area.w - 2 * cell - p.px(2.0)) / 2;
        self.palette.clear();
        for (i, &c) in palette.iter().enumerate() {
            let r = Rect::new(
                x0 + (i as i32 % 2) * (cell + p.px(2.0)),
                y + (i as i32 / 2) * (cell + p.px(2.0)),
                cell,
                cell,
            );
            if r.bottom() > area.bottom() - pad {
                break;
            }
            let border = if self.hover == Some(Hit::Palette(i)) {
                t.chrome_text
            } else {
                t.border
            };
            swatch(p, r, c, border);
            self.palette.push((r, c));
        }
    }

    /// Describes the toolbox: a toolbar of tool buttons (the current one pressed), the
    /// two colors, the swap button and the palette.
    pub fn access(
        &self,
        tree: &mut AccessTree,
        active: usize,
        primary: Px,
        secondary: Px,
    ) -> NodeId {
        let mut children = Vec::new();
        for (i, (r, label)) in self.tools.iter().zip(&self.labels).enumerate() {
            let mut node = access::clickable(Role::Button, label, *r);
            node.set_toggled(if i == active {
                fude_platform::accesskit::Toggled::True
            } else {
                fude_platform::accesskit::Toggled::False
            });
            children.push(tree.push(Part::App(parts::TOOL, i), node));
        }
        let describe = |which: &str, px: Px| {
            let [r, g, b, a] = px.to_straight();
            format!(
                "{which} color, #{r:02X}{g:02X}{b:02X}{}",
                if a == 255 {
                    String::new()
                } else {
                    format!(", {}% opaque", u32::from(a) * 100 / 255)
                }
            )
        };
        children.push(tree.push(
            Part::App(parts::COLOR, 0),
            access::clickable(Role::Button, &describe("Primary", primary), self.primary),
        ));
        children.push(tree.push(
            Part::App(parts::COLOR, 1),
            access::clickable(
                Role::Button,
                &describe("Secondary", secondary),
                self.secondary,
            ),
        ));
        children.push(tree.push(
            Part::App(parts::COLOR, 2),
            access::clickable(Role::Button, "Swap colors (X)", self.swap),
        ));
        for (i, (r, c)) in self.palette.iter().enumerate() {
            let [red, g, b, _] = c.to_straight();
            let label = format!("Palette color #{red:02X}{g:02X}{b:02X}");
            children.push(tree.push(
                Part::App(parts::PALETTE, i),
                access::clickable(Role::Button, &label, *r),
            ));
        }
        let mut bar = access::labeled(Role::Toolbar, "Tools", self.area);
        bar.set_children(children);
        tree.push(Part::App(parts::TOOLBOX, 0), bar)
    }

    /// What an assistive technology's click on a part of the toolbox does.
    pub fn access_action(&self, part: Part, request: &ActionRequest) -> Option<ToolboxEvent> {
        if request.action != Action::Click {
            return None;
        }
        match part {
            Part::App(parts::TOOL, i) if i < self.tools.len() => Some(ToolboxEvent::Tool(i)),
            Part::App(parts::COLOR, 0) => Some(ToolboxEvent::EditColor(Which::Primary)),
            Part::App(parts::COLOR, 1) => Some(ToolboxEvent::EditColor(Which::Secondary)),
            Part::App(parts::COLOR, 2) => Some(ToolboxEvent::Swap),
            Part::App(parts::PALETTE, i) => self
                .palette
                .get(i)
                .map(|(_, c)| ToolboxEvent::Pick(*c, Which::Primary)),
            _ => None,
        }
    }
}

/// MS Paint's palette, close enough: grays, then the colors, dark and light.
pub const PALETTE: [Px; 28] = [
    Px::opaque(0x000000),
    Px::opaque(0xFFFFFF),
    Px::opaque(0x7F7F7F),
    Px::opaque(0xC3C3C3),
    Px::opaque(0x880015),
    Px::opaque(0xB97A57),
    Px::opaque(0xED1C24),
    Px::opaque(0xFFAEC9),
    Px::opaque(0xFF7F27),
    Px::opaque(0xFFC90E),
    Px::opaque(0xFFF200),
    Px::opaque(0xEFE4B0),
    Px::opaque(0x22B14C),
    Px::opaque(0xB5E61D),
    Px::opaque(0x00A2E8),
    Px::opaque(0x99D9EA),
    Px::opaque(0x3F48CC),
    Px::opaque(0x7092BE),
    Px::opaque(0xA349A4),
    Px::opaque(0xC8BFE7),
    Px::opaque(0x5A3A22),
    Px::opaque(0x2B2A27),
    Px::opaque(0xE2553F),
    Px::opaque(0xFAF7F0),
    Px::opaque(0x0F6E5A),
    Px::opaque(0x1E3A8A),
    Px::opaque(0x6B21A8),
    Px::TRANSPARENT,
];
