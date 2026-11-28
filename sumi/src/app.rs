//! The application: the open image, the tools, the window's parts, input, drawing.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fude_kit::{
    AccessTree, Painter, Part, Prompt, PromptInput, STATUS_BAR_HEIGHT, SUMI, StatusBarRects,
    StatusMessage, Theme, WASHI, status_bar, status_bar_access,
};
use fude_platform::accesskit::{ActionRequest, Node, Role, TreeUpdate};
use fude_platform::{
    Canvas, Ctx, CursorShape, Event, FileDialog, Key, KeyInput, MouseButton, OsTheme, ScrollUnit,
};
use fude_render::{Color, Image as Bitmap, ImageFormat, ImageId, Rect, rasterize};
use sumi_codec::{EncodeOptions, Format};
use sumi_image::{Px, Rect as ImageRect};
use sumi_ui::{
    CanvasImage, CanvasPresenter, CanvasStyle, CanvasView, ColorDialog, ColorEvent, CpuPresenter,
    Icons, OPTIONS_BAR_HEIGHT, OptionsBar, PALETTE, TOOLBOX_WIDTH, ToolButton, Toolbox,
    ToolboxEvent, ToolboxState, Which, parts,
};

use crate::files::{Done, Files, Image, file_name};
use crate::paint::Painting;
use crate::tools::{ToolKind, ToolSettings};

/// Lines of the mouse wheel to logical pixels, when it pans.
const WHEEL_LINE: f64 = 48.0;
/// How long a status bar message stays.
const MESSAGE_FOR: Duration = Duration::from_secs(6);

/// How long the last frame's parts took.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameTiming {
    /// Sampling the canvas.
    pub canvas: Duration,
    /// Drawing and rasterizing the UI over it.
    pub chrome: Duration,
}

/// What changed on screen since the last frame, and in the frames before it, so a buffer
/// that holds an older frame can be brought up to date by redrawing only that.
#[derive(Default)]
struct Damage {
    /// `None`: everything.
    pending: Option<Vec<Rect>>,
    /// The last frames' damage, the most recent first.
    past: VecDeque<Option<Vec<Rect>>>,
}

impl Damage {
    fn add(&mut self, r: Rect) {
        if let Some(v) = &mut self.pending
            && !r.is_empty()
        {
            v.push(r);
        }
    }

    fn all(&mut self) {
        self.pending = None;
    }

    fn any(&self) -> bool {
        self.pending.as_ref().is_none_or(|v| !v.is_empty())
    }

    /// What to redraw for a buffer holding the frame `age` frames ago (0: unknown), as
    /// rectangles (`None`: everything); this frame's damage is then recorded as drawn.
    fn frame(&mut self, age: u8) -> Option<Vec<Rect>> {
        let current = self.pending.replace(Vec::new());
        let mut result = if age == 0 || self.past.len() + 1 < age as usize {
            None
        } else {
            let mut acc = current.clone();
            for past in self.past.iter().take(age as usize - 1) {
                match (&mut acc, past) {
                    (Some(a), Some(p)) => a.extend(p.iter().copied()),
                    _ => acc = None,
                }
            }
            acc
        };
        self.past.push_front(current);
        self.past.truncate(3);
        // Many small rectangles cost more than their bounds.
        if let Some(v) = &mut result
            && v.len() > 24
        {
            let union = v.iter().skip(1).fold(v[0], |a, &b| union(a, b));
            *v = vec![union];
        }
        result
    }
}

