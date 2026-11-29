//! Selecting: dragging a rectangle, an ellipse or a lasso, combining it with the
//! selection there is, and drawing the selection's outline.

use fude_kit::Painter;
use fude_platform::Modifiers;
use fude_render::{Color, Rect};
use sumi_image::{Combine, MaskGrid, Rect as ImageRect, Selection};
use sumi_ui::CanvasView;

use crate::tools::ToolKind;

/// How a new selection combines with the one there is: Ctrl adds, Alt subtracts, both
/// intersect (as in Paint.NET); otherwise the options bar's mode.
pub fn mode_for(modifiers: Modifiers, default: Combine) -> Combine {
    match (modifiers.primary(), modifiers.alt) {
        (true, true) => Combine::Intersect,
        (true, false) => Combine::Add,
        (false, true) => Combine::Subtract,
        _ => default,
    }
}

/// A selection being dragged out, in image coordinates.
pub struct SelectDrag {
    pub tool: ToolKind,
    pub start: (f32, f32),
    pub end: (f32, f32),
    /// The lasso's path.
    pub points: Vec<(f32, f32)>,
    pub mode: Combine,
}

impl SelectDrag {
    pub fn new(tool: ToolKind, at: (f32, f32), mode: Combine) -> SelectDrag {
        SelectDrag {
            tool,
            start: at,
            end: at,
            points: vec![at],
            mode,
        }
    }

    pub fn to(&mut self, at: (f32, f32)) {
        self.end = at;
        if self.tool == ToolKind::Lasso {
            let last = *self.points.last().expect("starts with a point");
            if (at.0 - last.0).abs() + (at.1 - last.1).abs() >= 1.0 {
                self.points.push(at);
            }
        }
    }

    /// The rectangle between the corners, on whole pixels.
    fn rect(&self) -> ImageRect {
        ImageRect::from_corners(
            self.start.0.round() as i32,
            self.start.1.round() as i32,
            self.end.0.round() as i32,
            self.end.1.round() as i32,
        )
    }

    /// Whether it's a click rather than a drag (nothing to select).
    pub fn is_click(&self) -> bool {
        match self.tool {
            ToolKind::Lasso => self.points.len() < 3,
            _ => self.rect().is_empty(),
        }
    }

    /// The shape dragged.
    pub fn shape(&self, width: u32, height: u32) -> Selection {
        match self.tool {
            ToolKind::EllipseSelect => Selection::ellipse(self.rect(), width, height),
            ToolKind::Lasso => Selection::polygon(&self.points, width, height),
            _ => Selection::rect(self.rect(), width, height),
        }
    }

    /// Its outline as a path in image coordinates, for the preview.
    pub fn path(&self) -> (Vec<(f32, f32)>, bool) {
        match self.tool {
            ToolKind::Lasso => (self.points.clone(), true),
            ToolKind::EllipseSelect => {
                let r = self.rect();
                let (cx, cy) = (r.x as f32 + r.w as f32 / 2.0, r.y as f32 + r.h as f32 / 2.0);
                let (rx, ry) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
                let n = 96;
                let pts = (0..n)
                    .map(|i| {
                        let a = i as f32 / n as f32 * std::f32::consts::TAU;
                        (cx + rx * a.cos(), cy + ry * a.sin())
                    })
                    .collect();
                (pts, true)
            }
            _ => {
                let r = self.rect();
                let (x0, y0, x1, y1) =
                    (r.x as f32, r.y as f32, r.right() as f32, r.bottom() as f32);
                (vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)], true)
            }
        }
    }

    /// The history entry's name.
    pub fn name(&self) -> &'static str {
        self.tool.name()
    }
}

/// Whether two selections are the same (by storage, not by looking at masks).
pub fn same(a: &Selection, b: &Selection) -> bool {
    match (a, b) {
        (Selection::None, Selection::None) => true,
        (Selection::Rect(x), Selection::Rect(y)) => x == y,
        (Selection::Mask(x), Selection::Mask(y)) => MaskGrid::ptr_eq(x, y),
        _ => false,
    }
}

/// The selection outline, traced once per selection.
#[derive(Default)]
pub struct Outline {
    selection: Option<Selection>,
    segments: Vec<(i32, i32, i32, i32)>,
}

impl Outline {
    pub fn segments(
        &mut self,
        selection: &Selection,
        width: u32,
        height: u32,
    ) -> &[(i32, i32, i32, i32)] {
        if !self.selection.as_ref().is_some_and(|s| same(s, selection)) {
            self.segments = selection.outline(width, height);
            self.selection = Some(selection.clone());
        }
        &self.segments
    }
}

