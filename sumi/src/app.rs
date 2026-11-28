//! The application: the open image, the canvas view, input, drawing.

use std::time::{Duration, Instant};

use fude_kit::{
    AccessTree, Painter, Part, STATUS_BAR_HEIGHT, SUMI, StatusBarRects, Theme, WASHI, status_bar,
    status_bar_access,
};
use fude_platform::accesskit::{Node, Role, TreeUpdate};
use fude_platform::{
    Canvas, Ctx, CursorShape, Event, Key, KeyInput, MouseButton, OsTheme, ScrollUnit,
};
use fude_render::{Color, Rect};
use sumi_image::{Document, History, Px};
use sumi_ops::Composite;
use sumi_ui::{CanvasImage, CanvasPresenter, CanvasStyle, CanvasView, CpuPresenter};

/// sumi's own accessibility parts, beside the kit's.
pub mod parts {
    use fude_kit::Part;

    pub const CANVAS: Part = Part::App(0, 0);
}

/// Lines of the mouse wheel to logical pixels, when it pans.
const WHEEL_LINE: f64 = 48.0;

/// An open image: its history (whose current state is the document) and the composite
/// the canvas draws.
pub struct Image {
    pub name: String,
    pub history: History,
    pub composite: Composite,
}

impl Image {
    /// A blank canvas of one color: no pixel memory at all.
    pub fn blank(width: u32, height: u32, color: Px) -> Image {
        Image::new("Untitled", Document::new(width, height, color))
    }

    pub fn new(name: &str, doc: Document) -> Image {
        Image {
            name: name.to_owned(),
            composite: Composite::new(&doc),
            history: History::new("New Image", doc),
        }
    }

    /// The document as it is now.
    pub fn doc(&self) -> &Document {
        self.history.current()
    }

    /// Brings the composite up to the current state (after an edit, undo or redo).
    pub fn sync(&mut self) -> usize {
        self.composite.update(self.history.current())
    }
}

/// How long the last frame's parts took.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameTiming {
    /// Sampling the canvas.
    pub canvas: Duration,
    /// Drawing and rasterizing the UI over it.
    pub chrome: Duration,
}

pub struct Sumi {
    pub image: Image,
    pub view: CanvasView,
    pub presenter: CpuPresenter,
    pub painter: Painter,
    /// The window, physical pixels.
    size: (u32, u32),
    scale: f32,
    pointer: Option<(f32, f32)>,
    /// Panning: where the pointer was at the last move.
    panning: Option<(f32, f32)>,
    /// Space is held: dragging pans.
    space: bool,
    status: StatusBarRects,
    pub timing: FrameTiming,
    /// The view hasn't been placed yet: the image opens fitted at the first layout.
    unplaced: bool,
}

impl Sumi {
    pub fn new(image: Image) -> Sumi {
        let view = CanvasView::new(image.doc().width(), image.doc().height());
        Sumi {
            image,
            view,
            presenter: CpuPresenter::new(CanvasStyle::default()),
            painter: Painter::new(&SUMI),
            size: (0, 0),
            scale: 1.0,
            pointer: None,
            panning: None,
            space: false,
            status: StatusBarRects::default(),
            timing: FrameTiming::default(),
            unplaced: true,
        }
    }

    /// The size of the last frame drawn, physical pixels.
    pub fn frame_size(&self) -> (u32, u32) {
        self.size
    }

    pub fn window_title(&self) -> String {
        format!("{} — sumi", self.image.name)
    }

    pub fn set_theme(&mut self, theme: &'static Theme) {
        self.painter.theme = theme;
    }

    fn status_height(&self) -> i32 {
        (STATUS_BAR_HEIGHT * self.scale).round() as i32
    }

    /// Places the canvas for a window of `width` × `height` physical pixels.
    pub fn layout(&mut self, width: u32, height: u32, scale: f32) {
        self.size = (width, height);
        self.scale = scale;
        self.view.margin = 32.0 * f64::from(scale);
        let area = Rect::new(
            0,
            0,
            width as i32,
            (height as i32 - self.status_height()).max(1),
        );
        self.view.set_area(area);
        if self.unplaced && !area.is_empty() {
            self.view.open();
            self.unplaced = false;
        }
    }

    fn center(&self) -> (f64, f64) {
        let a = self.view.area;
        (a.x as f64 + a.w as f64 / 2.0, a.y as f64 + a.h as f64 / 2.0)
    }

    /// Zooms to `zoom` around the pointer if it's over the canvas, or the center.
    fn zoom_to(&mut self, zoom: f64) {
        let (x, y) = match self.pointer {
            Some((x, y)) if self.view.area.contains(x as i32, y as i32) => (x as f64, y as f64),
            _ => self.center(),
        };
        self.view.zoom_at(zoom, x, y);
    }

