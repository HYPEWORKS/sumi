//! The tools: what each is, its shortcut and icon, its settings, and the options bar it
//! shows. What they do with the pointer is in `paint.rs` (pencil, brush, eraser) and the
//! app (selections, the magic wand, fill, the color picker, pan, zoom).

use sumi_brush::{FillMode, ShapeKind, StrokeMode, Tip};
use sumi_image::Combine;
use sumi_ops::fill::Reach;
use sumi_ui::{Curve, Icon, OptionEvent, OptionSpec};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolKind {
    RectSelect,
    MovePixels,
    MoveSelection,
    EllipseSelect,
    Lasso,
    MagicWand,
    Pencil,
    Brush,
    Eraser,
    Fill,
    ColorPicker,
    Text,
    Line,
    Arrow,
    Rectangle,
    RoundedRectangle,
    Ellipse,
    Pan,
    Zoom,
}

impl ToolKind {
    /// In the toolbox's order, two to a row.
    pub const ALL: [ToolKind; 19] = [
        ToolKind::RectSelect,
        ToolKind::MovePixels,
        ToolKind::EllipseSelect,
        ToolKind::MoveSelection,
        ToolKind::Lasso,
        ToolKind::MagicWand,
        ToolKind::Pencil,
        ToolKind::Brush,
        ToolKind::Eraser,
        ToolKind::Fill,
        ToolKind::ColorPicker,
        ToolKind::Text,
        ToolKind::Line,
        ToolKind::Arrow,
        ToolKind::Rectangle,
        ToolKind::RoundedRectangle,
        ToolKind::Ellipse,
        ToolKind::Pan,
        ToolKind::Zoom,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ToolKind::RectSelect => "Rectangle Select",
            ToolKind::MovePixels => "Move Selected Pixels",
            ToolKind::MoveSelection => "Move Selection",
            ToolKind::EllipseSelect => "Ellipse Select",
            ToolKind::Lasso => "Lasso Select",
            ToolKind::MagicWand => "Magic Wand",
            ToolKind::Pencil => "Pencil",
            ToolKind::Brush => "Brush",
            ToolKind::Eraser => "Eraser",
            ToolKind::Fill => "Fill",
            ToolKind::ColorPicker => "Color Picker",
            ToolKind::Text => "Text",
            ToolKind::Line => "Line",
            ToolKind::Arrow => "Arrow",
            ToolKind::Rectangle => "Rectangle",
            ToolKind::RoundedRectangle => "Rounded Rectangle",
            ToolKind::Ellipse => "Ellipse",
            ToolKind::Pan => "Pan",
            ToolKind::Zoom => "Zoom",
        }
    }

    /// The single key that picks it. S cycles through the three selection tools.
    pub fn key(self) -> &'static str {
        match self {
            ToolKind::RectSelect | ToolKind::EllipseSelect | ToolKind::Lasso => "s",
            ToolKind::MovePixels | ToolKind::MoveSelection => "v",
            ToolKind::MagicWand => "m",
            ToolKind::Pencil => "p",
            ToolKind::Brush => "b",
            ToolKind::Eraser => "e",
            ToolKind::Fill => "f",
            ToolKind::ColorPicker => "k",
            ToolKind::Text => "t",
            ToolKind::Line => "l",
            ToolKind::Arrow => "a",
            ToolKind::Rectangle | ToolKind::RoundedRectangle => "r",
            ToolKind::Ellipse => "o",
            ToolKind::Pan => "h",
            ToolKind::Zoom => "z",
        }
    }

    /// The tool a key picks, from the current one (pressing S again moves to the next
    /// selection tool).
    pub fn for_key(key: &str, current: ToolKind) -> Option<ToolKind> {
        if key == "v" {
            return Some(match current {
                ToolKind::MovePixels => ToolKind::MoveSelection,
                _ => ToolKind::MovePixels,
            });
        }
        if key == "r" {
            return Some(match current {
                ToolKind::Rectangle => ToolKind::RoundedRectangle,
                _ => ToolKind::Rectangle,
            });
        }
        if key == "s" {
            return Some(match current {
                ToolKind::RectSelect => ToolKind::EllipseSelect,
                ToolKind::EllipseSelect => ToolKind::Lasso,
                _ => ToolKind::RectSelect,
            });
        }
        ToolKind::ALL.iter().copied().find(|t| t.key() == key)
    }

    pub fn icon(self) -> Icon {
        match self {
            ToolKind::RectSelect => Icon::RectSelect,
            ToolKind::MovePixels => Icon::MovePixels,
            ToolKind::MoveSelection => Icon::MoveSelection,
            ToolKind::EllipseSelect => Icon::EllipseSelect,
            ToolKind::Lasso => Icon::Lasso,
            ToolKind::MagicWand => Icon::MagicWand,
            ToolKind::Pencil => Icon::Pencil,
            ToolKind::Brush => Icon::Brush,
            ToolKind::Eraser => Icon::Eraser,
            ToolKind::Fill => Icon::Bucket,
            ToolKind::ColorPicker => Icon::Picker,
            ToolKind::Text => Icon::Text,
            ToolKind::Line => Icon::Line,
            ToolKind::Arrow => Icon::Arrow,
            ToolKind::Rectangle => Icon::Rectangle,
            ToolKind::RoundedRectangle => Icon::RoundedRectangle,
            ToolKind::Ellipse => Icon::Ellipse,
            ToolKind::Pan => Icon::Pan,
            ToolKind::Zoom => Icon::Zoom,
        }
    }

    /// The shape it draws, if it's a shape tool.
    pub fn shape(self) -> Option<ShapeKind> {
        match self {
            ToolKind::Line => Some(ShapeKind::Line),
            ToolKind::Arrow => Some(ShapeKind::Arrow),
            ToolKind::Rectangle => Some(ShapeKind::Rectangle),
            ToolKind::RoundedRectangle => Some(ShapeKind::RoundedRectangle),
            ToolKind::Ellipse => Some(ShapeKind::Ellipse),
            _ => None,
        }
    }

    /// Whether it makes or changes the selection by dragging a shape.
    pub fn selects(self) -> bool {
        matches!(
            self,
            ToolKind::RectSelect | ToolKind::EllipseSelect | ToolKind::Lasso
        )
    }

    /// Whether it paints on the current layer.
    pub fn paints(self) -> bool {
        matches!(self, ToolKind::Pencil | ToolKind::Brush | ToolKind::Eraser)
    }
}

