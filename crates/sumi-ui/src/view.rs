//! Where the canvas is on screen: zoom, scroll, and the conversions between screen and
//! canvas pixels.

use fude_render::Rect;

/// Zoom levels the zoom commands and the mouse wheel step through, as fractions.
pub const ZOOM_STEPS: [f64; 26] = [
    0.01,
    0.02,
    0.03,
    0.05,
    0.08,
    0.12,
    0.16,
    0.25,
    1.0 / 3.0,
    0.5,
    2.0 / 3.0,
    1.0,
    1.5,
    2.0,
    3.0,
    4.0,
    5.0,
    6.0,
    8.0,
    12.0,
    16.0,
    24.0,
    32.0,
    48.0,
    64.0,
    128.0,
];

pub const MIN_ZOOM: f64 = ZOOM_STEPS[0];
pub const MAX_ZOOM: f64 = ZOOM_STEPS[ZOOM_STEPS.len() - 1];

/// How the canvas maps to the screen. Zoom is physical pixels per canvas pixel, so at
/// 100% every canvas pixel is one pixel of the display, unresampled, at any scale factor.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasView {
    /// Physical pixels per canvas pixel.
    pub zoom: f64,
    /// The canvas point at the top-left corner of the viewport, in canvas pixels.
    pub scroll: (f64, f64),
    /// The viewport on screen, physical pixels.
    pub area: Rect,
    /// The image's size, canvas pixels.
    pub image: (u32, u32),
    /// How far past its edges a zoomed-in image can be scrolled, physical pixels.
    pub margin: f64,
}

impl CanvasView {
    pub fn new(width: u32, height: u32) -> CanvasView {
        CanvasView {
            zoom: 1.0,
            scroll: (0.0, 0.0),
            area: Rect::default(),
            image: (width.max(1), height.max(1)),
            margin: 32.0,
        }
    }

    /// Moves the viewport, keeping the canvas point at its center where it was.
    pub fn set_area(&mut self, area: Rect) {
        if area == self.area {
            return;
        }
        let center = self.to_canvas(
            self.area.x as f64 + self.area.w as f64 / 2.0,
            self.area.y as f64 + self.area.h as f64 / 2.0,
        );
        let first = self.area.is_empty();
        self.area = area;
        if first {
            self.clamp();
        } else {
            self.scroll = (
                center.0 - area.w as f64 / 2.0 / self.zoom,
                center.1 - area.h as f64 / 2.0 / self.zoom,
            );
            self.clamp();
        }
    }

    /// The zoom at which the whole image fits the viewport.
    pub fn fit_zoom(&self) -> f64 {
        let (w, h) = (f64::from(self.image.0), f64::from(self.image.1));
        let m = 2.0 * self.margin.min(self.area.w.min(self.area.h) as f64 / 8.0);
        let fit = ((self.area.w as f64 - m) / w).min((self.area.h as f64 - m) / h);
        fit.clamp(MIN_ZOOM, MAX_ZOOM)
    }

    /// Zooms so the whole image fits, centered.
    pub fn fit(&mut self) {
        self.zoom = self.fit_zoom();
        self.center();
    }

    /// How an image opens: at 100% if it fits, otherwise fitted.
    pub fn open(&mut self) {
        self.zoom = self.fit_zoom().min(1.0);
        self.center();
    }

    /// Keeps a fully visible image in view when its canvas changes size. A zoomed-in
    /// view keeps its magnification and scroll position within the new canvas.
    pub fn set_image_size(&mut self, size: (u32, u32)) {
        let fitted = self.zoom <= self.fit_zoom();
        self.image = size;
        if fitted {
            self.zoom = self.zoom.min(self.fit_zoom());
            self.center();
        } else {
            self.clamp();
        }
    }

    pub fn center(&mut self) {
        let (w, h) = (f64::from(self.image.0), f64::from(self.image.1));
        self.scroll = (
            w / 2.0 - self.area.w as f64 / 2.0 / self.zoom,
            h / 2.0 - self.area.h as f64 / 2.0 / self.zoom,
        );
        self.clamp();
    }

    /// Sets the zoom, keeping the canvas point under (`x`, `y`) on screen where it is.
    pub fn zoom_at(&mut self, zoom: f64, x: f64, y: f64) {
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let (u, v) = self.to_canvas(x, y);
        self.zoom = zoom;
        self.scroll = (
            u - (x - self.area.x as f64) / zoom,
            v - (y - self.area.y as f64) / zoom,
        );
        self.clamp();
    }

    /// The next zoom step in (`steps` > 0) or out, from the current zoom.
    pub fn stepped_zoom(&self, steps: i32) -> f64 {
        let mut zoom = self.zoom;
        for _ in 0..steps.unsigned_abs() {
            zoom = if steps > 0 {
                ZOOM_STEPS
                    .iter()
                    .copied()
                    .find(|&z| z > zoom * 1.0001)
                    .unwrap_or(MAX_ZOOM)
            } else {
                ZOOM_STEPS
                    .iter()
                    .rev()
                    .copied()
                    .find(|&z| z < zoom / 1.0001)
                    .unwrap_or(MIN_ZOOM)
            };
        }
        zoom
    }

