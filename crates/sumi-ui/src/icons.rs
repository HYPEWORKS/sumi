//! Tool icons, drawn from a few strokes and shapes on a 20×20 grid into antialiased masks
//! at whatever size the scale factor needs, and cached. No icon files to ship.

use std::collections::HashMap;

use fude_kit::Painter;
use fude_render::{Color, Image, ImageFormat, ImageId};

/// The icons sumi draws.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Icon {
    Pencil,
    Brush,
    Eraser,
    Pan,
    Zoom,
    Swap,
    RectSelect,
    EllipseSelect,
    Lasso,
    MagicWand,
    Bucket,
    Picker,
    MovePixels,
    MoveSelection,
    Line,
    Arrow,
    Rectangle,
    RoundedRectangle,
    Ellipse,
    Text,
}

/// A part of an icon, in a 20×20 grid.
enum Shape {
    /// A line through points, `width` wide, with round ends and joins.
    Line(f32, &'static [(f32, f32)]),
    /// A filled polygon.
    Fill(&'static [(f32, f32)]),
    /// A circle's outline: center, radius, width.
    Ring((f32, f32), f32, f32),
}

fn shapes(icon: Icon) -> &'static [Shape] {
    use Shape::*;
    match icon {
        Icon::Pencil => &[
            Fill(&[
                (3.0, 17.0),
                (4.2, 12.6),
                (13.4, 3.4),
                (16.6, 6.6),
                (7.4, 15.8),
            ]),
            Line(1.4, &[(11.8, 5.0), (15.0, 8.2)]),
        ],
        Icon::Brush => &[
            Line(2.4, &[(9.0, 11.0), (16.5, 3.5)]),
            Fill(&[
                (3.0, 17.5),
                (3.6, 13.8),
                (5.6, 11.6),
                (8.4, 11.6),
                (8.4, 14.4),
                (6.2, 16.4),
            ]),
        ],
        Icon::Eraser => &[
            Fill(&[
                (2.5, 12.5),
                (10.0, 5.0),
                (16.5, 11.5),
                (11.5, 16.5),
                (6.5, 16.5),
            ]),
            Line(1.2, &[(7.0, 16.5), (17.5, 16.5)]),
        ],
        Icon::Pan => &[
            Line(1.6, &[(10.0, 2.5), (10.0, 17.5)]),
            Line(1.6, &[(2.5, 10.0), (17.5, 10.0)]),
            Fill(&[(10.0, 1.5), (12.8, 4.6), (7.2, 4.6)]),
            Fill(&[(10.0, 18.5), (7.2, 15.4), (12.8, 15.4)]),
            Fill(&[(1.5, 10.0), (4.6, 7.2), (4.6, 12.8)]),
            Fill(&[(18.5, 10.0), (15.4, 12.8), (15.4, 7.2)]),
        ],
        Icon::Zoom => &[
            Ring((8.5, 8.5), 5.2, 1.8),
            Line(2.6, &[(12.4, 12.4), (17.0, 17.0)]),
        ],
        Icon::RectSelect => &[
            Line(1.4, &[(3.0, 3.0), (6.0, 3.0)]),
            Line(1.4, &[(9.0, 3.0), (11.0, 3.0)]),
            Line(1.4, &[(14.0, 3.0), (17.0, 3.0), (17.0, 6.0)]),
            Line(1.4, &[(17.0, 9.0), (17.0, 11.0)]),
            Line(1.4, &[(17.0, 14.0), (17.0, 17.0), (14.0, 17.0)]),
            Line(1.4, &[(11.0, 17.0), (9.0, 17.0)]),
            Line(1.4, &[(6.0, 17.0), (3.0, 17.0), (3.0, 14.0)]),
            Line(1.4, &[(3.0, 11.0), (3.0, 9.0)]),
            Line(1.4, &[(3.0, 6.0), (3.0, 3.0)]),
        ],
        Icon::EllipseSelect => &[Ring((10.0, 10.0), 7.0, 1.5)],
        Icon::Lasso => &[
            Ring((11.0, 8.0), 6.0, 1.5),
            Line(1.4, &[(6.0, 12.0), (4.5, 15.5), (6.5, 18.0)]),
        ],
        Icon::MagicWand => &[
            Line(2.0, &[(3.5, 16.5), (12.0, 8.0)]),
            Fill(&[
                (15.0, 1.5),
                (16.0, 4.0),
                (18.5, 5.0),
                (16.0, 6.0),
                (15.0, 8.5),
                (14.0, 6.0),
                (11.5, 5.0),
                (14.0, 4.0),
            ]),
        ],
        Icon::Bucket => &[
            Fill(&[(3.0, 9.0), (9.0, 3.0), (15.0, 9.0), (9.0, 15.0)]),
            Line(1.2, &[(9.0, 3.0), (7.0, 1.5)]),
            Fill(&[
                (16.5, 11.0),
                (18.5, 15.0),
                (17.5, 17.0),
                (15.5, 17.0),
                (14.5, 15.0),
            ]),
        ],
        Icon::Picker => &[
            Line(1.8, &[(3.5, 16.5), (11.5, 8.5)]),
            Fill(&[(10.0, 7.0), (14.5, 2.5), (17.5, 5.5), (13.0, 10.0)]),
        ],
        Icon::MovePixels => &[
            Fill(&[(2.0, 2.0), (11.0, 2.0), (11.0, 11.0), (2.0, 11.0)]),
            Line(1.4, &[(10.0, 10.0), (17.0, 17.0)]),
            Fill(&[(18.5, 18.5), (12.5, 17.5), (17.5, 12.5)]),
        ],
        Icon::MoveSelection => &[
            Line(1.2, &[(2.0, 2.0), (5.0, 2.0)]),
            Line(1.2, &[(8.0, 2.0), (11.0, 2.0), (11.0, 5.0)]),
            Line(1.2, &[(11.0, 8.0), (11.0, 11.0), (8.0, 11.0)]),
            Line(1.2, &[(5.0, 11.0), (2.0, 11.0), (2.0, 8.0)]),
            Line(1.2, &[(2.0, 5.0), (2.0, 2.0)]),
            Line(1.4, &[(10.0, 10.0), (17.0, 17.0)]),
            Fill(&[(18.5, 18.5), (12.5, 17.5), (17.5, 12.5)]),
        ],
        Icon::Line => &[Line(1.8, &[(3.5, 16.5), (16.5, 3.5)])],
        Icon::Arrow => &[
            Line(1.8, &[(3.5, 16.5), (16.5, 3.5)]),
            Line(1.8, &[(9.5, 4.5), (16.5, 3.5), (15.5, 10.5)]),
        ],
        Icon::Rectangle => &[Line(
            1.6,
            &[
                (3.0, 4.0),
                (17.0, 4.0),
                (17.0, 16.0),
                (3.0, 16.0),
                (3.0, 4.0),
            ],
        )],
        Icon::RoundedRectangle => &[
            Line(1.6, &[(6.0, 4.0), (14.0, 4.0)]),
            Line(1.6, &[(17.0, 7.0), (17.0, 13.0)]),
            Line(1.6, &[(14.0, 16.0), (6.0, 16.0)]),
            Line(1.6, &[(3.0, 13.0), (3.0, 7.0)]),
            Line(1.6, &[(14.0, 4.0), (16.2, 4.8), (17.0, 7.0)]),
            Line(1.6, &[(17.0, 13.0), (16.2, 15.2), (14.0, 16.0)]),
            Line(1.6, &[(6.0, 16.0), (3.8, 15.2), (3.0, 13.0)]),
            Line(1.6, &[(3.0, 7.0), (3.8, 4.8), (6.0, 4.0)]),
        ],
        Icon::Ellipse => &[Ring((10.0, 10.0), 7.0, 1.6)],
        Icon::Text => &[Fill(&[
            (3.0, 3.0),
            (17.0, 3.0),
            (17.0, 6.0),
            (15.5, 6.0),
            (15.0, 5.0),
            (11.3, 5.0),
            (11.3, 15.5),
            (13.0, 16.0),
            (13.0, 17.5),
            (7.0, 17.5),
            (7.0, 16.0),
            (8.7, 15.5),
            (8.7, 5.0),
            (5.0, 5.0),
            (4.5, 6.0),
            (3.0, 6.0),
        ])],
        Icon::Swap => &[
            Line(1.4, &[(4.0, 8.0), (4.0, 4.0), (12.0, 4.0)]),
            Fill(&[(15.0, 4.0), (11.5, 1.5), (11.5, 6.5)]),
            Line(1.4, &[(16.0, 12.0), (16.0, 16.0), (8.0, 16.0)]),
            Fill(&[(5.0, 16.0), (8.5, 13.5), (8.5, 18.5)]),
        ],
    }
}

/// Distance from `p` to the segment `a`–`b`.
fn segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
}