/// A round brush's settings.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct BrushSettings {
    /// Diameter, pixels.
    pub size: f32,
    /// 0 (soft) to 1 (hard).
    pub hardness: f32,
    /// 0 to 1.
    pub opacity: f32,
    pub antialias: bool,
}

/// Where a fill or the magic wand looks for similar colors.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sampling {
    Layer,
    Image,
}

/// The fill's and the magic wand's settings.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RegionSettings {
    /// 0 (only the same color) to 1 (everything).
    pub tolerance: f32,
    pub reach: Reach,
    pub sampling: Sampling,
}

/// Every tool's settings, kept while switching between them.
#[derive(Clone, Debug)]
pub struct ToolSettings {
    pub brush: BrushSettings,
    pub eraser: BrushSettings,
    pub pencil_opacity: f32,
    /// How a new selection combines with the one there is.
    pub select_mode: Combine,
    pub wand: RegionSettings,
    pub fill: RegionSettings,
    pub picker_sampling: Sampling,
    /// The color picker's square: 1, 3 or 5 pixels.
    pub picker_size: u32,
    /// Shapes: the outline's width, what's drawn, antialiasing.
    pub shape_width: f32,
    pub fill_mode: FillMode,
    pub shape_antialias: bool,
    /// Text: size in pixels, bold, antialiasing.
    pub text_size: f32,
    pub text_bold: bool,
    pub text_antialias: bool,
}

impl Default for ToolSettings {
    fn default() -> ToolSettings {
        ToolSettings {
            brush: BrushSettings {
                size: 12.0,
                hardness: 0.75,
                opacity: 1.0,
                antialias: true,
            },
            eraser: BrushSettings {
                size: 24.0,
                hardness: 0.75,
                opacity: 1.0,
                antialias: true,
            },
            pencil_opacity: 1.0,
            select_mode: Combine::Replace,
            wand: RegionSettings {
                tolerance: 0.25,
                reach: Reach::Contiguous,
                sampling: Sampling::Layer,
            },
            fill: RegionSettings {
                tolerance: 0.25,
                reach: Reach::Contiguous,
                sampling: Sampling::Layer,
            },
            picker_sampling: Sampling::Layer,
            picker_size: 1,
            shape_width: 3.0,
            fill_mode: FillMode::Outline,
            shape_antialias: true,
            text_size: 32.0,
            text_bold: false,
            text_antialias: true,
        }
    }
}

