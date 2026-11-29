//! The tool options bar under the window's top edge: the current tool's name and only its
//! options (size, hardness, opacity, antialiasing…), as sliders and toggles.

use fude_kit::access::{self, AccessTree};
use fude_kit::{Painter, Part};
use fude_platform::accesskit::{Action, ActionData, ActionRequest, NodeId, Role, Toggled};
use fude_render::Rect;

use crate::parts;

/// The bar's height, logical pixels.
pub const OPTIONS_BAR_HEIGHT: f32 = 38.0;

/// How a slider's track maps to its values.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Curve {
    Linear,
    /// Squared: finer control at the small end (brush sizes from 1 to 500).
    Squared,
}

/// One option the bar shows.
#[derive(Clone, Debug, PartialEq)]
pub enum OptionSpec {
    Slider {
        id: u16,
        label: &'static str,
        value: f32,
        min: f32,
        max: f32,
        curve: Curve,
        /// Shown after the value: "px", "%".
        unit: &'static str,
        /// Shown as value × this (opacity 0–1 shown as 0–100%).
        display_scale: f32,
    },
    Toggle {
        id: u16,
        label: &'static str,
        on: bool,
    },
    /// One of a few, as a row of buttons.
    Choice {
        id: u16,
        label: &'static str,
        choices: &'static [&'static str],
        selected: usize,
    },
}

impl OptionSpec {
    fn id(&self) -> u16 {
        match self {
            OptionSpec::Slider { id, .. }
            | OptionSpec::Toggle { id, .. }
            | OptionSpec::Choice { id, .. } => *id,
        }
    }

    fn label(&self) -> &'static str {
        match self {
            OptionSpec::Slider { label, .. }
            | OptionSpec::Toggle { label, .. }
            | OptionSpec::Choice { label, .. } => label,
        }
    }
}

/// What the bar did.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum OptionEvent {
    Set(u16, f32),
    Toggle(u16),
    Choose(u16, usize),
}

#[derive(Default)]
pub struct OptionsBar {
    area: Rect,
    specs: Vec<OptionSpec>,
    /// Per option: the whole control, and for a slider its track.
    rects: Vec<(Rect, Rect)>,
    /// Per choice option, its buttons.
    buttons: Vec<Vec<Rect>>,
    dragging: Option<usize>,
    hover: Option<usize>,
}

fn to_t(v: f32, min: f32, max: f32, curve: Curve) -> f32 {
    let t = ((v - min) / (max - min)).clamp(0.0, 1.0);
    match curve {
        Curve::Linear => t,
        Curve::Squared => t.sqrt(),
    }
}

fn from_t(t: f32, min: f32, max: f32, curve: Curve) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let t = match curve {
        Curve::Linear => t,
        Curve::Squared => t * t,
    };
    min + (max - min) * t
}

fn shown(value: f32, display_scale: f32, unit: &str) -> String {
    format!("{}{unit}", (value * display_scale).round())
}

