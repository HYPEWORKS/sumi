//! The tools: what each is, its shortcut and icon, its settings, and the options bar it
//! shows. What they do with the pointer is in `paint.rs` (pencil, brush, eraser) and the
//! app (pan, zoom).

use sumi_brush::{StrokeMode, Tip};
use sumi_ui::{Curve, Icon, OptionEvent, OptionSpec};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolKind {
    Pencil,
    Brush,
    Eraser,
    Pan,
    Zoom,
}

impl ToolKind {
    /// In the toolbox's order.
    pub const ALL: [ToolKind; 5] = [
        ToolKind::Pencil,
        ToolKind::Brush,
        ToolKind::Eraser,
        ToolKind::Pan,
        ToolKind::Zoom,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ToolKind::Pencil => "Pencil",
            ToolKind::Brush => "Brush",
            ToolKind::Eraser => "Eraser",
            ToolKind::Pan => "Pan",
            ToolKind::Zoom => "Zoom",
        }
    }

    /// The single key that picks it.
    pub fn key(self) -> &'static str {
        match self {
            ToolKind::Pencil => "p",
            ToolKind::Brush => "b",
            ToolKind::Eraser => "e",
            ToolKind::Pan => "h",
            ToolKind::Zoom => "z",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            ToolKind::Pencil => Icon::Pencil,
            ToolKind::Brush => Icon::Brush,
            ToolKind::Eraser => Icon::Eraser,
            ToolKind::Pan => Icon::Pan,
            ToolKind::Zoom => Icon::Zoom,
        }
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

/// Every tool's settings, kept while switching between them.
#[derive(Clone, Debug)]
pub struct ToolSettings {
    pub brush: BrushSettings,
    pub eraser: BrushSettings,
    pub pencil_opacity: f32,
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
        }
    }
}

const SIZE: u16 = 0;
const HARDNESS: u16 = 1;
const OPACITY: u16 = 2;
const ANTIALIAS: u16 = 3;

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
            ToolKind::Pan | ToolKind::Zoom => return Vec::new(),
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
            ToolKind::Pan | ToolKind::Zoom => None,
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