const SIZE: u16 = 0;
const HARDNESS: u16 = 1;
const OPACITY: u16 = 2;
const ANTIALIAS: u16 = 3;
const MODE: u16 = 4;
const TOLERANCE: u16 = 5;
const REACH: u16 = 6;
const SAMPLING: u16 = 7;
const SAMPLE_SIZE: u16 = 8;
const WIDTH: u16 = 9;
const FILL: u16 = 10;
const BOLD: u16 = 11;
const TEXT_SIZE: u16 = 12;
const FILL_NAMES: &[&str] = &["Outline", "Fill", "Both"];
const FILL_MODES: [FillMode; 3] = [FillMode::Outline, FillMode::Fill, FillMode::Both];

const MODES: [Combine; 4] = [
    Combine::Replace,
    Combine::Add,
    Combine::Subtract,
    Combine::Intersect,
];
const MODE_NAMES: &[&str] = &["Replace", "Add", "Subtract", "Intersect"];
const SAMPLING_NAMES: &[&str] = &["Layer", "Image"];
const REACH_NAMES: &[&str] = &["Contiguous", "Global"];
const SIZES: [u32; 3] = [1, 3, 5];
const SIZE_NAMES: &[&str] = &["1 px", "3 × 3", "5 × 5"];

fn mode_choice(mode: Combine) -> OptionSpec {
    OptionSpec::Choice {
        id: MODE,
        label: "Mode",
        choices: MODE_NAMES,
        selected: MODES.iter().position(|&m| m == mode).unwrap_or(0),
    }
}

fn region_options(r: &RegionSettings) -> Vec<OptionSpec> {
    vec![
        OptionSpec::Slider {
            id: TOLERANCE,
            label: "Tolerance",
            value: r.tolerance,
            min: 0.0,
            max: 1.0,
            curve: Curve::Linear,
            unit: "%",
            display_scale: 100.0,
        },
        OptionSpec::Choice {
            id: REACH,
            label: "Flood",
            choices: REACH_NAMES,
            selected: usize::from(r.reach == Reach::Global),
        },
        OptionSpec::Choice {
            id: SAMPLING,
            label: "Sample",
            choices: SAMPLING_NAMES,
            selected: usize::from(r.sampling == Sampling::Image),
        },
    ]
}

fn apply_region(r: &mut RegionSettings, event: OptionEvent) {
    match event {
        OptionEvent::Set(TOLERANCE, v) => r.tolerance = v.clamp(0.0, 1.0),
        OptionEvent::Choose(REACH, k) => {
            r.reach = if k == 1 {
                Reach::Global
            } else {
                Reach::Contiguous
            }
        }
        OptionEvent::Choose(SAMPLING, k) => {
            r.sampling = if k == 1 {
                Sampling::Image
            } else {
                Sampling::Layer
            }
        }
        _ => {}
    }
}

/// Spacing between dabs: 15% of the diameter (ARCHITECTURE.md, "The brush engine").
pub const SPACING: f32 = 0.15;

impl ToolSettings {
    fn brush_mut(&mut self, tool: ToolKind) -> Option<&mut BrushSettings> {
        match tool {
            ToolKind::Brush => Some(&mut self.brush),
            ToolKind::Eraser => Some(&mut self.eraser),
            _ => None,
        }
    }