fn union(a: Rect, b: Rect) -> Rect {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
    let (x1, y1) = (a.right().max(b.right()), a.bottom().max(b.bottom()));
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// The window's parts, physical pixels.
#[derive(Clone, Copy, Debug, Default)]
struct Areas {
    options: Rect,
    toolbox: Rect,
    canvas: Rect,
    status: Rect,
}

/// What a prompt is asking about.
enum Ask {
    /// "Save changes?" before doing something that would lose them.
    SaveChanges(Then),
    /// Saving to a format that flattens layers or drops transparency.
    Lossy { path: PathBuf, format: Format },
}

/// What to do once unsaved changes are dealt with.
#[derive(Clone, Debug)]
enum Then {
    Quit,
    Open(PathBuf),
    New,
}

pub struct Sumi {
    pub image: Image,
    pub view: CanvasView,
    pub presenter: CpuPresenter,
    pub painter: Painter,
    icons: Icons,
    toolbox: Toolbox,
    options_bar: OptionsBar,
    status: StatusBarRects,
    pub tool: ToolKind,
    pub settings: ToolSettings,
    pub primary: Px,
    pub secondary: Px,
    painting: Option<Painting>,
    /// Where the last stroke ended: Shift+click draws a line from it.
    last_point: Option<(f32, f32)>,
    color_dialog: Option<ColorDialog>,
    prompt: Option<(Prompt, Ask)>,
    message: Option<(StatusMessage, Instant)>,
    pub files: Files,
    /// What to do after the save in progress succeeds.
    then_after_save: Option<Then>,
    /// The window, physical pixels.
    size: (u32, u32),
    scale: f32,
    areas: Areas,
    pointer: Option<(f32, f32)>,
    /// Panning: where the pointer was at the last move.
    panning: Option<(f32, f32)>,
    /// Space is held: dragging pans.
    space: bool,
    damage: Damage,
    title: String,
    pub timing: FrameTiming,
    /// The view hasn't been placed yet: the image opens fitted at the first layout.
    unplaced: bool,
    /// The brush outline: its images (dark, light) and diameter, and where it was drawn.
    ring: Option<(ImageId, ImageId, i32)>,
    ring_at: Option<Rect>,
}

impl Sumi {
    pub fn new(image: Image) -> Sumi {
        let view = CanvasView::new(image.doc().width(), image.doc().height());
        let mut app = Sumi {
            image,
            view,
            presenter: CpuPresenter::new(CanvasStyle::default()),
            painter: Painter::new(&SUMI),
            icons: Icons::default(),
            toolbox: Toolbox::default(),
            options_bar: OptionsBar::default(),
            status: StatusBarRects::default(),
            tool: ToolKind::Brush,
            settings: ToolSettings::default(),
            primary: Px::BLACK,
            secondary: Px::WHITE,
            painting: None,
            last_point: None,
            color_dialog: None,
            prompt: None,
            message: None,
            files: Files::default(),
            then_after_save: None,
            size: (0, 0),
            scale: 1.0,
            areas: Areas::default(),
            pointer: None,
            panning: None,
            space: false,
            damage: Damage::default(),
            title: String::new(),
            timing: FrameTiming::default(),
            unplaced: true,
            ring: None,
            ring_at: None,
        };
        app.title = app.window_title();
        app
    }

    /// The size of the last frame drawn, physical pixels.
    pub fn frame_size(&self) -> (u32, u32) {
        self.size
    }

    pub fn window_title(&self) -> String {
        let star = if self.image.modified() { "*" } else { "" };
        format!("{}{star} — sumi", self.image.name)
    }

    pub fn set_theme(&mut self, theme: &'static Theme) {
        self.painter.theme = theme;
        self.damage.all();
    }

    fn say(&mut self, text: impl Into<String>, error: bool) {
        self.message = Some((
            StatusMessage {
                text: text.into(),
                error,
            },
            Instant::now(),
        ));
        self.damage.add(self.areas.status);
    }

    /// Lays the window out at `width` × `height` physical pixels.
    pub fn layout(&mut self, width: u32, height: u32, scale: f32) {
        self.size = (width, height);
        self.scale = scale;
        let px = |l: f32| (l * scale).round() as i32;
        let (w, h) = (width as i32, height as i32);
        let options = Rect::new(0, 0, w, px(OPTIONS_BAR_HEIGHT).min(h));
        let status_h = px(STATUS_BAR_HEIGHT);
        let status = Rect::new(0, (h - status_h).max(options.bottom()), w, status_h);
        let toolbox = Rect::new(
            0,
            options.bottom(),
            px(TOOLBOX_WIDTH).min(w),
            (status.y - options.bottom()).max(0),
        );
        let canvas = Rect::new(
            toolbox.right(),
            options.bottom(),
            (w - toolbox.right()).max(1),
            (status.y - options.bottom()).max(1),
        );
        self.areas = Areas {
            options,
            toolbox,
            canvas,
            status,
        };
        self.view.margin = 32.0 * f64::from(scale);
        self.view.set_area(canvas);
        if self.unplaced && !canvas.is_empty() {
            self.view.open();
            self.unplaced = false;
        }
        self.damage.all();
    }

    fn center(&self) -> (f64, f64) {
        let a = self.view.area;
        (a.x as f64 + a.w as f64 / 2.0, a.y as f64 + a.h as f64 / 2.0)
    }

    fn over_canvas(&self, x: f32, y: f32) -> bool {
        self.areas.canvas.contains(x as i32, y as i32)
    }

    /// Zooms to `zoom` around the pointer if it's over the canvas, or the center.
    fn zoom_to(&mut self, zoom: f64) {
        let (x, y) = match self.pointer {
            Some((x, y)) if self.over_canvas(x, y) => (f64::from(x), f64::from(y)),
            _ => self.center(),
        };
        self.view.zoom_at(zoom, x, y);
        self.view_changed();
    }

    /// The view moved: the whole canvas, and the zoom in the status bar.
    fn view_changed(&mut self) {
        self.damage.add(self.areas.canvas);
        self.damage.add(self.areas.status);
    }

    /// Image rectangles that changed, as screen damage.
    pub(crate) fn damage_image(&mut self, rects: &[ImageRect]) {
        for r in rects {
            let (x0, y0) = self.view.to_screen(f64::from(r.x), f64::from(r.y));
            let (x1, y1) = self
                .view
                .to_screen(f64::from(r.right()), f64::from(r.bottom()));
            let s = Rect::new(
                x0.floor() as i32 - 1,
                y0.floor() as i32 - 1,
                (x1 - x0).ceil() as i32 + 3,
                (y1 - y0).ceil() as i32 + 3,
            );
            self.damage.add(s.intersect(self.areas.canvas));
        }
    }

    /// The image point under a screen point, as a brush sees it (continuous).
    pub(crate) fn image_point(&self, x: f32, y: f32) -> (f32, f32) {
        let (u, v) = self.view.to_canvas(f64::from(x), f64::from(y));
        (u as f32, v as f32)
    }

    pub fn event(&mut self, ctx: &mut Ctx<'_>, event: Event) {
        if self.files.waker.is_none() {
            self.files.waker = Some(ctx.waker());
        }
        let now = Instant::now();
        match event {
            Event::CloseRequested => self.quit(ctx),
            Event::Resized { .. } | Event::ScaleChanged(_) => self.damage.all(),
            Event::ThemeChanged(theme) => self.set_theme(match theme {
                OsTheme::Dark => &SUMI,
                OsTheme::Light => &WASHI,
            }),
            Event::Focused(false) => self.space = false,
            Event::Key(key) => self.key(ctx, &key, now),
            Event::Ime(ime) => {
                if let Some(d) = &mut self.color_dialog {
                    d.ime(ime, now);
                    self.damage.all();
                }
            }
            Event::Scroll {
                dx,
                dy,
                unit,
                modifiers,
            } => {
                let (x, y) = self.pointer.unwrap_or((0.0, 0.0));
                if self.options_bar.contains(x, y) {
                    let steps = if unit == ScrollUnit::Lines {
                        dy
                    } else {
                        dy / 40.0
                    };
                    if let Some(e) = self.options_bar.scroll(x, y, steps) {
                        self.settings.apply(self.tool, e);
                        self.damage.add(self.areas.options);
                        self.move_ring();
                    }
                } else if self.prompt.is_none() && self.color_dialog.is_none() {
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
                        self.view_changed();
                    }
                    self.move_ring();
                }
            }
            Event::Pinch { x, y, delta } => {
                let zoom = self.view.zoom * (1.0 + f64::from(delta));
                self.view.zoom_at(zoom, f64::from(x), f64::from(y));
                self.view_changed();
            }
            e @ Event::MouseDown { .. } => self.mouse_down(ctx, e, now),
            Event::MouseMove { x, y, .. } => self.mouse_move(ctx, x, y),
            Event::MouseUp { button, .. } => self.mouse_up(ctx, button),
            Event::MouseLeave => {
                if self.pointer.take().is_some() && self.panning.is_none() {
                    self.damage.add(self.areas.status);
                    self.move_ring();
                }
            }
            Event::DroppedFile(path) => self.open_path(path),
            Event::Wake => self.collect(ctx),
            Event::Timer => {
                if self
                    .message
                    .as_ref()
                    .is_some_and(|(_, at)| at.elapsed() >= MESSAGE_FOR)
                {
                    self.message = None;
                    self.damage.add(self.areas.status);
                }
                if self.color_dialog.is_some() {
                    self.damage.all();
                }
            }
            Event::Access(request) => self.access_action(ctx, &request, now),
            _ => {}
        }
        self.after_event(ctx, now);
    }

    /// After each event: the title, the timer, and a frame if anything changed.
    fn after_event(&mut self, ctx: &mut Ctx<'_>, now: Instant) {
        let title = self.window_title();
        if title != self.title {
            ctx.set_title(&title);
            self.title = title;
        }
        let message = self.message.as_ref().map(|(_, at)| *at + MESSAGE_FOR);
        let caret = self
            .color_dialog
            .as_ref()
            .map(|_| now + Duration::from_millis(530));
        ctx.set_timer([message, caret].into_iter().flatten().min());
        if self.damage.any() {
            ctx.request_redraw();
        }
    }

    fn mouse_down(&mut self, ctx: &mut Ctx<'_>, event: Event, now: Instant) {
        let Event::MouseDown {
            x,
            y,
            button,
            clicks,
            modifiers,
        } = event
        else {
            return;
        };
        if let Some((prompt, _)) = &mut self.prompt {
            if let Some(i) = prompt.mouse_down(x, y) {
                self.prompt_chose(ctx, i);
            }
            self.damage.all();
            return;
        }
        if let Some(d) = &mut self.color_dialog {
            let e = d.mouse_down(&mut self.painter, x, y, clicks, modifiers, now);
            self.color_event(e);
            return;
        }
        if self.options_bar.contains(x, y) {
            if let Some(e) = self.options_bar.mouse_down(x, y) {
                self.settings.apply(self.tool, e);
                self.damage.add(self.areas.options);
            }
            return;
        }
        if self.toolbox.contains(x, y) {
            if let Some(e) = self.toolbox.mouse_down(x, y, button) {
                self.toolbox_event(e, now);
            }
            return;
        }
        if !self.over_canvas(x, y) || self.painting.is_some() {
            return;
        }
        let pans = button == MouseButton::Middle
            || (button == MouseButton::Left && (self.space || self.tool == ToolKind::Pan));
        if pans {
            self.panning = Some((x, y));
            ctx.set_cursor(CursorShape::Grabbing);
            return;
        }
        match self.tool {
            ToolKind::Zoom => {
                let out = button == MouseButton::Right || modifiers.alt;
                let zoom = self.view.stepped_zoom(if out { -1 } else { 1 });
                self.view.zoom_at(zoom, f64::from(x), f64::from(y));
                self.view_changed();
            }
            tool if tool.paints() && matches!(button, MouseButton::Left | MouseButton::Right) => {
                let color = if button == MouseButton::Left {
                    self.primary
                } else {
                    self.secondary
                };
                let at = self.image_point(x, y);
                let from = if modifiers.shift {
                    self.last_point
                } else {
                    None
                };
                match Painting::begin(&mut self.image, tool, &self.settings, color, at, from) {
                    Ok((p, changed)) => {
                        self.damage_image(&changed);
                        self.painting = Some(p);
                    }
                    Err(why) => self.say(why, true),
                }
            }
            _ => {}
        }
    }

    fn mouse_move(&mut self, ctx: &mut Ctx<'_>, x: f32, y: f32) {
        let moved_pixel = self.pixel_under(self.pointer) != self.pixel_under(Some((x, y)));
        self.pointer = Some((x, y));
        if moved_pixel {
            self.damage.add(self.areas.status);
        }
        if self.prompt.is_some() {
            if let Some((p, _)) = &mut self.prompt
                && p.mouse_move(x, y)
            {
                self.damage.all();
            }
            return;
        }
        if let Some(d) = &mut self.color_dialog {
            if d.mouse_move(&mut self.painter, x, y) {
                self.damage.all();
            }
            return;
        }
        if let Some((px, py)) = self.panning {
            self.view.pan(f64::from(x - px), f64::from(y - py));
            self.panning = Some((x, y));
            self.view_changed();
            return;
        }
        let at = self.image_point(x, y);
        if let Some(p) = &mut self.painting {
            let changed = p.to(&mut self.image, at);
            self.damage_image(&changed);
        }
        let (event, hover) = self.options_bar.mouse_move(x, y);
        if let Some(e) = event {
            self.settings.apply(self.tool, e);
        }
        if event.is_some() || hover {
            self.damage.add(self.areas.options);
        }
        if self.toolbox.mouse_move(x, y) {
            self.damage.add(self.areas.toolbox);
        }
        self.update_cursor(ctx);
        self.move_ring();
    }

    fn mouse_up(&mut self, ctx: &mut Ctx<'_>, button: MouseButton) {
        if let Some(d) = &mut self.color_dialog {
            d.mouse_up();
            return;
        }
        self.options_bar.mouse_up();
        if self.panning.is_some() && matches!(button, MouseButton::Middle | MouseButton::Left) {
            self.panning = None;
            self.update_cursor(ctx);
        }
        if let Some(p) = self.painting.take() {
            let (changed, end) = p.end(&mut self.image);
            self.damage_image(&changed);
            self.last_point = Some(end);
        }
    }

    fn update_cursor(&self, ctx: &mut Ctx<'_>) {
        let over = self.pointer.is_some_and(|(x, y)| self.over_canvas(x, y))
            && self.prompt.is_none()
            && self.color_dialog.is_none();
        ctx.set_cursor(match () {
            _ if self.panning.is_some() => CursorShape::Grabbing,
            _ if !over => CursorShape::Default,
            _ if self.space || self.tool == ToolKind::Pan => CursorShape::Grab,
            _ if self.tool.paints() => CursorShape::Crosshair,
            _ => CursorShape::Default,
        });
    }

    fn pixel_under(&self, at: Option<(f32, f32)>) -> Option<(u32, u32)> {
        let (x, y) = at?;
        if !self.over_canvas(x, y) {
            return None;
        }
        self.view.pixel_at(f64::from(x), f64::from(y))
    }

    /// Where the brush outline goes for the pointer now, if anywhere.
    fn ring_rect(&self) -> Option<Rect> {
        let size = self.settings.cursor_size(self.tool)?;
        let (x, y) = self.pointer?;
        if !self.over_canvas(x, y)
            || self.prompt.is_some()
            || self.color_dialog.is_some()
            || self.panning.is_some()
        {
            return None;
        }
        let d = (f64::from(size) * self.view.zoom).round() as i32;
        if !(4..=2048).contains(&d) {
            return None;
        }
        Some(Rect::new(
            x as i32 - d / 2 - 2,
            y as i32 - d / 2 - 2,
            d + 4,
            d + 4,
        ))
    }

    /// The pointer or brush size changed: redraw where the outline was and will be.
    fn move_ring(&mut self) {
        let next = self.ring_rect();
        if next != self.ring_at {
            if let Some(r) = self.ring_at {
                self.damage.add(r);
            }
            if let Some(r) = next {
                self.damage.add(r);
            }
        }
    }

    fn toolbox_event(&mut self, e: ToolboxEvent, now: Instant) {
        match e {
            ToolboxEvent::Tool(i) => self.set_tool(ToolKind::ALL[i]),
            ToolboxEvent::Swap => {
                std::mem::swap(&mut self.primary, &mut self.secondary);
                self.damage.add(self.areas.toolbox);
            }
            ToolboxEvent::Pick(px, Which::Primary) => {
                self.primary = px;
                self.damage.add(self.areas.toolbox);
            }
            ToolboxEvent::Pick(px, Which::Secondary) => {
                self.secondary = px;
                self.damage.add(self.areas.toolbox);
            }
            ToolboxEvent::EditColor(which) => {
                let color = match which {
                    Which::Primary => self.primary,
                    Which::Secondary => self.secondary,
                };
                self.color_dialog = Some(ColorDialog::new(which, color, now));
                self.damage.all();
            }
        }
    }

    fn set_tool(&mut self, tool: ToolKind) {
        if self.painting.is_some() {
            return;
        }
        self.tool = tool;
        self.damage.add(self.areas.toolbox);
        self.damage.add(self.areas.options);
        self.move_ring();
    }

    fn color_event(&mut self, e: ColorEvent) {
        match e {
            ColorEvent::Ok(px) => {
                if let Some(d) = self.color_dialog.take() {
                    match d.which {
                        Which::Primary => self.primary = px,
                        Which::Secondary => self.secondary = px,
                    }
                }
                self.damage.all();
            }
            ColorEvent::Cancel => {
                self.color_dialog = None;
                self.damage.all();
            }
            ColorEvent::Redraw => self.damage.all(),
            ColorEvent::Ignored => {}
        }
    }

    fn key(&mut self, ctx: &mut Ctx<'_>, key: &KeyInput, now: Instant) {
        if let Some((prompt, _)) = &mut self.prompt {
            match prompt.key(key) {
                PromptInput::Chose(i) => self.prompt_chose(ctx, i),
                PromptInput::Handled => {}
                PromptInput::Ignored => return,
            }
            self.damage.all();
            return;
        }
        if let Some(d) = &mut self.color_dialog {
            if key.pressed && key.modifiers.primary() && key.shortcut_char() == Some("v") {
                if let Some(text) = ctx.clipboard_text() {
                    d.paste(&text, now);
                }
                self.damage.all();
                return;
            }
            let e = d.key(key, now);
            self.color_event(e);
            return;
        }
        let space = key.key == Key::Character(" ".into());
        if space && !key.modifiers.primary() {
            if !key.repeat {
                self.space = key.pressed;
                self.update_cursor(ctx);
            }
            return;
        }
        if !key.pressed {
            return;
        }
        let m = key.modifiers;
        if key.key == Key::Escape {
            if let Some(p) = self.painting.take() {
                let changed = p.cancel(&mut self.image);
                self.damage_image(&changed);
            }
            return;
        }
        if m.primary() {
            match key.shortcut_char() {
                Some("z") if !m.shift => self.undo(false),
                Some("z" | "y") => self.undo(true),
                Some("o") => self.open_dialog(ctx),
                Some("s") if m.shift => {
                    self.save_as(ctx);
                }
                Some("s") => {
                    self.save(ctx);
                }
                Some("n") => self.unsaved_then(ctx, Then::New),
                Some("q") => self.quit(ctx),
                Some("0") => {
                    self.view.fit();
                    self.view_changed();
                }
                Some("1") => self.zoom_to(1.0),
                Some("=" | "+") => self.zoom_to(self.view.stepped_zoom(1)),
                Some("-") => self.zoom_to(self.view.stepped_zoom(-1)),
                _ => {}
            }
            return;
        }
        if m.alt || m.logo || self.painting.is_some() {
            return;
        }
        match key.shortcut_char() {
            Some("x") => {
                std::mem::swap(&mut self.primary, &mut self.secondary);
                self.damage.add(self.areas.toolbox);
            }
            Some("[") | Some("]") => {
                if self
                    .settings
                    .resize(self.tool, key.shortcut_char() == Some("]"))
                {
                    self.damage.add(self.areas.options);
                    self.move_ring();
                }
            }
            Some(c) => {
                if let Some(&tool) = ToolKind::ALL.iter().find(|t| t.key() == c) {
                    self.set_tool(tool);
                }
            }
            None => {}
        }
    }

    /// Undoes (or redoes) the last edit.
    fn undo(&mut self, redo: bool) {
        if self.painting.is_some() {
            return;
        }
        let h = &mut self.image.history;
        let name = if redo { h.redo() } else { h.undo() }.map(str::to_owned);
        if let Some(name) = name {
            self.image.sync();
            self.damage.add(self.areas.canvas);
            self.say(
                format!("{} {name}", if redo { "Redid" } else { "Undid" }),
                false,
            );
        }
    }

    // --- Files ---------------------------------------------------------------------------

    fn open_dialog(&mut self, ctx: &mut Ctx<'_>) {
        let dir = self
            .image
            .path
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.to_owned()));
        let options = FileDialog {
            title: "Open Image",
            directory: dir.as_deref(),
            file_name: None,
        };
        if let Some(path) = ctx.open_file_dialog(&options) {
            self.unsaved_then(ctx, Then::Open(path));
        }
        self.damage.all();
    }

    /// Opens `path` (asking about unsaved changes first).
    pub fn open_path(&mut self, path: PathBuf) {
        if self.image.modified() {
            self.ask_save_changes(Then::Open(path));
        } else {
            self.start_open(path);
        }
    }

    fn start_open(&mut self, path: PathBuf) {
        self.say(format!("Opening {}…", file_name(&path)), false);
        self.files.open(path);
    }

    /// Does `then` now, or after asking about unsaved changes.
    fn unsaved_then(&mut self, ctx: &mut Ctx<'_>, then: Then) {
        if self.image.modified() {
            self.ask_save_changes(then);
        } else {
            self.do_then(ctx, then);
        }
    }

    fn ask_save_changes(&mut self, then: Then) {
        let message = format!("Save changes to {}?", self.image.name);
        let prompt = Prompt::new(
            "Unsaved changes",
            &message,
            &["Save", "Don't Save", "Cancel"],
            0,
            2,
        );
        self.prompt = Some((prompt, Ask::SaveChanges(then)));
        self.damage.all();
    }

    fn do_then(&mut self, ctx: &mut Ctx<'_>, then: Then) {
        match then {
            Then::Quit => ctx.exit(),
            Then::Open(path) => self.start_open(path),
            Then::New => {
                self.replace_image(Image::blank(1920, 1080, Px::WHITE));
            }
        }
    }

    fn replace_image(&mut self, image: Image) {
        self.image = image;
        self.view = CanvasView::new(self.image.doc().width(), self.image.doc().height());
        self.unplaced = true;
        self.last_point = None;
        if self.size != (0, 0) {
            self.layout(self.size.0, self.size.1, self.scale);
        }
        self.damage.all();
    }

    fn prompt_chose(&mut self, ctx: &mut Ctx<'_>, i: usize) {
        let Some((_, ask)) = self.prompt.take() else {
            return;
        };
        self.damage.all();
        match ask {
            Ask::SaveChanges(then) => match i {
                0 => {
                    // Save, then carry on once it's written.
                    self.then_after_save = Some(then);
                    if !self.save(ctx) {
                        self.then_after_save = None;
                    }
                }
                1 => self.do_then(ctx, then),
                _ => {}
            },
            Ask::Lossy { path, format } => {
                if i == 0 {
                    self.start_save(path, format);
                } else {
                    self.then_after_save = None;
                }
            }
        }
    }

    /// Saves where the image came from, or asks where. Returns whether a save started
    /// (or a question about it).
    fn save(&mut self, ctx: &mut Ctx<'_>) -> bool {
        match (&self.image.path, self.image.format) {
            (Some(path), Some(format)) => {
                let path = path.clone();
                self.check_and_save(path, format);
                true
            }
            _ => self.save_as(ctx),
        }
    }

    fn save_as(&mut self, ctx: &mut Ctx<'_>) -> bool {
        let dir = self
            .image
            .path
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.to_owned()));
        let name = match &self.image.path {
            Some(p) => file_name(p),
            None => format!("{}.png", self.image.name),
        };
        let options = FileDialog {
            title: "Save Image As",
            directory: dir.as_deref(),
            file_name: Some(&name),
        };
        self.damage.all();
        let Some(mut path) = ctx.save_file_dialog(&options) else {
            return false;
        };
        let format = match Format::from_path(&path) {
            Some(f) => f,
            None => {
                path.set_extension("png");
                Format::Png
            }
        };
        self.check_and_save(path, format);
        true
    }

    /// Saves, first saying what a flat format or one without transparency loses.
    fn check_and_save(&mut self, path: PathBuf, format: Format) {
        let layers = self.image.doc().layers().len();
        let transparent = !format.has_alpha() && !is_opaque(self.image.composite.tiles());
        let mut losses = Vec::new();
        if layers > 1 {
            losses.push(format!("{} keeps one layer: the file gets the {layers} layers flattened (the open image keeps them).", format.name()));
        }
        if transparent {
            losses.push(format!(
                "{} has no transparency: transparent pixels are saved over the secondary color.",
                format.name()
            ));
        }
        if losses.is_empty() {
            self.start_save(path, format);
            return;
        }
        let prompt = Prompt::new(
            &format!("Save as {}", format.name()),
            &losses.join(" "),
            &["Save", "Cancel"],
            0,
            1,
        );
        self.prompt = Some((prompt, Ask::Lossy { path, format }));
        self.damage.all();
    }

    fn start_save(&mut self, path: PathBuf, format: Format) {
        let options = EncodeOptions {
            jpeg_quality: 90,
            background: self.secondary.over(Px::WHITE),
        };
        self.say(format!("Saving {}…", file_name(&path)), false);
        let doc = self.image.doc();
        let tiles = self.image.composite.tiles().clone();
        let metadata = doc.metadata().clone();
        let version = doc.version();
        self.files
            .save(path, format, tiles, metadata, version, options);
    }

    /// Collects finished file jobs.
    fn collect(&mut self, ctx: &mut Ctx<'_>) {
        for done in self.files.poll() {
            match done {
                Done::Opened { path, result } => match result {
                    Ok(decoded) => {
                        let image = Image::opened(&path, decoded);
                        let (w, h) = (image.doc().width(), image.doc().height());
                        self.replace_image(image);
                        self.say(format!("Opened {} ({w} × {h})", file_name(&path)), false);
                    }
                    Err(e) => self.say(format!("Couldn't open {}: {e}", file_name(&path)), true),
                },
                Done::Saved {
                    path,
                    format,
                    version,
                    result,
                } => match result {
                    Ok(()) => {
                        self.image.mark_saved(version, &path, format);
                        self.say(format!("Saved {}", file_name(&path)), false);
                        if let Some(then) = self.then_after_save.take() {
                            self.do_then(ctx, then);
                        }
                    }
                    Err(e) => {
                        self.then_after_save = None;
                        self.say(format!("Couldn't save {}: {e}", file_name(&path)), true);
                    }
                },
            }
        }
    }

    fn quit(&mut self, ctx: &mut Ctx<'_>) {
        if self.prompt.is_some() {
            return;
        }
        self.unsaved_then(ctx, Then::Quit);
    }

    // --- Drawing ---------------------------------------------------------------------------

    /// Draws everything.
    pub fn draw(&mut self, canvas: &mut Canvas<'_>, scale: f32) {
        self.damage.all();
        self.draw_damaged(canvas, scale, 0);
    }

    /// Draws what changed since the frame the buffer holds (`age` frames ago; 0 for
    /// unknown), and returns it (`None`: everything).
    pub fn draw_damaged(
        &mut self,
        canvas: &mut Canvas<'_>,
        scale: f32,
        age: u8,
    ) -> Option<Vec<Rect>> {
        let (w, h) = (canvas.width() as u32, canvas.height() as u32);
        if (w, h) != self.size || scale != self.scale {
            self.layout(w, h, scale);
        }
        let damage = self.damage.frame(age);
        let regions = damage.clone().unwrap_or_else(|| vec![canvas.bounds()]);
        let start = Instant::now();
        let image = CanvasImage {
            tiles: self.image.composite.tiles(),
            mips: self.image.composite.mips(),
        };
        for r in &regions {
            if !r.intersect(self.areas.canvas).is_empty() {
                self.presenter.draw(image, &self.view, canvas, *r, scale);
            }
        }
        let sampled = Instant::now();
        self.build_chrome(scale, Instant::now());
        for r in &regions {
            rasterize(&self.painter.list, &self.painter.images, canvas, *r);
        }
        self.timing = FrameTiming {
            canvas: sampled - start,
            chrome: sampled.elapsed(),
        };
        damage
    }

    /// The UI's draw list for the whole window (rasterized only where damaged).
    fn build_chrome(&mut self, scale: f32, now: Instant) {
        let a = self.areas;
        let ring_at = self.ring_rect();
        let (left, items) = status_text(&self.view, self.pixel_under_pointer());
        self.painter.begin(scale);
        let p = &mut self.painter;
        // A hairline around the image, so a white image is seen to end on a light theme.
        let r = self.view.image_rect();
        let one = p.px(1.0).max(1);
        let edge = Color::rgba(0x000000, 0x40);
        p.list.push_clip(a.canvas);
        p.rect(Rect::new(r.x - one, r.y - one, r.w + 2 * one, one), edge);
        p.rect(Rect::new(r.x - one, r.bottom(), r.w + 2 * one, one), edge);
        p.rect(Rect::new(r.x - one, r.y, one, r.h), edge);
        p.rect(Rect::new(r.right(), r.y, one, r.h), edge);
        p.list.pop_clip();
        // The brush outline.
        self.ring_at = ring_at;
        if let Some(rr) = self.ring_at {
            let d = rr.w - 4;
            let (dark, light) = match self.ring {
                Some((dark, light, size)) if size == d => (dark, light),
                Some((dark, light, _)) => {
                    p.images.replace(dark, ring(d));
                    p.images.replace(light, ring(d - 2));
                    (dark, light)
                }
                None => (p.images.insert(ring(d)), p.images.insert(ring(d - 2))),
            };
            self.ring = Some((dark, light, d));
            p.list.push_clip(a.canvas);
            p.list
                .mask(dark, rr.x + 2, rr.y + 2, Color::rgba(0x000000, 0xA0));
            p.list
                .mask(light, rr.x + 3, rr.y + 3, Color::rgba(0xFFFFFF, 0xC0));
            p.list.pop_clip();
        }
        let tool = self.tool;
        let options = self.settings.options(tool);
        self.options_bar.draw(p, a.options, tool.name(), &options);
        let buttons: Vec<ToolButton> = ToolKind::ALL
            .iter()
            .map(|t| ToolButton {
                icon: t.icon(),
                label: format!("{} ({})", t.name(), t.key().to_uppercase()),
            })
            .collect();
        let active = ToolKind::ALL.iter().position(|&t| t == tool).unwrap_or(0);
        self.toolbox.draw(
            p,
            &mut self.icons,
            a.toolbox,
            &ToolboxState {
                tools: &buttons,
                active,
                primary: self.primary,
                secondary: self.secondary,
                palette: &PALETTE,
            },
        );
        let message = self.message.as_ref().map(|(m, _)| m);
        self.status = status_bar(p, a.status, &left, message, &items);
        let window = Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32);
        if let Some(d) = &mut self.color_dialog {
            d.draw(p, window, now);
        }
        if let Some((prompt, _)) = &mut self.prompt {
            prompt.draw(p, window);
        }
    }

    fn pixel_under_pointer(&self) -> Option<(u32, u32)> {
        self.pixel_under(self.pointer)
    }

    // --- Accessibility -----------------------------------------------------------------

    pub fn access_tree(&mut self) -> TreeUpdate {
        let mut tree = AccessTree::new();
        let mut children = Vec::new();
        children.push(self.options_bar.access(&mut tree, self.tool.name()));
        let active = ToolKind::ALL
            .iter()
            .position(|&t| t == self.tool)
            .unwrap_or(0);
        children.push(
            self.toolbox
                .access(&mut tree, active, self.primary, self.secondary),
        );
        let mut canvas = Node::new(Role::Image);
        let (w, h) = self.view.image;
        canvas.set_label(format!(
            "{}, {w} × {h} pixels, {}",
            self.image.name,
            self.tool.name()
        ));
        canvas.set_bounds(fude_kit::bounds(self.view.area));
        children.push(tree.push(Part::App(parts::CANVAS, 0), canvas));
        let (left, items) = status_text(&self.view, self.pixel_under_pointer());
        let message = self.message.as_ref().map(|(m, _)| m);
        children.push(status_bar_access(
            &mut tree,
            &self.status,
            &left,
            message,
            true,
            &items,
        ));
        let mut focus = Part::App(parts::CANVAS, 0);
        if let Some(d) = &mut self.color_dialog {
            children.push(d.access(&mut self.painter, &mut tree));
            focus = d.access_focus();
        }
        if let Some((prompt, _)) = &self.prompt {
            children.push(prompt.access(&mut tree));
            focus = prompt.access_focus();
        }
        let mut window = Node::new(Role::Window);
        window.set_label(self.window_title());
        window.set_bounds(fude_kit::bounds(Rect::new(
            0,
            0,
            self.size.0 as i32,
            self.size.1 as i32,
        )));
        window.set_children(children);
        tree.push(Part::Window, window);
        tree.finish(focus)
    }

    fn access_action(&mut self, ctx: &mut Ctx<'_>, request: &ActionRequest, now: Instant) {
        let Some(part) = Part::of(request.target_node) else {
            return;
        };
        if let Some((prompt, _)) = &mut self.prompt {
            if let PromptInput::Chose(i) = prompt.access_action(part, request) {
                self.prompt_chose(ctx, i);
            }
            self.damage.all();
            return;
        }
        if let Some(d) = &mut self.color_dialog {
            let e = d.access_action(part, request, now);
            self.color_event(e);
            return;
        }
        if let Some(e) = self.toolbox.access_action(part, request) {
            self.toolbox_event(e, now);
        } else if let Some(e) = self.options_bar.access_action(part, request) {
            self.settings.apply(self.tool, e);
            self.damage.add(self.areas.options);
        }
    }
}