impl OptionsBar {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.area.contains(x as i32, y as i32)
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging.is_some()
    }

    fn slider_value(&self, i: usize, x: f32) -> Option<OptionEvent> {
        let OptionSpec::Slider {
            id,
            min,
            max,
            curve,
            ..
        } = self.specs.get(i)?
        else {
            return None;
        };
        let track = self.rects[i].1;
        let t = (x - track.x as f32) / track.w.max(1) as f32;
        let v = from_t(t, *min, *max, *curve);
        Some(OptionEvent::Set(*id, v))
    }

    pub fn mouse_down(&mut self, x: f32, y: f32) -> Option<OptionEvent> {
        let i = self
            .rects
            .iter()
            .position(|(r, _)| r.contains(x as i32, y as i32))?;
        match &self.specs[i] {
            OptionSpec::Toggle { id, .. } => Some(OptionEvent::Toggle(*id)),
            OptionSpec::Slider { .. } => {
                self.dragging = Some(i);
                self.slider_value(i, x)
            }
            OptionSpec::Choice { id, .. } => self.buttons[i]
                .iter()
                .position(|r| r.contains(x as i32, y as i32))
                .map(|k| OptionEvent::Choose(*id, k)),
        }
    }

    /// Returns a new value while a slider is dragged, and whether the hover changed.
    pub fn mouse_move(&mut self, x: f32, y: f32) -> (Option<OptionEvent>, bool) {
        if let Some(i) = self.dragging {
            return (self.slider_value(i, x), false);
        }
        let hover = self
            .rects
            .iter()
            .position(|(r, _)| r.contains(x as i32, y as i32));
        let changed = hover != self.hover;
        self.hover = hover;
        (None, changed)
    }

    pub fn mouse_up(&mut self) {
        self.dragging = None;
    }

    /// The wheel over a slider nudges it a step (a twentieth of its track).
    pub fn scroll(&mut self, x: f32, y: f32, steps: f32) -> Option<OptionEvent> {
        let i = self
            .rects
            .iter()
            .position(|(r, _)| r.contains(x as i32, y as i32))?;
        let OptionSpec::Slider {
            id,
            value,
            min,
            max,
            curve,
            ..
        } = &self.specs[i]
        else {
            return None;
        };
        let t = to_t(*value, *min, *max, *curve) - steps / 20.0;
        Some(OptionEvent::Set(*id, from_t(t, *min, *max, *curve)))
    }

    /// Draws the bar: the tool's name, then its options.
    pub fn draw(&mut self, p: &mut Painter, area: Rect, tool: &str, specs: &[OptionSpec]) {
        let t = p.theme;
        self.area = area;
        if self.specs != specs {
            self.dragging = self.dragging.filter(|&i| {
                specs.get(i).map(OptionSpec::id) == self.specs.get(i).map(OptionSpec::id)
            });
            self.specs = specs.to_vec();
        }
        p.rect(area, t.chrome_bg);
        p.rect(
            Rect::new(area.x, area.bottom() - p.px(1.0), area.w, p.px(1.0)),
            t.border,
        );
        let style = p.style(13.0);
        let baseline = p.center_baseline(area.y, area.h, &style);
        let mut x = area.x as f32 + p.px(14.0) as f32;
        let w = p.text(tool, &style, x, baseline, t.chrome_text);
        x += w + p.px(24.0) as f32;
        self.rects.clear();
        self.buttons.clear();
        for (i, spec) in specs.iter().enumerate() {
            let mut buttons = Vec::new();
            let start = x;
            let label_w = p.text(spec.label(), &style, x, baseline, t.chrome_text_muted);
            x += label_w + p.px(8.0) as f32;
            let track = match spec {
                OptionSpec::Slider {
                    value,
                    min,
                    max,
                    curve,
                    unit,
                    display_scale,
                    ..
                } => {
                    let track_w = p.px(110.0);
                    let th = p.px(4.0);
                    let track = Rect::new(x as i32, area.y + (area.h - th) / 2, track_w, th);
                    p.rect(track, t.button_bg);
                    let fill = (to_t(*value, *min, *max, *curve) * track_w as f32).round() as i32;
                    p.rect(Rect::new(track.x, track.y, fill, th), t.accent);
                    let knob = p.px(12.0);
                    let knob_color = if self.hover == Some(i) || self.dragging == Some(i) {
                        t.text
                    } else {
                        t.chrome_text
                    };
                    p.rect(
                        Rect::new(
                            track.x + fill - knob / 2,
                            area.y + (area.h - knob) / 2,
                            knob,
                            knob,
                        ),
                        knob_color,
                    );
                    x += track_w as f32 + p.px(10.0) as f32;
                    let text = shown(*value, *display_scale, unit);
                    let vw = p.measure("0000px", &style);
                    p.text(&text, &style, x, baseline, t.chrome_text);
                    x += vw;
                    // A taller hit area than the track, for the mouse.
                    Rect::new(track.x - knob / 2, area.y, track_w + knob, area.h)
                }
                OptionSpec::Toggle { on, .. } => {
                    let s = p.px(14.0);
                    let r = Rect::new(x as i32, area.y + (area.h - s) / 2, s, s);
                    p.rect(r, if *on { t.accent } else { t.border });
                    if !*on {
                        let one = p.px(1.0).max(1);
                        p.rect(
                            Rect::new(r.x + one, r.y + one, r.w - 2 * one, r.h - 2 * one),
                            t.editor_bg,
                        );
                    } else {
                        let inset = p.px(4.0);
                        p.rect(
                            Rect::new(r.x + inset, r.y + inset, r.w - 2 * inset, r.h - 2 * inset),
                            t.accent_text,
                        );
                    }
                    x += s as f32;
                    r
                }
                OptionSpec::Choice {
                    choices, selected, ..
                } => {
                    let bh = p.px(24.0);
                    let y = area.y + (area.h - bh) / 2;
                    let small = p.style(12.0);
                    let start_x = x;
                    for (k, c) in choices.iter().enumerate() {
                        let bw = (p.measure(c, &small) + p.px(16.0) as f32).ceil() as i32;
                        let r = Rect::new(x as i32, y, bw, bh);
                        let on = k == *selected;
                        p.rect(r, if on { t.selection } else { t.button_bg });
                        if on {
                            p.rect(
                                Rect::new(r.x, r.bottom() - p.px(2.0), r.w, p.px(2.0)),
                                t.accent,
                            );
                        }
                        let bl = p.center_baseline(y, bh, &small);
                        p.text(
                            c,
                            &small,
                            (r.x + p.px(8.0)) as f32,
                            bl,
                            if on { t.text } else { t.chrome_text },
                        );
                        buttons.push(r);
                        x += bw as f32 + p.px(2.0) as f32;
                    }
                    Rect::new(start_x as i32, area.y, (x - start_x) as i32, area.h)
                }
            };
            self.buttons.push(buttons);
            let control = Rect::new(start as i32, area.y, (x - start).ceil() as i32, area.h);
            self.rects.push((control, track));
            x += p.px(22.0) as f32;
        }
    }

    /// Describes the bar: a toolbar of sliders and checkboxes.
    pub fn access(&self, tree: &mut AccessTree, tool: &str) -> NodeId {
        let mut children = Vec::new();
        for (i, (spec, (r, _))) in self.specs.iter().zip(&self.rects).enumerate() {
            let node = match spec {
                OptionSpec::Slider {
                    label,
                    value,
                    min,
                    max,
                    unit,
                    display_scale,
                    ..
                } => {
                    let mut n = access::labeled(Role::Slider, label, *r);
                    n.set_numeric_value(f64::from(*value * display_scale));
                    n.set_min_numeric_value(f64::from(*min * display_scale));
                    n.set_max_numeric_value(f64::from(*max * display_scale));
                    n.set_value(shown(*value, *display_scale, unit));
                    n.add_action(Action::Increment);
                    n.add_action(Action::Decrement);
                    n.add_action(Action::SetValue);
                    n
                }
                OptionSpec::Toggle { label, on, .. } => {
                    let mut n = access::clickable(Role::CheckBox, label, *r);
                    n.set_toggled(if *on { Toggled::True } else { Toggled::False });
                    n
                }
                OptionSpec::Choice {
                    label,
                    choices,
                    selected,
                    ..
                } => {
                    let mut n = access::labeled(Role::ComboBox, label, *r);
                    n.set_value(choices.get(*selected).copied().unwrap_or(""));
                    n.add_action(Action::Increment);
                    n.add_action(Action::Decrement);
                    n
                }
            };
            children.push(tree.push(Part::App(parts::OPTION, i), node));
        }
        let mut bar = access::labeled(Role::Toolbar, &format!("{tool} options"), self.area);
        bar.set_children(children);
        tree.push(Part::App(parts::OPTIONS_BAR, 0), bar)
    }

    pub fn access_action(&self, part: Part, request: &ActionRequest) -> Option<OptionEvent> {
        let Part::App(parts::OPTION, i) = part else {
            return None;
        };
        match (self.specs.get(i)?, request.action) {
            (OptionSpec::Toggle { id, .. }, Action::Click) => Some(OptionEvent::Toggle(*id)),
            (
                OptionSpec::Choice {
                    id,
                    choices,
                    selected,
                    ..
                },
                Action::Increment,
            ) => Some(OptionEvent::Choose(*id, (selected + 1) % choices.len())),
            (
                OptionSpec::Choice {
                    id,
                    choices,
                    selected,
                    ..
                },
                Action::Decrement,
            ) => Some(OptionEvent::Choose(
                *id,
                (selected + choices.len() - 1) % choices.len(),
            )),
            (
                OptionSpec::Slider {
                    id,
                    value,
                    min,
                    max,
                    curve,
                    display_scale,
                    ..
                },
                action,
            ) => {
                let t = to_t(*value, *min, *max, *curve);
                let v = match action {
                    Action::Increment => from_t(t + 0.05, *min, *max, *curve),
                    Action::Decrement => from_t(t - 0.05, *min, *max, *curve),
                    Action::SetValue => match &request.data {
                        Some(ActionData::NumericValue(v)) => {
                            (*v as f32 / display_scale).clamp(*min, *max)
                        }
                        _ => return None,
                    },
                    _ => return None,
                };
                Some(OptionEvent::Set(*id, v))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_round_trip() {
        for curve in [Curve::Linear, Curve::Squared] {
            for v in [1.0, 2.0, 10.0, 100.0, 500.0] {
                let t = to_t(v, 1.0, 500.0, curve);
                assert!((from_t(t, 1.0, 500.0, curve) - v).abs() < 1e-3);
            }
        }
        // Squared gives the small sizes more of the track.
        assert!(to_t(50.0, 1.0, 500.0, Curve::Squared) > 0.3);
    }
}