    pub fn event(&mut self, ctx: &mut Ctx<'_>, event: Event) {
        let redraw = match event {
            Event::CloseRequested => {
                ctx.exit();
                false
            }
            Event::Resized { .. } | Event::ScaleChanged(_) => true,
            Event::ThemeChanged(theme) => {
                self.set_theme(match theme {
                    OsTheme::Dark => &SUMI,
                    OsTheme::Light => &WASHI,
                });
                true
            }
            Event::Key(key) => self.key(ctx, &key),
            Event::Scroll {
                dx,
                dy,
                unit,
                modifiers,
            } => {
                if modifiers.primary() {
                    // Ctrl+wheel, and on most platforms a trackpad pinch, zooms.
                    let zoom = match unit {
                        ScrollUnit::Lines => self.view.stepped_zoom(-dy.round() as i32),
                        ScrollUnit::Pixels => self.view.zoom * f64::from(-dy * 0.005).exp(),
                    };
                    self.zoom_to(zoom);
                } else {
                    let (mut dx, mut dy) = (f64::from(dx), f64::from(dy));
                    if unit == ScrollUnit::Lines {
                        let line = WHEEL_LINE * f64::from(self.scale);
                        (dx, dy) = (dx * line, dy * line);
                    }
                    if modifiers.shift && dx == 0.0 {
                        (dx, dy) = (dy, 0.0);
                    }
                    self.view.pan(-dx, -dy);
                }
                true
            }
            Event::Pinch { x, y, delta } => {
                let zoom = self.view.zoom * (1.0 + f64::from(delta));
                self.view.zoom_at(zoom, f64::from(x), f64::from(y));
                true
            }
            Event::MouseDown { x, y, button, .. } => {
                let pans =
                    button == MouseButton::Middle || (button == MouseButton::Left && self.space);
                if pans && self.view.area.contains(x as i32, y as i32) {
                    self.panning = Some((x, y));
                    ctx.set_cursor(CursorShape::Grabbing);
                }
                false
            }
            Event::MouseMove { x, y, .. } => {
                let moved_pixel = self.pixel_under(self.pointer) != self.pixel_under(Some((x, y)));
                self.pointer = Some((x, y));
                if let Some((px, py)) = self.panning {
                    self.view.pan(f64::from(x - px), f64::from(y - py));
                    self.panning = Some((x, y));
                    true
                } else {
                    self.update_cursor(ctx);
                    moved_pixel
                }
            }
            Event::MouseUp { button, .. } => {
                if self.panning.is_some()
                    && matches!(button, MouseButton::Middle | MouseButton::Left)
                {
                    self.panning = None;
                    self.update_cursor(ctx);
                }
                false
            }
            Event::MouseLeave => {
                let was = self.pointer.take().is_some();
                was && self.panning.is_none()
            }
            Event::Focused(false) => {
                self.space = false;
                false
            }
            _ => false,
        };
        if redraw {
            ctx.request_redraw();
        }
    }

    fn update_cursor(&self, ctx: &mut Ctx<'_>) {
        let over = self
            .pointer
            .is_some_and(|(x, y)| self.view.area.contains(x as i32, y as i32));
        ctx.set_cursor(match () {
            _ if self.panning.is_some() => CursorShape::Grabbing,
            _ if self.space && over => CursorShape::Grab,
            _ => CursorShape::Default,
        });
    }

    fn pixel_under(&self, at: Option<(f32, f32)>) -> Option<(u32, u32)> {
        let (x, y) = at?;
        if !self.view.area.contains(x as i32, y as i32) {
            return None;
        }
        self.view.pixel_at(f64::from(x), f64::from(y))
    }

    fn key(&mut self, ctx: &mut Ctx<'_>, key: &KeyInput) -> bool {
        if key.key == Key::Character(" ".into()) && !key.modifiers.primary() {
            if !key.repeat {
                self.space = key.pressed;
                self.update_cursor(ctx);
            }
            return false;
        }
        if !key.pressed || !key.modifiers.primary() {
            return false;
        }
        let shift = key.modifiers.shift;
        match key.shortcut_char() {
            Some("z") if !shift => self.undo(false),
            Some("z") | Some("y") => self.undo(true),
            Some("0") => self.view.fit(),
            Some("1") => self.zoom_to(1.0),
            Some("=" | "+") => self.zoom_to(self.view.stepped_zoom(1)),
            Some("-") => self.zoom_to(self.view.stepped_zoom(-1)),
            Some("q") => {
                ctx.exit();
                return false;
            }
            _ => return false,
        }
        true
    }