    /// The options bar for `tool`.
    pub fn options(&self, tool: ToolKind) -> Vec<OptionSpec> {
        let brush = match tool {
            ToolKind::RectSelect | ToolKind::EllipseSelect | ToolKind::Lasso => {
                return vec![mode_choice(self.select_mode)];
            }
            ToolKind::MagicWand => {
                let mut v = vec![mode_choice(self.select_mode)];
                v.extend(region_options(&self.wand));
                return v;
            }
            ToolKind::Fill => return region_options(&self.fill),
            _ if let Some(shape) = tool.shape() => {
                let mut v = vec![OptionSpec::Slider {
                    id: WIDTH,
                    label: "Width",
                    value: self.shape_width,
                    min: 1.0,
                    max: 100.0,
                    curve: Curve::Squared,
                    unit: "px",
                    display_scale: 1.0,
                }];
                if !shape.is_open() {
                    v.push(OptionSpec::Choice {
                        id: FILL,
                        label: "Draw",
                        choices: FILL_NAMES,
                        selected: FILL_MODES
                            .iter()
                            .position(|&m| m == self.fill_mode)
                            .unwrap_or(0),
                    });
                }
                v.push(OptionSpec::Toggle {
                    id: ANTIALIAS,
                    label: "Antialiasing",
                    on: self.shape_antialias,
                });
                return v;
            }
            ToolKind::Text => {
                return vec![
                    OptionSpec::Slider {
                        id: TEXT_SIZE,
                        label: "Size",
                        value: self.text_size,
                        min: 6.0,
                        max: 300.0,
                        curve: Curve::Squared,
                        unit: "px",
                        display_scale: 1.0,
                    },
                    OptionSpec::Toggle {
                        id: BOLD,
                        label: "Bold",
                        on: self.text_bold,
                    },
                    OptionSpec::Toggle {
                        id: ANTIALIAS,
                        label: "Antialiasing",
                        on: self.text_antialias,
                    },
                ];
            }
            ToolKind::ColorPicker => {
                return vec![
                    OptionSpec::Choice {
                        id: SAMPLING,
                        label: "Sample",
                        choices: SAMPLING_NAMES,
                        selected: usize::from(self.picker_sampling == Sampling::Image),
                    },
                    OptionSpec::Choice {
                        id: SAMPLE_SIZE,
                        label: "Size",
                        choices: SIZE_NAMES,
                        selected: SIZES
                            .iter()
                            .position(|&s| s == self.picker_size)
                            .unwrap_or(0),
                    },
                ];
            }
            ToolKind::Brush => self.brush,
            ToolKind::Eraser => self.eraser,
            ToolKind::Pencil => {
                return vec![OptionSpec::Slider {
                    id: OPACITY,
                    label: "Opacity",
                    value: self.pencil_opacity,
                    min: 0.0,
                    max: 1.0,
                    curve: Curve::Linear,
                    unit: "%",
                    display_scale: 100.0,
                }];
            }
            _ => return Vec::new(),
        };
        vec![
            OptionSpec::Slider {
                id: SIZE,
                label: "Size",
                value: brush.size,
                min: 1.0,
                max: 500.0,
                curve: Curve::Squared,
                unit: "px",
                display_scale: 1.0,
            },
            OptionSpec::Slider {
                id: HARDNESS,
                label: "Hardness",
                value: brush.hardness,
                min: 0.0,
                max: 1.0,
                curve: Curve::Linear,
                unit: "%",
                display_scale: 100.0,
            },
            OptionSpec::Slider {
                id: OPACITY,
                label: "Opacity",
                value: brush.opacity,
                min: 0.0,
                max: 1.0,
                curve: Curve::Linear,
                unit: "%",
                display_scale: 100.0,
            },
            OptionSpec::Toggle {
                id: ANTIALIAS,
                label: "Antialiasing",
                on: brush.antialias,
            },
        ]
    }