fn inside(shape: &Shape, p: (f32, f32)) -> bool {
    match shape {
        Shape::Line(width, pts) => pts
            .windows(2)
            .any(|w| segment_distance(p, w[0], w[1]) <= width / 2.0),
        Shape::Fill(pts) => {
            // Even-odd crossings.
            let mut inside = false;
            let n = pts.len();
            for i in 0..n {
                let (a, b) = (pts[i], pts[(i + 1) % n]);
                if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0)
                {
                    inside = !inside;
                }
            }
            inside
        }
        Shape::Ring(c, r, width) => {
            let d = ((p.0 - c.0).powi(2) + (p.1 - c.1).powi(2)).sqrt();
            (d - r).abs() <= width / 2.0
        }
    }
}

/// An icon as an alpha mask `size` pixels square, from 4×4 samples per pixel.
fn rasterize(icon: Icon, size: u32) -> Image {
    let shapes = shapes(icon);
    let scale = 20.0 / size as f32;
    let mut data = vec![0u8; (size * size) as usize];
    for y in 0..size {
        for x in 0..size {
            let mut hits = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let p = (
                        (x as f32 + (sx as f32 + 0.5) / 4.0) * scale,
                        (y as f32 + (sy as f32 + 0.5) / 4.0) * scale,
                    );
                    hits += u32::from(shapes.iter().any(|s| inside(s, p)));
                }
            }
            data[(y * size + x) as usize] = (hits * 255 / 16) as u8;
        }
    }
    Image {
        width: size,
        height: size,
        format: ImageFormat::Alpha,
        data,
    }
}