    /// Undoes (or redoes) the last edit.
    fn undo(&mut self, redo: bool) {
        let h = &mut self.image.history;
        if redo {
            h.redo()
        } else {
            h.undo()
        };
        self.image.sync();
    }

    pub fn draw(&mut self, canvas: &mut Canvas<'_>, scale: f32) {
        let (w, h) = (canvas.width() as u32, canvas.height() as u32);
        if (w, h) != self.size || scale != self.scale {
            self.layout(w, h, scale);
        }
        let start = Instant::now();
        let image = CanvasImage {
            tiles: self.image.composite.tiles(),
            mips: self.image.composite.mips(),
        };
        self.presenter
            .draw(image, &self.view, canvas, canvas.bounds(), scale);
        let sampled = Instant::now();

        let bar = self.status_height();
        let (left, items) = self.status_text();
        let p = &mut self.painter;
        p.begin(scale);
        // A hairline around the image, so a white image is seen to end on a light theme.
        let r = self.view.image_rect();
        let one = p.px(1.0).max(1);
        let edge = Color::rgba(0x000000, 0x40);
        p.list.push_clip(self.view.area);
        p.rect(Rect::new(r.x - one, r.y - one, r.w + 2 * one, one), edge);
        p.rect(Rect::new(r.x - one, r.bottom(), r.w + 2 * one, one), edge);
        p.rect(Rect::new(r.x - one, r.y, one, r.h), edge);
        p.rect(Rect::new(r.right(), r.y, one, r.h), edge);
        p.list.pop_clip();

        let area = Rect::new(0, h as i32 - bar, w as i32, bar);
        self.status = status_bar(p, area, &left, None, &items);
        p.finish(canvas);
        self.timing = FrameTiming {
            canvas: sampled - start,
            chrome: sampled.elapsed(),
        };
    }

    /// The status bar: the pixel under the pointer, then the image size and the zoom.
    fn status_text(&self) -> (String, Vec<String>) {
        let left = match self.pixel_under(self.pointer) {
            Some((x, y)) => format!("{x}, {y}"),
            None => String::new(),
        };
        let (w, h) = self.view.image;
        (left, vec![format!("{w} × {h}"), zoom_label(self.view.zoom)])
    }

    pub fn access_tree(&mut self) -> TreeUpdate {
        let mut tree = AccessTree::new();
        let mut canvas = Node::new(Role::Image);
        let (w, h) = self.view.image;
        canvas.set_label(format!("{}, {w} × {h} pixels", self.image.name));
        canvas.set_bounds(fude_kit::bounds(self.view.area));
        let canvas = tree.push(parts::CANVAS, canvas);
        let (left, items) = self.status_text();
        let status = status_bar_access(&mut tree, &self.status, &left, None, false, &items);
        let mut window = Node::new(Role::Window);
        window.set_label(self.window_title());
        window.set_bounds(fude_kit::bounds(Rect::new(
            0,
            0,
            self.size.0 as i32,
            self.size.1 as i32,
        )));
        window.set_children(vec![canvas, status]);
        tree.push(Part::Window, window);
        tree.finish(parts::CANVAS)
    }
}

/// "25%", "33.3%", "6400%".
pub fn zoom_label(zoom: f64) -> String {
    let percent = zoom * 100.0;
    if (percent - percent.round()).abs() < 0.05 {
        format!("{}%", percent.round())
    } else {
        format!("{percent:.1}%")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_labels() {
        assert_eq!(zoom_label(0.25), "25%");
        assert_eq!(zoom_label(1.0 / 3.0), "33.3%");
        assert_eq!(zoom_label(64.0), "6400%");
        assert_eq!(zoom_label(0.254), "25.4%");
    }

    #[test]
    fn draws_a_blank_canvas_and_the_status_bar() {
        let mut app = Sumi::new(Image::blank(800, 600, Px::WHITE));
        let (w, h) = (1280usize, 800usize);
        let mut px = vec![0u32; w * h];
        app.draw(&mut Canvas::new(&mut px, w, h), 1.0);
        assert_eq!(app.view.zoom, 1.0, "opens at 100% when it fits");
        let r = app.view.image_rect();
        assert_eq!((r.w, r.h), (800, 600));
        let mid = (r.y + 300) as usize * w + (r.x + 400) as usize;
        assert_eq!(px[mid], 0xFF_FFFF);
        assert_eq!(px[w * 5 + 5], CanvasStyle::default().surround);
        // The status bar is drawn at the bottom in the theme's chrome color.
        assert_eq!(px[(h - 2) * w + 2], SUMI.chrome_bg.pixel());
        let tree = app.access_tree();
        assert!(tree.nodes.len() >= 4);
    }
}