    /// Applies what the options bar did.
    pub fn apply(&mut self, tool: ToolKind, event: OptionEvent) {
        if let OptionEvent::Choose(MODE, k) = event {
            self.select_mode = MODES.get(k).copied().unwrap_or(Combine::Replace);
            return;
        }
        match tool {
            ToolKind::MagicWand => return apply_region(&mut self.wand, event),
            ToolKind::Fill => return apply_region(&mut self.fill, event),
            _ if tool.shape().is_some() => {
                match event {
                    OptionEvent::Set(WIDTH, v) => self.shape_width = v.round().clamp(1.0, 100.0),
                    OptionEvent::Choose(FILL, k) => {
                        self.fill_mode = FILL_MODES.get(k).copied().unwrap_or(FillMode::Outline)
                    }
                    OptionEvent::Toggle(ANTIALIAS) => self.shape_antialias = !self.shape_antialias,
                    _ => {}
                }
                return;
            }
            ToolKind::Text => {
                match event {
                    OptionEvent::Set(TEXT_SIZE, v) => self.text_size = v.round().clamp(6.0, 300.0),
                    OptionEvent::Toggle(BOLD) => self.text_bold = !self.text_bold,
                    OptionEvent::Toggle(ANTIALIAS) => self.text_antialias = !self.text_antialias,
                    _ => {}
                }
                return;
            }
            ToolKind::ColorPicker => {
                match event {
                    OptionEvent::Choose(SAMPLING, k) => {
                        self.picker_sampling = if k == 1 {
                            Sampling::Image
                        } else {
                            Sampling::Layer
                        };
                    }
                    OptionEvent::Choose(SAMPLE_SIZE, k) => {
                        self.picker_size = SIZES.get(k).copied().unwrap_or(1)
                    }
                    _ => {}
                }
                return;
            }
            _ => {}
        }
        if tool == ToolKind::Pencil {
            if let OptionEvent::Set(OPACITY, v) = event {
                self.pencil_opacity = v.clamp(0.0, 1.0);
            }
            return;
        }
        let Some(b) = self.brush_mut(tool) else {
            return;
        };
        match event {
            OptionEvent::Set(SIZE, v) => b.size = v.round().clamp(1.0, 500.0),
            OptionEvent::Set(HARDNESS, v) => b.hardness = v.clamp(0.0, 1.0),
            OptionEvent::Set(OPACITY, v) => b.opacity = v.clamp(0.0, 1.0),
            OptionEvent::Toggle(ANTIALIAS) => b.antialias = !b.antialias,
            _ => {}
        }
    }

    /// `[` and `]`: the brush a step smaller or larger (10%, at least a pixel).
    pub fn resize(&mut self, tool: ToolKind, larger: bool) -> bool {
        let Some(b) = self.brush_mut(tool) else {
            return false;
        };
        let step = (b.size * 0.1).max(1.0);
        b.size = if larger { b.size + step } else { b.size - step }
            .round()
            .clamp(1.0, 500.0);
        true
    }

    /// The tip, opacity and mode a stroke of `tool` paints with.
    pub fn stroke(&self, tool: ToolKind) -> Option<(Tip, u8, StrokeMode)> {
        let round = |b: &BrushSettings| Tip::Round {
            size: b.size,
            hardness: b.hardness,
            antialias: b.antialias,
            spacing: SPACING,
        };
        let opacity = |o: f32| (o * 255.0).round() as u8;
        match tool {
            ToolKind::Pencil => {
                Some((Tip::Pencil, opacity(self.pencil_opacity), StrokeMode::Paint))
            }
            ToolKind::Brush => Some((
                round(&self.brush),
                opacity(self.brush.opacity),
                StrokeMode::Paint,
            )),
            ToolKind::Eraser => Some((
                round(&self.eraser),
                opacity(self.eraser.opacity),
                StrokeMode::Erase,
            )),
            _ => None,
        }
    }

    /// The diameter of the brush outline drawn at the pointer.
    pub fn cursor_size(&self, tool: ToolKind) -> Option<f32> {
        match tool {
            ToolKind::Brush => Some(self.brush.size),
            ToolKind::Eraser => Some(self.eraser.size),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_apply_to_their_tool() {
        let mut s = ToolSettings::default();
        s.apply(ToolKind::Brush, OptionEvent::Set(SIZE, 40.4));
        s.apply(ToolKind::Eraser, OptionEvent::Toggle(ANTIALIAS));
        assert_eq!(s.brush.size, 40.0);
        assert!(s.brush.antialias && !s.eraser.antialias);
        assert!(s.resize(ToolKind::Brush, true));
        assert_eq!(s.brush.size, 44.0);
        assert!(!s.resize(ToolKind::Pan, true));
        assert_eq!(s.options(ToolKind::Pan), vec![]);
        assert!(matches!(
            s.stroke(ToolKind::Eraser),
            Some((_, 255, StrokeMode::Erase))
        ));
    }
}
