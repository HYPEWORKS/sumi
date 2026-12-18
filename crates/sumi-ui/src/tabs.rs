//! Image tabs, with thumbnails, along the top of the window.

use fude_kit::access::{self, AccessTree};
use fude_kit::{Painter, Part};
use fude_platform::MouseButton;
use fude_platform::accesskit::{Action, ActionRequest, NodeId, Role};
use fude_render::{Color, ImageId, Rect};

use crate::parts;

/// The strip's height, logical pixels.
pub const TAB_STRIP_HEIGHT: f32 = 34.0;
/// A thumbnail's side, logical pixels.
pub const THUMBNAIL: f32 = 22.0;

/// What a tab shows.
pub struct TabInfo<'a> {
    pub title: &'a str,
    pub modified: bool,
    /// The image, small (an RGBA image of `THUMBNAIL` physical pixels at most a side).
    pub thumbnail: Option<(ImageId, i32, i32)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TabEvent {
    Activate(usize),
    Close(usize),
    /// A double click on the empty strip: a new image.
    New,
}

#[derive(Default)]
pub struct TabStrip {
    area: Rect,
    tabs: Vec<Rect>,
    closes: Vec<Rect>,
    titles: Vec<String>,
    hover: Option<usize>,
    active: usize,
}

impl TabStrip {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.area.contains(x as i32, y as i32)
    }

    pub fn mouse_down(
        &mut self,
        x: f32,
        y: f32,
        button: MouseButton,
        clicks: u8,
    ) -> Option<TabEvent> {
        let (x, y) = (x as i32, y as i32);
        if let Some(i) = self.closes.iter().position(|r| r.contains(x, y)) {
            return Some(TabEvent::Close(i));
        }
        match self.tabs.iter().position(|r| r.contains(x, y)) {
            Some(i) if button == MouseButton::Middle => Some(TabEvent::Close(i)),
            Some(i) => Some(TabEvent::Activate(i)),
            None if clicks == 2 && self.area.contains(x, y) => Some(TabEvent::New),
            None => None,
        }
    }

    pub fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        let hover = self
            .tabs
            .iter()
            .position(|r| r.contains(x as i32, y as i32));
        let changed = hover != self.hover;
        self.hover = hover;
        changed
    }

    pub fn draw(&mut self, p: &mut Painter, area: Rect, tabs: &[TabInfo<'_>], active: usize) {
        let t = p.theme;
        self.area = area;
        self.active = active;
        p.rect(area, t.chrome_bg);
        p.rect(
            Rect::new(area.x, area.bottom() - p.px(1.0), area.w, p.px(1.0)),
            t.border,
        );
        self.tabs.clear();
        self.closes.clear();
        self.titles = tabs.iter().map(|i| i.title.to_owned()).collect();
        let style = p.style(13.0);
        let pad = p.px(10.0);
        let thumb = p.px(THUMBNAIL);
        let close = p.px(16.0);
        let max_w = p.px(220.0);
        let n = tabs.len().max(1) as i32;
        let width = ((area.w - p.px(8.0)) / n).clamp(p.px(90.0), max_w);
        let mut x = area.x + p.px(4.0);
        // At minimum width the last visible tab can run into the button beside the strip.
        p.list.push_clip(area);
        for (i, tab) in tabs.iter().enumerate() {
            let r = Rect::new(x, area.y + p.px(3.0), width - p.px(2.0), area.h - p.px(4.0));
            if r.x >= area.right() {
                break;
            }
            let on = i == active;
            if on {
                p.rect(r, t.editor_bg);
                p.rect(Rect::new(r.x, r.y, r.w, p.px(2.0)), t.accent);
            } else if self.hover == Some(i) {
                p.rect(r, t.button_bg);
            }
            let mut tx = r.x + pad;
            // The thumbnail, centered in its square, over a checkerboard.
            let ty = r.y + (r.h - thumb) / 2;
            p.rect(Rect::new(tx, ty, thumb, thumb), Color::rgb(0xCCCCCC));
            let half = thumb / 2;
            p.rect(Rect::new(tx, ty, half, half), Color::rgb(0xFFFFFF));
            p.rect(
                Rect::new(tx + half, ty + half, thumb - half, thumb - half),
                Color::rgb(0xFFFFFF),
            );
            if let Some((id, w, h)) = tab.thumbnail {
                p.list.image(id, tx + (thumb - w) / 2, ty + (thumb - h) / 2);
            }
            tx += thumb + p.px(8.0);
            let label = if tab.modified {
                format!("{} •", tab.title)
            } else {
                tab.title.to_owned()
            };
            let room = (r.right() - pad - close - tx) as f32;
            let shown = p.fit(&label, &style, room.max(0.0));
            let baseline = p.center_baseline(r.y, r.h, &style);
            p.text(
                &shown,
                &style,
                tx as f32,
                baseline,
                if on { t.text } else { t.chrome_text },
            );
            let c = Rect::new(
                r.right() - pad / 2 - close,
                r.y + (r.h - close) / 2,
                close,
                close,
            );
            if on || self.hover == Some(i) {
                let small = p.style(12.0);
                let bl = p.center_baseline(c.y, c.h, &small);
                let cw = p.measure("×", &small);
                p.text(
                    "×",
                    &small,
                    c.x as f32 + (close as f32 - cw) / 2.0,
                    bl,
                    t.chrome_text_muted,
                );
            }
            self.tabs.push(r.intersect(area));
            self.closes.push(c.intersect(area));
            x += width;
        }
        p.list.pop_clip();
    }

    /// Describes the tabs: a tab list, each tab selected or not, with a close button.
    pub fn access(&self, tree: &mut AccessTree) -> NodeId {
        let mut children = Vec::new();
        for (i, (r, title)) in self.tabs.iter().zip(&self.titles).enumerate() {
            let mut node = access::clickable(Role::Tab, title, *r);
            node.set_selected(i == self.active);
            let close = tree.push(
                Part::App(parts::TAB_CLOSE, i),
                access::clickable(Role::Button, &format!("Close {title}"), self.closes[i]),
            );
            node.set_children(vec![close]);
            children.push(tree.push(Part::App(parts::TAB, i), node));
        }
        let mut list = access::labeled(Role::TabList, "Images", self.area);
        list.set_children(children);
        tree.push(Part::App(parts::TABS, 0), list)
    }

    pub fn access_action(&self, part: Part, request: &ActionRequest) -> Option<TabEvent> {
        match (part, request.action) {
            (Part::App(parts::TAB, i), Action::Click | Action::Focus) if i < self.tabs.len() => {
                Some(TabEvent::Activate(i))
            }
            (Part::App(parts::TAB_CLOSE, i), Action::Click) if i < self.tabs.len() => {
                Some(TabEvent::Close(i))
            }
            _ => None,
        }
    }
}