    /// Moves the canvas by (`dx`, `dy`) screen pixels (positive moves it right and down).
    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.scroll.0 -= dx / self.zoom;
        self.scroll.1 -= dy / self.zoom;
        self.clamp();
    }

    /// The canvas point at a screen point, in canvas pixels (fractional).
    pub fn to_canvas(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.scroll.0 + (x - self.area.x as f64) / self.zoom,
            self.scroll.1 + (y - self.area.y as f64) / self.zoom,
        )
    }

    /// The screen point of a canvas point.
    pub fn to_screen(&self, u: f64, v: f64) -> (f64, f64) {
        (
            self.area.x as f64 + (u - self.scroll.0) * self.zoom,
            self.area.y as f64 + (v - self.scroll.1) * self.zoom,
        )
    }

    /// The canvas pixel under a screen point, if it's on the image.
    pub fn pixel_at(&self, x: f64, y: f64) -> Option<(u32, u32)> {
        let (u, v) = self.to_canvas(x, y);
        let (w, h) = (f64::from(self.image.0), f64::from(self.image.1));
        (u >= 0.0 && v >= 0.0 && u < w && v < h).then_some((u as u32, v as u32))
    }

    /// The screen pixels the image covers: those whose centers are on it.
    pub fn image_rect(&self) -> Rect {
        let (x0, y0) = self.to_screen(0.0, 0.0);
        let (x1, y1) = self.to_screen(f64::from(self.image.0), f64::from(self.image.1));
        let (x0, y0, x1, y1) = (
            (x0 - 0.5).ceil(),
            (y0 - 0.5).ceil(),
            (x1 - 0.5).ceil(),
            (y1 - 0.5).ceil(),
        );
        Rect::new(x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32)
    }

    /// Keeps the image in view: centered on an axis where it's smaller than the
    /// viewport, and otherwise no further past its edges than the margin.
    fn clamp(&mut self) {
        let span = |image: u32, view: i32, scroll: f64| {
            let image = f64::from(image);
            let view = view as f64 / self.zoom;
            let margin = self.margin / self.zoom;
            if image + 2.0 * margin <= view {
                (image - view) / 2.0
            } else {
                scroll.clamp(-margin, image - view + margin)
            }
        };
        self.scroll = (
            span(self.image.0, self.area.w, self.scroll.0),
            span(self.image.1, self.area.h, self.scroll.1),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> CanvasView {
        let mut v = CanvasView::new(6000, 4000);
        v.set_area(Rect::new(0, 0, 1920, 1080));
        v
    }

    #[test]
    fn opens_fitted_and_centered() {
        let mut v = view();
        v.open();
        assert!(v.zoom < 0.27 && v.zoom > 0.25, "{}", v.zoom);
        let r = v.image_rect();
        assert!((r.x + r.w / 2 - 960).abs() <= 1 && (r.y + r.h / 2 - 540).abs() <= 1);
        let mut small = CanvasView::new(800, 600);
        small.set_area(Rect::new(0, 0, 1920, 1080));
        small.open();
        assert_eq!(small.zoom, 1.0);
        assert_eq!(small.image_rect(), Rect::new(560, 240, 800, 600));
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let mut v = view();
        v.zoom = 1.0;
        v.scroll = (1000.0, 1000.0);
        let before = v.to_canvas(300.0, 200.0);
        v.zoom_at(4.0, 300.0, 200.0);
        let after = v.to_canvas(300.0, 200.0);
        assert!((before.0 - after.0).abs() < 1e-9 && (before.1 - after.1).abs() < 1e-9);
        assert_eq!(v.pixel_at(300.0, 200.0), Some((1300, 1200)));
    }

    #[test]
    fn zoom_steps() {
        let mut v = view();
        v.zoom = 1.0;
        assert_eq!(v.stepped_zoom(1), 1.5);
        assert_eq!(v.stepped_zoom(-1), 2.0 / 3.0);
        assert_eq!(v.stepped_zoom(3), 3.0);
        v.zoom = 0.7;
        assert_eq!(v.stepped_zoom(1), 1.0);
        assert_eq!(v.stepped_zoom(-1), 2.0 / 3.0);
        v.zoom = MAX_ZOOM;
        assert_eq!(v.stepped_zoom(1), MAX_ZOOM);
    }

    #[test]
    fn panning_stops_at_the_margin() {
        let mut v = view();
        v.zoom = 1.0;
        v.scroll = (0.0, 0.0);
        v.pan(1e6, 1e6);
        assert_eq!(v.scroll, (-32.0, -32.0));
        v.pan(-1e7, -1e7);
        assert_eq!(v.scroll, (6000.0 - 1920.0 + 32.0, 4000.0 - 1080.0 + 32.0));
    }

    #[test]
    fn resizing_keeps_the_center() {
        let mut v = view();
        v.zoom = 2.0;
        v.scroll = (1000.0, 1000.0);
        let c = v.to_canvas(960.0, 540.0);
        v.set_area(Rect::new(0, 0, 1000, 800));
        let c2 = v.to_canvas(500.0, 400.0);
        assert!((c.0 - c2.0).abs() < 1e-9 && (c.1 - c2.1).abs() < 1e-9);
    }
}