/// The status bar: the pixel under the pointer, then the image size and the zoom.
fn status_text(view: &CanvasView, pixel: Option<(u32, u32)>) -> (String, Vec<String>) {
    let left = match pixel {
        Some((x, y)) => format!("{x}, {y}"),
        None => String::new(),
    };
    let (w, h) = view.image;
    (left, vec![format!("{w} × {h}"), zoom_label(view.zoom)])
}

/// A one-pixel ring `d` pixels across, antialiased, as an alpha mask.
fn ring(d: i32) -> Bitmap {
    let d = d.max(1) as usize;
    let r = d as f32 / 2.0 - 0.5;
    let c = d as f32 / 2.0;
    let mut data = vec![0u8; d * d];
    for y in 0..d {
        for x in 0..d {
            let dist = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
            data[y * d + x] = ((1.0 - (dist - r).abs()).clamp(0.0, 1.0) * 255.0) as u8;
        }
    }
    Bitmap {
        width: d as u32,
        height: d as u32,
        format: ImageFormat::Alpha,
        data,
    }
}

/// Whether every pixel of the image is opaque.
fn is_opaque(tiles: &sumi_image::TileGrid) -> bool {
    tiles.tiles().all(|(col, row, t)| match t {
        sumi_image::Tile::Empty => false,
        sumi_image::Tile::Uniform(p) => p.is_opaque(),
        sumi_image::Tile::Pixels(p) => {
            let b = tiles.tile_bounds(col, row);
            (0..b.h as usize).all(|y| {
                p[y * 64..y * 64 + b.w as usize]
                    .iter()
                    .all(|&v| v >> 24 == 255)
            })
        }
    })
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
    fn draws_the_window() {
        let mut app = Sumi::new(Image::blank(800, 600, Px::WHITE));
        let (w, h) = (1280usize, 800usize);
        let mut px = vec![0u32; w * h];
        app.draw(&mut Canvas::new(&mut px, w, h), 1.0);
        assert_eq!(app.view.zoom, 1.0, "opens at 100% when it fits");
        let r = app.view.image_rect();
        assert_eq!((r.w, r.h), (800, 600));
        let mid = (r.y + 300) as usize * w + (r.x + 400) as usize;
        assert_eq!(px[mid], 0xFF_FFFF);
        // The status bar is drawn at the bottom in the theme's chrome color.
        assert_eq!(px[(h - 2) * w + w / 2], SUMI.chrome_bg.pixel());
        let tree = app.access_tree();
        assert!(tree.nodes.len() >= 10);
    }

    #[test]
    fn damage_covers_the_frames_a_buffer_missed() {
        let mut d = Damage::default();
        assert_eq!(d.frame(1), None, "the first frame draws everything");
        d.add(Rect::new(0, 0, 10, 10));
        assert_eq!(d.frame(1), Some(vec![Rect::new(0, 0, 10, 10)]));
        d.add(Rect::new(20, 0, 5, 5));
        // A buffer two frames old also misses the frame before.
        assert_eq!(
            d.frame(2),
            Some(vec![Rect::new(20, 0, 5, 5), Rect::new(0, 0, 10, 10)])
        );
        assert_eq!(d.frame(0), None);
        assert!(!d.any());
    }
}