/// Icons rasterized so far, by icon and size.
#[derive(Default)]
pub struct Icons {
    made: HashMap<(Icon, u32), ImageId>,
}

impl Icons {
    /// Draws `icon` `size` physical pixels square at (`x`, `y`) in `color`.
    pub fn draw(&mut self, p: &mut Painter, icon: Icon, x: i32, y: i32, size: u32, color: Color) {
        let id = *self
            .made
            .entry((icon, size))
            .or_insert_with(|| p.images.insert(rasterize(icon, size)));
        p.list.mask(id, x, y, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_ink_inside_its_box() {
        for icon in [
            Icon::Pencil,
            Icon::Brush,
            Icon::Eraser,
            Icon::Pan,
            Icon::Zoom,
            Icon::Swap,
            Icon::RectSelect,
            Icon::EllipseSelect,
            Icon::Lasso,
            Icon::MagicWand,
            Icon::Bucket,
            Icon::Picker,
            Icon::MovePixels,
            Icon::MoveSelection,
            Icon::Line,
            Icon::Arrow,
            Icon::Rectangle,
            Icon::RoundedRectangle,
            Icon::Ellipse,
            Icon::Text,
        ] {
            let img = rasterize(icon, 20);
            let ink: u32 = img.data.iter().map(|&a| u32::from(a)).sum();
            assert!(ink > 255 * 20, "{icon:?} is nearly empty");
            assert!(ink < 255 * 300, "{icon:?} is nearly full");
            // Antialiased: some partial coverage.
            assert!(img.data.iter().any(|&a| a > 0 && a < 255), "{icon:?}");
        }
    }
}