const DARK: Color = Color::rgb(0x000000);
const LIGHT: Color = Color::rgb(0xFFFFFF);
/// Dashes of the outline: this many pixels dark, then as many light.
const DASH: i32 = 4;

/// Draws the selection's outline: dashes, dark and light, so it shows on any color.
/// Segments are on pixel boundaries in image coordinates, offset by (`dx`, `dy`) (a
/// selection being moved).
pub fn draw_outline(
    p: &mut Painter,
    view: &CanvasView,
    clip: Rect,
    segments: &[(i32, i32, i32, i32)],
    dx: i32,
    dy: i32,
) {
    let one = p.px(1.0).max(1);
    p.list.push_clip(clip);
    for &(x0, y0, x1, y1) in segments {
        let (sx0, sy0) = view.to_screen(f64::from(x0 + dx), f64::from(y0 + dy));
        let (sx1, sy1) = view.to_screen(f64::from(x1 + dx), f64::from(y1 + dy));
        let (sx0, sy0, sx1, sy1) = (
            sx0.round() as i32,
            sy0.round() as i32,
            sx1.round() as i32,
            sy1.round() as i32,
        );
        if y0 == y1 {
            // Horizontal: skip what's off the canvas.
            if sy0 < clip.y - 1 || sy0 > clip.bottom() || sx1 < clip.x || sx0 > clip.right() {
                continue;
            }
            let (a, b) = (sx0.max(clip.x - DASH), sx1.min(clip.right() + DASH));
            p.rect(Rect::new(a, sy0, b - a, one), LIGHT);
            let mut x = a - (a - sx0).rem_euclid(2 * DASH);
            while x < b {
                let s = x.max(a);
                p.rect(Rect::new(s, sy0, (x + DASH).min(b) - s, one), DARK);
                x += 2 * DASH;
            }
        } else {
            if sx0 < clip.x - 1 || sx0 > clip.right() || sy1 < clip.y || sy0 > clip.bottom() {
                continue;
            }
            let (a, b) = (sy0.max(clip.y - DASH), sy1.min(clip.bottom() + DASH));
            p.rect(Rect::new(sx0, a, one, b - a), LIGHT);
            let mut y = a - (a - sy0).rem_euclid(2 * DASH);
            while y < b {
                let s = y.max(a);
                p.rect(Rect::new(sx0, s, one, (y + DASH).min(b) - s), DARK);
                y += 2 * DASH;
            }
        }
    }
    p.list.pop_clip();
}

/// Draws a path (image coordinates) as dashes, one-pixel squares along each edge.
pub fn draw_path(
    p: &mut Painter,
    view: &CanvasView,
    clip: Rect,
    points: &[(f32, f32)],
    closed: bool,
) {
    let one = p.px(1.0).max(1);
    let n = points.len();
    if n < 2 {
        return;
    }
    p.list.push_clip(clip);
    let mut walked = 0.0f64;
    let edges = if closed { n } else { n - 1 };
    for i in 0..edges {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let (ax, ay) = view.to_screen(f64::from(a.0), f64::from(a.1));
        let (bx, by) = view.to_screen(f64::from(b.0), f64::from(b.1));
        let len = ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt();
        let steps = len.ceil().max(1.0) as i32;
        for k in 0..steps {
            let t = f64::from(k) / f64::from(steps);
            let (x, y) = (
                (ax + (bx - ax) * t).round() as i32,
                (ay + (by - ay) * t).round() as i32,
            );
            if !clip.contains(x, y) {
                continue;
            }
            let dark = ((walked + f64::from(k)) as i32 / DASH) % 2 == 0;
            p.rect(Rect::new(x, y, one, one), if dark { DARK } else { LIGHT });
        }
        walked += len;
    }
    p.list.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drags_make_shapes_and_clicks_make_nothing() {
        let mut d = SelectDrag::new(ToolKind::RectSelect, (10.2, 10.4), Combine::Replace);
        assert!(d.is_click());
        d.to((50.0, 30.0));
        assert!(!d.is_click());
        assert!(
            matches!(d.shape(100, 100), Selection::Rect(r) if r == ImageRect::new(10, 10, 40, 20))
        );
        let mut lasso = SelectDrag::new(ToolKind::Lasso, (10.0, 10.0), Combine::Replace);
        lasso.to((60.0, 10.0));
        lasso.to((60.0, 60.0));
        assert!(!lasso.is_click());
        assert_eq!(lasso.shape(100, 100).coverage(50, 15), 255);
        let ctrl = Modifiers {
            ctrl: !cfg!(target_os = "macos"),
            logo: cfg!(target_os = "macos"),
            ..Modifiers::default()
        };
        assert_eq!(mode_for(ctrl, Combine::Replace), Combine::Add);
    }
}
