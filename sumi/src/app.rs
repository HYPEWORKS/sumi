//! The application: the open image, the tools, the window's parts, input, drawing.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fude_kit::{
    AccessTree, Painter, Part, Prompt, PromptInput, STATUS_BAR_HEIGHT, SUMI, StatusBarRects,
    StatusMessage, Theme, WASHI, access, button, status_bar, status_bar_access,
};
use fude_platform::accesskit::{Action, ActionRequest, Node, Role, TreeUpdate};
use fude_platform::{
    Canvas, Ctx, CursorShape, Event, FileDialog, Key, KeyInput, MouseButton, OsTheme, ScrollUnit,
};
use fude_render::{Color, Image as Bitmap, ImageFormat, ImageId, Rect, rasterize};
use sumi_codec::{EncodeOptions, Format};
use sumi_image::{Px, Rect as ImageRect};
use sumi_ui::{
    CanvasImage, CanvasPresenter, CanvasStyle, CanvasView, ColorDialog, ColorEvent, CpuPresenter,
    Icons, OPTIONS_BAR_HEIGHT, OptionsBar, PALETTE, ResizeDialog, ResizeEvent, TAB_STRIP_HEIGHT,
    THUMBNAIL, TOOLBOX_WIDTH, TabEvent, TabInfo, TabStrip, ToolButton, Toolbox, ToolboxEvent,
    ToolboxState, Which, parts,
};

use crate::files::{Done, Files, Image, file_name};
use crate::floating::Floating;
use crate::hot_exit::HotExit;
use crate::jobs::{self, Jobs, Output};
use crate::paint::Painting;
use crate::select::{self, Outline, SelectDrag};
use crate::shapes::{self, ShapeEdit};
use crate::text::{TextEdit, TextKey};
use crate::tools::{Sampling, ToolKind, ToolSettings};

/// Lines of the mouse wheel to logical pixels, when it pans.
const WHEEL_LINE: f64 = 48.0;
/// How long a status bar message stays.
const MESSAGE_FOR: Duration = Duration::from_secs(6);
const NEW_FROM_CLIPBOARD: &str = "New from Clipboard";

/// Width, height and straight-alpha RGBA rows from the platform.
type ClipboardImage = (u32, u32, Vec<u8>);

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
    tabs: Rect,
    clipboard_button: Rect,
    options: Rect,
    toolbox: Rect,
    canvas: Rect,
    status: Rect,
    resize_button: Rect,
}

/// A drag of the move tools.
struct Move {
    /// Where it started, image coordinates.
    start: (f32, f32),
    /// Pixels (and the selection with them), or only the selection.
    pixels: bool,
    /// Whole pixels moved so far.
    delta: (i32, i32),
    /// The document as the move shows it (pixels moved).
    working: Option<sumi_image::Document>,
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
    /// Quit (or, with more images, ask about the next one).
    Quit,
    /// Close the image in view.
    Close,
}

/// An open image while another is in view: everything that belongs to it.
struct Tab {
    image: Image,
    view: CanvasView,
    unplaced: bool,
    last_point: Option<(f32, f32)>,
    floating: Option<Floating>,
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
    /// A selection being dragged out.
    selecting: Option<SelectDrag>,
    /// Pixels lifted or pasted, and a move of them (or of the selection) in progress.
    floating: Option<Floating>,
    moving: Option<Move>,
    /// A shape or text still being edited (drawn in the preview, not yet in history).
    shape: Option<ShapeEdit>,
    text: Option<TextEdit>,
    outline: Outline,
    pub jobs: Jobs,
    /// Where the last stroke ended: Shift+click draws a line from it.
    last_point: Option<(f32, f32)>,
    color_dialog: Option<ColorDialog>,
    resize_dialog: Option<ResizeDialog>,
    prompt: Option<(Prompt, Ask)>,
    message: Option<(StatusMessage, Instant)>,
    pub files: Files,
    /// What to do after the save in progress succeeds.
    then_after_save: Option<Then>,
    /// Quitting asks about unsaved changes (hot exit is off, or couldn't write).
    quit_asks: bool,
    /// The open images. The one in view lives in `image`, `view` and the fields beside
    /// them; its slot here is empty while it is.
    tabs: Vec<Option<Tab>>,
    active: usize,
    /// Each tab's thumbnail: the version it shows, its image and size.
    thumbs: Vec<Option<(u64, ImageId, i32, i32)>>,
    tab_strip: TabStrip,
    /// The session: written after changes, restored at launch.
    pub hot_exit: HotExit,
    /// Bytes of history each image may keep (the history budget).
    pub history_budget: usize,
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
            selecting: None,
            floating: None,
            moving: None,
            shape: None,
            text: None,
            outline: Outline::default(),
            jobs: Jobs::default(),
            last_point: None,
            color_dialog: None,
            resize_dialog: None,
            prompt: None,
            message: None,
            files: Files::default(),
            then_after_save: None,
            quit_asks: false,
            tabs: vec![None],
            active: 0,
            thumbs: vec![None],
            tab_strip: TabStrip::default(),
            hot_exit: HotExit::none(),
            history_budget: sumi_image::DEFAULT_BUDGET,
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

    /// Shows an error in the status bar (from outside the event loop: startup).
    pub fn say_now(&mut self, text: &str) {
        self.say(text.to_owned(), true);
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
        // Leave room for at least one tab on narrow windows.
        let clipboard_w = if w >= px(260.0) { px(156.0) } else { 0 };
        let tabs = Rect::new(0, 0, w - clipboard_w, px(TAB_STRIP_HEIGHT).min(h));
        let clipboard_button = Rect::new(tabs.right(), 0, clipboard_w, tabs.h);
        let options = Rect::new(
            0,
            tabs.bottom(),
            w,
            px(OPTIONS_BAR_HEIGHT).min(h - tabs.bottom()),
        );
        let status_h = px(STATUS_BAR_HEIGHT);
        let status = Rect::new(0, (h - status_h).max(options.bottom()), w, status_h);
        let resize_w = px(124.0).min(w);
        let resize_button = Rect::new(w - resize_w, status.y, resize_w, status_h);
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
            tabs,
            clipboard_button,
            options,
            toolbox,
            canvas,
            status,
            resize_button,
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
            self.jobs.waker = Some(ctx.waker());
            self.hot_exit.waker = Some(ctx.waker());
        }
        let now = Instant::now();
        let resizing = self.resize_dialog.is_some();
        match event {
            Event::CloseRequested => self.quit(ctx),
            Event::Resized { .. } | Event::ScaleChanged(_) => self.damage.all(),
            Event::ThemeChanged(theme) => self.set_theme(match theme {
                OsTheme::Dark => &SUMI,
                OsTheme::Light => &WASHI,
            }),
            Event::Focused(false) => self.space = false,
            Event::Key(key) => self.key(ctx, &key, now),
            Event::Ime(fude_platform::Ime::Commit(text))
                if self.text.is_some()
                    && self.color_dialog.is_none()
                    && self.resize_dialog.is_none() =>
            {
                if let Some(t) = &mut self.text {
                    t.paste(&text, now);
                }
                self.preview_live();
            }
            Event::Ime(ime) => {
                if let Some(d) = &mut self.resize_dialog {
                    if let Some(f) = d.field() {
                        f.ime(ime, now);
                        self.damage.all();
                    }
                } else if let Some(d) = &mut self.color_dialog {
                    d.ime(ime, now);
                    self.damage.all();
                }
            }
            Event::Scroll {
                dx,
                dy,
                unit,
                modifiers,
            } if self.resize_dialog.is_none() => {
                let (x, y) = self.pointer.unwrap_or((0.0, 0.0));
                if self.options_bar.contains(x, y) {
                    let steps = if unit == ScrollUnit::Lines {
                        dy
                    } else {
                        dy / 40.0
                    };
                    if let Some(e) = self.options_bar.scroll(x, y, steps) {
                        self.settings.apply(self.tool, e);
                        self.refresh_live();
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
            Event::Pinch { x, y, delta } if self.resize_dialog.is_none() => {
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
            Event::Wake => {
                self.collect(ctx);
                self.collect_jobs();
                let mut images = images_mut(&mut self.image, &mut self.tabs);
                if let Some(e) = self.hot_exit.collect(&mut images) {
                    self.say(e, true);
                }
            }
            Event::Timer => {
                if self.hot_exit.due.is_some_and(|at| at <= now) && self.painting.is_none() {
                    let mut images = images_mut(&mut self.image, &mut self.tabs);
                    self.hot_exit.start(&mut images, self.active);
                }
                if self
                    .message
                    .as_ref()
                    .is_some_and(|(_, at)| at.elapsed() >= MESSAGE_FOR)
                {
                    self.message = None;
                    self.damage.add(self.areas.status);
                }
                if self.color_dialog.is_some() || self.resize_dialog.is_some() {
                    self.damage.all();
                }
            }
            Event::Access(request) => self.access_action(ctx, &request, now),
            _ => {}
        }
        if resizing != self.resize_dialog.is_some() {
            self.update_cursor(ctx);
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
        if let Some(d) = &mut self.resize_dialog {
            if let Some(r) = d.field().and_then(|f| f.caret_rect()) {
                ctx.set_ime_area(r.x as f32, r.y as f32, r.w as f32, r.h as f32);
            }
        } else if let Some(t) = &self.text {
            let ((cx, cy), lh) = t.caret(&self.painter.text);
            let (sx, sy) = self.view.to_screen(f64::from(cx), f64::from(cy));
            ctx.set_ime_area(
                sx as f32,
                sy as f32,
                2.0,
                (f64::from(lh) * self.view.zoom) as f32,
            );
        }
        let images: Vec<&Image> = images_mut(&mut self.image, &mut self.tabs)
            .into_iter()
            .map(|i| &*i)
            .collect();
        self.hot_exit.changed(&images, now);
        let hot_due = self.hot_exit.due;
        let message = self.message.as_ref().map(|(_, at)| *at + MESSAGE_FOR);
        let caret = self
            .color_dialog
            .as_ref()
            .map(|_| now + Duration::from_millis(530));
        let resize_caret = self
            .resize_dialog
            .as_mut()
            .and_then(|d| d.field()?.next_timer(now));
        ctx.set_timer(
            [message, caret, resize_caret, hot_due]
                .into_iter()
                .flatten()
                .min(),
        );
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
        if let Some(d) = &mut self.resize_dialog {
            if button == MouseButton::Left {
                let e = d.mouse_down(&mut self.painter, x, y, clicks, modifiers, now);
                self.resize_event(e);
            }
            return;
        }
        if button == MouseButton::Left {
            if self.areas.clipboard_button.contains(x as i32, y as i32) {
                self.new_from_clipboard(ctx.clipboard_image());
                return;
            }
            if self.areas.resize_button.contains(x as i32, y as i32) {
                self.open_resize(now);
                return;
            }
        }
        if self.tab_strip.contains(x, y) {
            if let Some(e) = self.tab_strip.mouse_down(x, y, button, clicks) {
                self.tab_event(e);
            }
            return;
        }
        if self.options_bar.contains(x, y) {
            if let Some(e) = self.options_bar.mouse_down(x, y) {
                self.settings.apply(self.tool, e);
                self.refresh_live();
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
        let at = self.image_point(x, y);
        let shape_kind = self.tool.shape();
        if shape_kind.is_some() || self.tool == ToolKind::Text {
            if !matches!(button, MouseButton::Left | MouseButton::Right) {
                return;
            }
            let doc = self.image.doc();
            let layer = doc.layer(doc.current());
            if layer.locked || !layer.visible {
                return self.say(
                    if layer.locked {
                        "The layer is locked"
                    } else {
                        "The layer is hidden"
                    },
                    true,
                );
            }
        }
        if let Some(kind) = shape_kind {
            if let Some(e) = &mut self.shape
                && e.on(self.image.doc())
                && e.grab(&self.view, (f64::from(x), f64::from(y)), at)
            {
                return;
            }
            self.commit_live();
            let outline_color = if button == MouseButton::Left {
                Which::Primary
            } else {
                Which::Secondary
            };
            let s = &self.settings;
            let shape = shapes::shape(
                kind,
                at,
                s.shape_width,
                s.fill_mode,
                s.shape_antialias,
                self.primary,
                self.secondary,
            );
            self.shape = Some(ShapeEdit::new(shape, self.image.doc(), outline_color));
            return;
        }
        if self.tool == ToolKind::Text {
            if let Some(t) = &mut self.text
                && t.on(self.image.doc())
                && t.bounds(&mut self.painter.text)
                    .contains(at.0 as i32, at.1 as i32)
            {
                t.click(&self.painter.text, at, modifiers.shift);
                self.damage.add(self.areas.canvas);
                return;
            }
            self.commit_live();
            let doc = self.image.doc();
            let color = if button == MouseButton::Left {
                self.primary
            } else {
                self.secondary
            };
            let s = &self.settings;
            self.text = Some(TextEdit::new(
                at,
                s.text_size,
                s.text_bold,
                s.text_antialias,
                color,
                doc,
            ));
            self.damage.add(self.areas.canvas);
            return;
        }
        if !matches!(self.tool, ToolKind::Pan | ToolKind::Zoom) {
            self.commit_live();
        }
        match self.tool {
            ToolKind::Zoom => {
                let out = button == MouseButton::Right || modifiers.alt;
                let zoom = self.view.stepped_zoom(if out { -1 } else { 1 });
                self.view.zoom_at(zoom, f64::from(x), f64::from(y));
                self.view_changed();
            }
            ToolKind::MovePixels | ToolKind::MoveSelection if button == MouseButton::Left => {
                let pixels = self.tool == ToolKind::MovePixels;
                let doc = self.image.doc();
                if pixels {
                    let l = doc.layer(doc.current());
                    if l.locked || !l.visible {
                        self.say(
                            if l.locked {
                                "The layer is locked"
                            } else {
                                "The layer is hidden"
                            },
                            true,
                        );
                        return;
                    }
                    if !self
                        .floating
                        .as_ref()
                        .is_some_and(|f| f.version == doc.version())
                    {
                        self.floating = Floating::lift(doc);
                    }
                } else if doc.selection().is_none() {
                    return;
                }
                self.moving = Some(Move {
                    start: self.image_point(x, y),
                    pixels,
                    delta: (0, 0),
                    working: None,
                });
            }
            tool if tool.selects() && button == MouseButton::Left => {
                let mode = select::mode_for(modifiers, self.settings.select_mode);
                self.selecting = Some(SelectDrag::new(tool, self.image_point(x, y), mode));
            }
            ToolKind::MagicWand | ToolKind::Fill
                if matches!(button, MouseButton::Left | MouseButton::Right) =>
            {
                let (u, v) = self.image_point(x, y);
                if u >= 0.0
                    && v >= 0.0
                    && u < self.view.image.0 as f32
                    && v < self.view.image.1 as f32
                {
                    let color = if button == MouseButton::Left {
                        self.primary
                    } else {
                        self.secondary
                    };
                    self.start_region(
                        self.tool,
                        (u as u32, v as u32),
                        color,
                        select::mode_for(modifiers, self.settings.select_mode),
                    );
                }
            }
            ToolKind::ColorPicker if matches!(button, MouseButton::Left | MouseButton::Right) => {
                let (u, v) = self.image_point(x, y);
                let source = match self.settings.picker_sampling {
                    Sampling::Layer => &self.image.doc().layer(self.image.doc().current()).tiles,
                    Sampling::Image => self.image.composite.tiles(),
                };
                let px = sumi_ops::fill::sample(
                    source,
                    (u.floor() as i64, v.floor() as i64),
                    self.settings.picker_size,
                );
                match button {
                    MouseButton::Left => self.primary = px,
                    _ => self.secondary = px,
                }
                self.damage.add(self.areas.toolbox);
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
        if let Some(d) = &mut self.resize_dialog {
            if let Some(f) = d.field()
                && f.mouse_move(&mut self.painter, x)
            {
                self.damage.all();
            }
            self.update_cursor(ctx);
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
        if let Some(d) = &mut self.selecting {
            d.to(at);
            self.damage.add(self.areas.canvas);
        }
        if let Some(e) = &mut self.shape
            && e.dragging()
        {
            e.drag_to(at);
            self.preview_live();
        }
        if let Some(m) = &mut self.moving {
            let delta = (
                (at.0 - m.start.0).round() as i32,
                (at.1 - m.start.1).round() as i32,
            );
            if delta != m.delta {
                m.delta = delta;
                if m.pixels
                    && let Some(f) = &self.floating
                {
                    let working = f.render((f.offset.0 + delta.0, f.offset.1 + delta.1));
                    self.image.composite.update(&working);
                    m.working = Some(working);
                }
                self.damage.add(self.areas.canvas);
            }
        }
        let (event, hover) = self.options_bar.mouse_move(x, y);
        if let Some(e) = event {
            self.settings.apply(self.tool, e);
            self.refresh_live();
        }
        if event.is_some() || hover {
            self.damage.add(self.areas.options);
        }
        if self.toolbox.mouse_move(x, y) {
            self.damage.add(self.areas.toolbox);
        }
        if self.tab_strip.mouse_move(x, y) {
            self.damage.add(self.areas.tabs);
        }
        self.update_cursor(ctx);
        self.move_ring();
    }

    fn mouse_up(&mut self, ctx: &mut Ctx<'_>, button: MouseButton) {
        if let Some(d) = &mut self.resize_dialog {
            if let Some(f) = d.field() {
                f.mouse_up();
            }
            return;
        }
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
        if let Some(e) = &mut self.shape
            && e.dragging()
            && !e.release()
        {
            // A click, not a drag: no shape.
            self.shape = None;
            self.composite_back();
        }
        if let Some(m) = self.moving.take() {
            if m.pixels {
                if let (Some(working), Some(f)) = (m.working, &mut self.floating) {
                    f.offset = (f.offset.0 + m.delta.0, f.offset.1 + m.delta.1);
                    self.image.history.push("Move Selected Pixels", working);
                    f.version = self.image.doc().version();
                    self.image.sync();
                }
            } else if m.delta != (0, 0) {
                let (w, h) = (self.view.image.0, self.view.image.1);
                let moved = self
                    .image
                    .doc()
                    .selection()
                    .translate(m.delta.0, m.delta.1, w, h);
                self.set_selection("Move Selection", moved);
            }
            self.damage.add(self.areas.canvas);
        }
        if let Some(d) = self.selecting.take() {
            let (w, h) = (self.view.image.0, self.view.image.1);
            let doc = self.image.doc();
            let selection = if d.is_click() {
                // A click without a drag deselects (or leaves the selection as it was, when
                // adding, subtracting or intersecting).
                match d.mode {
                    sumi_image::Combine::Replace => sumi_image::Selection::None,
                    _ => doc.selection().clone(),
                }
            } else {
                doc.selection().combine(&d.shape(w, h), d.mode, w, h)
            };
            let name = if d.is_click() { "Deselect" } else { d.name() };
            self.set_selection(name, selection);
        }
    }

    /// Redraws the shape or text being edited into the preview.
    fn preview_live(&mut self) {
        let working = if let Some(e) = &self.shape {
            e.render()
        } else if let Some(t) = &self.text {
            t.render(&mut self.painter.text, &mut self.painter.images)
        } else {
            return;
        };
        self.image.composite.update(&working);
        self.damage.add(self.areas.canvas);
    }

    /// The shape or text being edited takes the tool's settings and the colors as they are
    /// now.
    fn refresh_live(&mut self) {
        let s = &self.settings;
        if let Some(e) = &mut self.shape {
            e.shape.width = s.shape_width;
            e.shape.fill_mode = s.fill_mode;
            e.shape.antialias = s.shape_antialias;
            e.shape.radius = (s.shape_width * 3.0).max(8.0);
            e.set_colors(self.primary, self.secondary);
        }
        if let Some(t) = &mut self.text {
            t.size = s.text_size;
            t.bold = s.text_bold;
            t.antialias = s.text_antialias;
            t.color = self.primary;
        }
        self.preview_live();
    }

    /// Commits the shape or text being edited, as one history entry.
    fn commit_live(&mut self) {
        let doc = self.image.doc().clone();
        if let Some(e) = self.shape.take()
            && e.on(&doc)
        {
            self.commit(e.name(), e.render());
        }
        if let Some(t) = self.text.take()
            && t.on(&doc)
            && !t.is_empty()
        {
            let working = t.render(&mut self.painter.text, &mut self.painter.images);
            self.commit("Text", working);
        }
    }

    /// Abandons the shape or text being edited.
    fn cancel_live(&mut self) {
        if self.shape.take().is_some() || self.text.take().is_some() {
            self.composite_back();
        }
    }

    /// Replaces the selection, as a history entry.
    fn set_selection(&mut self, name: &str, selection: sumi_image::Selection) {
        if select::same(self.image.doc().selection(), &selection) {
            self.damage.add(self.areas.canvas);
            return;
        }
        let mut doc = self.image.doc().clone();
        doc.set_selection(selection);
        self.commit(name, doc);
    }

    /// Records an edit made outside a stroke: history, the composite, the canvas.
    fn commit(&mut self, name: &str, doc: sumi_image::Document) {
        self.image.history.push(name, doc);
        self.sync_edit();
    }

    fn sync_edit(&mut self) {
        self.image.sync();
        let doc = self.image.doc();
        let size = (doc.width(), doc.height());
        if self.view.image != size {
            self.view.set_image_size(size);
            self.last_point = None;
            self.floating = None;
            self.moving = None;
            self.selecting = None;
            self.outline = Outline::default();
            self.damage.add(self.areas.status);
        }
        self.damage.add(self.areas.canvas);
    }

    /// Starts the magic wand or a fill at pixel `at`, on a worker.
    fn start_region(
        &mut self,
        tool: ToolKind,
        at: (u32, u32),
        color: Px,
        mode: sumi_image::Combine,
    ) {
        let doc = self.image.doc().clone();
        let layer = doc.current();
        if tool == ToolKind::Fill {
            let l = doc.layer(layer);
            if l.locked || !l.visible {
                self.say(
                    if l.locked {
                        "The layer is locked"
                    } else {
                        "The layer is hidden"
                    },
                    true,
                );
                return;
            }
        }
        let r = if tool == ToolKind::Fill {
            self.settings.fill
        } else {
            self.settings.wand
        };
        let source = match r.sampling {
            Sampling::Layer => doc.layer(layer).tiles.clone(),
            Sampling::Image => self.image.composite.tiles().clone(),
        };
        let version = doc.version();
        self.jobs.spawn(version, move |cancel| {
            let mask = sumi_ops::fill::region(&source, at, r.tolerance, r.reach, cancel)?;
            Some(match tool {
                ToolKind::Fill => Output::Fill {
                    layer,
                    tiles: sumi_ops::fill::paint(
                        &doc.layer(layer).tiles,
                        &mask,
                        color,
                        255,
                        doc.selection(),
                    ),
                },
                _ => Output::Wand { mask, mode },
            })
        });
    }

    /// Applies finished fills and wand selections, unless the image changed meanwhile.
    fn collect_jobs(&mut self) {
        for done in self.jobs.poll() {
            self.apply_job(done);
        }
    }

    pub(crate) fn apply_job(&mut self, done: jobs::Done) {
        if done.version != self.image.doc().version() {
            return;
        }
        match done.output {
            Some(Output::Fill { layer, tiles }) => {
                let mut doc = self.image.doc().clone();
                doc.layer_mut(layer).tiles = tiles;
                self.commit("Fill", doc);
            }
            Some(Output::Wand { mask, mode }) => {
                let (w, h) = (self.view.image.0, self.view.image.1);
                let shape = sumi_image::Selection::Mask(mask);
                let selection = self.image.doc().selection().combine(&shape, mode, w, h);
                self.set_selection("Magic Wand", selection);
            }
            None => {}
        }
    }

    fn update_cursor(&self, ctx: &mut Ctx<'_>) {
        let (x, y) = self.pointer.unwrap_or((-1.0, -1.0));
        let over = self.over_canvas(x, y);
        ctx.set_cursor(match () {
            _ if self.prompt.is_some() || self.color_dialog.is_some() => CursorShape::Default,
            _ if let Some(d) = &self.resize_dialog => {
                if d.field_at(x, y).is_some() {
                    CursorShape::Text
                } else {
                    CursorShape::Default
                }
            }
            _ if self.panning.is_some() => CursorShape::Grabbing,
            _ if self.areas.clipboard_button.contains(x as i32, y as i32) => CursorShape::Pointer,
            _ if self.areas.resize_button.contains(x as i32, y as i32) => CursorShape::Pointer,
            _ if !over => CursorShape::Default,
            _ if self.space || self.tool == ToolKind::Pan => CursorShape::Grab,
            _ if self.moving.is_some() => CursorShape::Grabbing,
            _ if self.tool == ToolKind::Text => CursorShape::Text,
            _ if matches!(self.tool, ToolKind::MovePixels | ToolKind::MoveSelection) => {
                CursorShape::Move
            }
            _ if self.tool.paints() || self.tool.selects() || self.tool.shape().is_some() => {
                CursorShape::Crosshair
            }
            _ if matches!(
                self.tool,
                ToolKind::MagicWand | ToolKind::Fill | ToolKind::ColorPicker
            ) =>
            {
                CursorShape::Crosshair
            }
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
            || self.resize_dialog.is_some()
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
        self.toolbox_event_inner(e, now);
        self.refresh_live();
    }

    fn toolbox_event_inner(&mut self, e: ToolboxEvent, now: Instant) {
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
        if tool != self.tool {
            self.commit_live();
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
                self.refresh_live();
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

    fn dragging(&self) -> bool {
        self.painting.is_some()
            || self.selecting.is_some()
            || self.moving.is_some()
            || self.panning.is_some()
            || self.options_bar.is_dragging()
            || self.shape.as_ref().is_some_and(|s| s.dragging())
    }

    fn open_resize(&mut self, now: Instant) {
        if self.dragging() {
            return;
        }
        let doc = self.image.doc();
        self.resize_dialog = Some(ResizeDialog::new(
            doc.width(),
            doc.height(),
            sumi_codec::Limits::default().max_pixels,
            now,
        ));
        self.space = false;
        self.damage.all();
    }

    fn resize_event(&mut self, event: ResizeEvent) {
        match event {
            ResizeEvent::Apply(w, h, horizontal, vertical) => {
                self.resize_dialog = None;
                if (w, h) != self.view.image {
                    self.commit_live();
                    let mut doc = self.image.doc().clone();
                    doc.resize_canvas(w, h, horizontal, vertical);
                    self.commit("Resize Canvas", doc);
                }
            }
            ResizeEvent::Cancel => self.resize_dialog = None,
            ResizeEvent::Edit => {}
        }
        self.damage.all();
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
        if let Some(d) = &mut self.resize_dialog {
            if key.pressed
                && key.modifiers.primary()
                && let Some(f) = d.field()
            {
                match key.shortcut_char() {
                    Some("v") => {
                        if let Some(s) = ctx.clipboard_text() {
                            f.paste(&s, now);
                        }
                    }
                    Some("c") => ctx.set_clipboard_text(f.editor.copy()),
                    Some("x") => ctx.set_clipboard_text(f.editor.cut(now)),
                    Some("z") if !key.modifiers.shift => {
                        f.editor.undo();
                    }
                    Some("z" | "y") => {
                        f.editor.redo();
                    }
                    _ => {}
                }
            }
            let e = d.key(key, now);
            self.resize_event(e);
            return;
        }
        if let Some(t) = &mut self.text {
            let mut copied = None;
            if key.pressed && key.modifiers.primary() && key.shortcut_char() == Some("v") {
                if let Some(s) = ctx.clipboard_text() {
                    t.paste(&s, now);
                    self.preview_live();
                }
                return;
            }
            match t.key(key, now, &mut copied) {
                TextKey::Changed => {
                    self.preview_live();
                    if let Some(c) = copied {
                        ctx.set_clipboard_text(c);
                    }
                    return;
                }
                TextKey::Moved => {
                    self.damage.add(self.areas.canvas);
                    return;
                }
                TextKey::Done => {
                    self.commit_live();
                    return;
                }
                TextKey::Ignored => {
                    if let Some(c) = copied {
                        ctx.set_clipboard_text(c);
                        return;
                    }
                }
            }
        }
        if key.pressed && self.shape.is_some() && !key.modifiers.primary() {
            match key.key {
                Key::Enter => return self.commit_live(),
                Key::Escape => return self.cancel_live(),
                _ => {}
            }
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
            if self.selecting.take().is_some() {
                self.damage.add(self.areas.canvas);
            }
            if self.moving.take().is_some() {
                self.image.sync();
                self.composite_back();
            }
            return;
        }
        if m.primary() && matches!(key.shortcut_char(), Some("a" | "d" | "i" | "x" | "s")) {
            self.commit_live();
        }
        if !m.primary() && self.painting.is_none() && self.selecting.is_none() {
            if matches!(key.key, Key::Delete | Key::Backspace) {
                self.commit_live();
            }
            match key.key {
                Key::Delete => return self.erase_selection(),
                Key::Backspace => return self.fill_selection(),
                _ => {}
            }
        }
        if m.primary() && key.key == Key::Tab && !self.tabs.is_empty() {
            let n = self.tabs.len();
            let next = if m.shift {
                (self.active + n - 1) % n
            } else {
                (self.active + 1) % n
            };
            self.switch_tab(next);
            return;
        }
        if m.primary() {
            match key.shortcut_char() {
                Some("z") if !m.shift => self.undo(false),
                Some("z" | "y") => self.undo(true),
                Some("o") => self.open_dialog(ctx),
                Some("r") if m.shift => self.open_resize(now),
                Some("s") if m.shift => {
                    self.save_as(ctx);
                }
                Some("s") => {
                    self.save(ctx);
                }
                Some("n") => self.open_image(Image::blank(1920, 1080, Px::WHITE)),
                Some("w") => self.close_tab(self.active),
                Some("c") => {
                    self.copy(ctx, m.shift);
                }
                Some("x") => self.cut(ctx),
                Some("v") if m.shift || m.alt => self.new_from_clipboard(ctx.clipboard_image()),
                Some("v") => self.paste(ctx.clipboard_image()),
                Some("a") => {
                    let (w, h) = (self.view.image.0, self.view.image.1);
                    self.set_selection("Select All", sumi_image::Selection::all(w, h));
                }
                Some("d") => self.set_selection("Deselect", sumi_image::Selection::None),
                Some("i") => {
                    let (w, h) = (self.view.image.0, self.view.image.1);
                    let inverted = self.image.doc().selection().invert(w, h);
                    self.set_selection("Invert Selection", inverted);
                }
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
                self.refresh_live();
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
                if let Some(tool) = ToolKind::for_key(c, self.tool) {
                    self.set_tool(tool);
                }
            }
            None => {}
        }
    }

    /// Puts the composite back to the current state (a cancelled preview).
    fn composite_back(&mut self) {
        let doc = self.image.doc().clone();
        self.image.composite.update(&doc);
        self.damage.add(self.areas.canvas);
    }

    /// Copies the selected pixels of the current layer (with `merged`, of the image), or
    /// all of it with nothing selected.
    fn copy(&mut self, ctx: &mut Ctx<'_>, merged: bool) -> bool {
        let doc = self.image.doc();
        let source = if merged {
            self.image.composite.tiles()
        } else {
            &doc.layer(doc.current()).tiles
        };
        let Some((pixels, _)) = sumi_ops::transform::lift(source, doc.selection()) else {
            return false;
        };
        let rgba = sumi_ops::transform::to_rgba(&pixels);
        ctx.set_clipboard_image(pixels.width(), pixels.height(), rgba);
        self.say(
            format!("Copied {} × {}", pixels.width(), pixels.height()),
            false,
        );
        true
    }

    fn cut(&mut self, ctx: &mut Ctx<'_>) {
        if self.copy(ctx, false) {
            let doc = self.image.doc();
            let layer = doc.current();
            if doc.layer(layer).locked {
                return self.say("The layer is locked", true);
            }
            let tiles = match doc.selection() {
                sumi_image::Selection::None => sumi_image::TileGrid::new(doc.width(), doc.height()),
                s => sumi_ops::fill::erase(&doc.layer(layer).tiles, s),
            };
            let mut doc = doc.clone();
            doc.layer_mut(layer).tiles = tiles;
            self.commit("Cut", doc);
        }
    }

    /// The clipboard's image as a grid, or a message saying there's none.
    fn clipboard_grid(&mut self, image: Option<ClipboardImage>) -> Option<sumi_image::TileGrid> {
        if let Some((w, h, rgba)) = image
            && w > 0
            && h > 0
            && u64::from(w) * u64::from(h) <= (rgba.len() / 4) as u64
        {
            Some(sumi_ops::transform::from_rgba(w, h, &rgba))
        } else {
            self.say("There's no image on the clipboard", true);
            None
        }
    }

    /// Pastes as a floating selection at the top left of what's in view, ready to move.
    fn paste(&mut self, image: Option<ClipboardImage>) {
        let Some(pixels) = self.clipboard_grid(image) else {
            return;
        };
        self.commit_live();
        let doc = self.image.doc();
        if doc.layer(doc.current()).locked {
            return self.say("The layer is locked", true);
        }
        let a = self.view.area;
        let (u, v) = self.view.to_canvas(f64::from(a.x), f64::from(a.y));
        let at = (u.max(0.0).ceil() as i32, v.max(0.0).ceil() as i32);
        let f = Floating::paste(doc, pixels, at);
        let working = f.render((0, 0));
        self.commit("Paste", working);
        let mut f = f;
        f.version = self.image.doc().version();
        self.floating = Some(f);
        self.set_tool(ToolKind::MovePixels);
    }

    /// Opens the clipboard's image as a new image.
    fn new_from_clipboard(&mut self, image: Option<ClipboardImage>) {
        if self.dragging() {
            return;
        }
        let Some(pixels) = self.clipboard_grid(image) else {
            return;
        };
        self.commit_live();
        self.open_image(Image::from_clipboard(pixels));
        self.say("Opened image from clipboard", false);
    }

    /// Delete: the selected pixels of the current layer become transparent.
    fn erase_selection(&mut self) {
        let doc = self.image.doc();
        if doc.selection().is_none() {
            return;
        }
        let layer = doc.current();
        if doc.layer(layer).locked {
            return self.say("The layer is locked", true);
        }
        let tiles = sumi_ops::fill::erase(&doc.layer(layer).tiles, doc.selection());
        let mut doc = doc.clone();
        doc.layer_mut(layer).tiles = tiles;
        self.commit("Erase Selection", doc);
    }

    /// Backspace: the selection filled with the primary color.
    fn fill_selection(&mut self) {
        let doc = self.image.doc();
        if doc.selection().is_none() {
            return;
        }
        let layer = doc.current();
        if doc.layer(layer).locked {
            return self.say("The layer is locked", true);
        }
        let (w, h) = (doc.width(), doc.height());
        let mask = doc.selection().to_mask(w, h);
        let tiles = sumi_ops::fill::paint(
            &doc.layer(layer).tiles,
            &mask,
            self.primary,
            255,
            &sumi_image::Selection::None,
        );
        let mut doc = doc.clone();
        doc.layer_mut(layer).tiles = tiles;
        self.commit("Fill Selection", doc);
    }

    /// Undoes (or redoes) the last edit.
    fn undo(&mut self, redo: bool) {
        if self.painting.is_some() {
            return;
        }
        self.cancel_live();
        let h = &mut self.image.history;
        let name = if redo { h.redo() } else { h.undo() }.map(str::to_owned);
        if let Some(name) = name {
            self.sync_edit();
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
            self.open_path(path);
        }
        self.damage.all();
    }

    /// Opens `path` in a tab of its own.
    pub fn open_path(&mut self, path: PathBuf) {
        self.say(format!("Opening {}…", file_name(&path)), false);
        self.files.open(path);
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
            Then::Quit => self.quit(ctx),
            Then::Close => self.remove_tab(self.active),
        }
    }

    /// Shows an image: in place of a new, untouched one in view, otherwise in a new tab.
    pub fn open_image(&mut self, mut image: Image) {
        image.history.set_budget(self.history_budget);
        let untouched = self.image.path.is_none()
            && !self.image.modified()
            && self.image.history.current_index() == 0;
        if untouched && self.painting.is_none() {
            self.image = image;
            self.reset_view();
        } else {
            self.tabs.push(Some(Tab {
                view: CanvasView::new(image.doc().width(), image.doc().height()),
                image,
                unplaced: true,
                last_point: None,
                floating: None,
            }));
            self.thumbs.push(None);
            self.switch_tab(self.tabs.len() - 1);
        }
        self.damage.all();
    }

    /// A new view of the image in view, fitted at the next layout.
    fn reset_view(&mut self) {
        self.resize_dialog = None;
        self.view = CanvasView::new(self.image.doc().width(), self.image.doc().height());
        self.unplaced = true;
        self.last_point = None;
        self.floating = None;
        if self.size != (0, 0) {
            self.layout(self.size.0, self.size.1, self.scale);
        }
    }

    /// Brings tab `i` into view.
    fn switch_tab(&mut self, i: usize) {
        if i == self.active
            || i >= self.tabs.len()
            || self.painting.is_some()
            || self.moving.is_some()
            || self.selecting.is_some()
        {
            return;
        }
        self.commit_live();
        let Some(mut tab) = self.tabs[i].take() else {
            return;
        };
        self.resize_dialog = None;
        std::mem::swap(&mut self.image, &mut tab.image);
        std::mem::swap(&mut self.view, &mut tab.view);
        std::mem::swap(&mut self.unplaced, &mut tab.unplaced);
        std::mem::swap(&mut self.last_point, &mut tab.last_point);
        std::mem::swap(&mut self.floating, &mut tab.floating);
        self.tabs[self.active] = Some(tab);
        self.active = i;
        if self.size != (0, 0) {
            self.layout(self.size.0, self.size.1, self.scale);
        }
        self.damage.all();
    }

    /// Closes tab `i`, asking first if it has unsaved changes.
    fn close_tab(&mut self, i: usize) {
        self.switch_tab(i);
        if self.active != i {
            return;
        }
        if self.image.modified() {
            self.ask_save_changes(Then::Close);
        } else {
            self.remove_tab(i);
        }
    }

    /// Removes tab `i` without asking. The last one gives way to a blank canvas.
    fn remove_tab(&mut self, i: usize) {
        if self.tabs.len() == 1 {
            self.image = Image::blank(1920, 1080, Px::WHITE);
            self.reset_view();
            self.damage.all();
            return;
        }
        if i == self.active {
            let next = if i + 1 < self.tabs.len() {
                i + 1
            } else {
                i - 1
            };
            self.switch_tab(next);
        }
        self.tabs.remove(i);
        self.thumbs.remove(i);
        if self.active > i {
            self.active -= 1;
        }
        self.damage.all();
    }

    fn tab_event(&mut self, e: TabEvent) {
        match e {
            TabEvent::Activate(i) => self.switch_tab(i),
            TabEvent::Close(i) => self.close_tab(i),
            TabEvent::New => self.open_image(Image::blank(1920, 1080, Px::WHITE)),
        }
    }

    /// Opens images restored from the session in tabs, `active` in view.
    pub fn restore_tabs(&mut self, images: Vec<Image>, active: usize) {
        let mut images = images.into_iter();
        let Some(first) = images.next() else { return };
        self.image = first;
        self.image.history.set_budget(self.history_budget);
        self.tabs = vec![None];
        self.thumbs = vec![None];
        self.active = 0;
        self.reset_view();
        for mut image in images {
            image.history.set_budget(self.history_budget);
            self.tabs.push(Some(Tab {
                view: CanvasView::new(image.doc().width(), image.doc().height()),
                image,
                unplaced: true,
                last_point: None,
                floating: None,
            }));
            self.thumbs.push(None);
        }
        self.switch_tab(active);
    }

    /// Every tab's image, the one in view included, by index.
    fn tab_images(&self) -> Vec<&Image> {
        (0..self.tabs.len())
            .map(|i| match &self.tabs[i] {
                Some(t) => &t.image,
                None => &self.image,
            })
            .collect()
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
                1 => {
                    if matches!(then, Then::Quit) {
                        self.image.discarded = true;
                    }
                    self.do_then(ctx, then);
                }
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
        self.commit_live();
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
        self.commit_live();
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
        if layers > 1 && !format.layered() {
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
        let doc = self.image.doc().clone();
        let composite = self.image.composite.tiles().clone();
        let cache = self.image.cache.clone();
        self.files
            .save(path, format, doc, composite, cache, options);
    }

    /// Collects finished file jobs.
    fn collect(&mut self, ctx: &mut Ctx<'_>) {
        for done in self.files.poll() {
            match done {
                Done::Opened { path, result } => match result {
                    Ok(decoded) => {
                        let image = Image::opened(&path, decoded);
                        let (w, h) = (image.doc().width(), image.doc().height());
                        self.open_image(image);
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

    /// Quits: with hot exit, at once, keeping every image for next time; otherwise asking
    /// about each with unsaved changes in turn.
    fn quit(&mut self, ctx: &mut Ctx<'_>) {
        if self.prompt.is_some() {
            return;
        }
        if self.hot_exit.enabled() && !self.quit_asks {
            self.commit_live();
            let mut images = images_mut(&mut self.image, &mut self.tabs);
            let ok = self.hot_exit.write_now(&mut images, self.active);
            if ok {
                ctx.exit();
                return;
            }
            // The session couldn't be written: ask, as without hot exit.
            self.quit_asks = true;
            self.say("Couldn't keep the session for next time", true);
        }
        let next = self
            .tab_images()
            .iter()
            .position(|i| i.modified() && !i.discarded);
        match next {
            Some(i) => {
                self.switch_tab(i);
                self.ask_save_changes(Then::Quit);
            }
            None => ctx.exit(),
        }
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
        // Before the damage is taken: a thumbnail that changed damages the strip.
        self.update_thumbnails();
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
        // The selection's outline, and one being dragged out.
        let doc = self.image.doc();
        let (w, h) = (doc.width(), doc.height());
        let segments = self.outline.segments(doc.selection(), w, h);
        let (dx, dy) = match &self.moving {
            Some(m) if !m.pixels => m.delta,
            _ => (0, 0),
        };
        select::draw_outline(p, &self.view, a.canvas, segments, dx, dy);
        if let Some(d) = &self.selecting {
            let (path, closed) = d.path();
            select::draw_path(p, &self.view, a.canvas, &path, closed);
        }
        // The shape's handles; the text's box, selection and caret.
        if let Some(e) = &self.shape {
            let hs = p.px(7.0).max(5);
            p.list.push_clip(a.canvas);
            for (_, (u, v)) in e.handles() {
                let (sx, sy) = self.view.to_screen(f64::from(u), f64::from(v));
                let r = Rect::new(
                    sx.round() as i32 - hs / 2,
                    sy.round() as i32 - hs / 2,
                    hs,
                    hs,
                );
                p.rect(r, Color::rgb(0x000000));
                p.rect(
                    Rect::new(r.x + 1, r.y + 1, r.w - 2, r.h - 2),
                    Color::rgb(0xFFFFFF),
                );
            }
            p.list.pop_clip();
        }
        if let Some(t) = &self.text {
            let to_screen = |r: sumi_image::Rect| {
                let (x0, y0) = self.view.to_screen(f64::from(r.x), f64::from(r.y));
                let (x1, y1) = self
                    .view
                    .to_screen(f64::from(r.right()), f64::from(r.bottom()));
                Rect::new(
                    x0.round() as i32,
                    y0.round() as i32,
                    (x1 - x0).round() as i32,
                    (y1 - y0).round() as i32,
                )
            };
            p.list.push_clip(a.canvas);
            for r in t.selection_rects(&p.text) {
                p.rect(to_screen(r), Color::rgba(0x3388FF, 0x60));
            }
            let b = t.bounds(&mut p.text);
            let pts: Vec<(f32, f32)> = vec![
                (b.x as f32 - 2.0, b.y as f32 - 2.0),
                (b.right() as f32 + 2.0, b.y as f32 - 2.0),
                (b.right() as f32 + 2.0, b.bottom() as f32 + 2.0),
                (b.x as f32 - 2.0, b.bottom() as f32 + 2.0),
            ];
            p.list.pop_clip();
            select::draw_path(p, &self.view, a.canvas, &pts, true);
            let ((cx, cy), lh) = t.caret(&p.text);
            let (sx, sy) = self.view.to_screen(f64::from(cx), f64::from(cy));
            let h = (f64::from(lh) * self.view.zoom).round() as i32;
            p.list.push_clip(a.canvas);
            p.rect(
                Rect::new(sx.round() as i32, sy.round() as i32, p.px(2.0).max(1), h),
                p.theme.accent,
            );
            p.list.pop_clip();
        }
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
        let titles: Vec<(String, bool)> = self
            .tab_images()
            .iter()
            .map(|i| (i.name.clone(), i.modified()))
            .collect();
        let infos: Vec<TabInfo<'_>> = titles
            .iter()
            .zip(&self.thumbs)
            .map(|((title, modified), thumb)| TabInfo {
                title,
                modified: *modified,
                thumbnail: thumb.map(|(_, id, w, h)| (id, w, h)),
            })
            .collect();
        let p = &mut self.painter;
        self.tab_strip.draw(p, a.tabs, &infos, self.active);
        if !a.clipboard_button.is_empty() {
            button(
                p,
                a.clipboard_button,
                NEW_FROM_CLIPBOARD,
                false,
                false,
                false,
            );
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
        let status = Rect::new(
            a.status.x,
            a.status.y,
            a.status.w - a.resize_button.w,
            a.status.h,
        );
        p.list.push_clip(status);
        self.status = status_bar(p, status, &left, message, &items);
        p.list.pop_clip();
        button(p, a.resize_button, "Resize Canvas…", false, false, false);
        let window = Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32);
        if let Some(d) = &mut self.color_dialog {
            d.draw(p, window, now);
        }
        if let Some(d) = &mut self.resize_dialog {
            d.draw(p, window, now);
        }
        if let Some((prompt, _)) = &mut self.prompt {
            prompt.draw(p, window);
        }
    }

    /// Remakes the thumbnails of tabs whose image changed: the composite, sampled down to
    /// the thumbnail's size (a few hundred pixels: the UI thread can afford it).
    fn update_thumbnails(&mut self) {
        let side = (THUMBNAIL * self.scale).round().max(4.0) as usize;
        for i in 0..self.tabs.len() {
            let image = match &self.tabs[i] {
                Some(t) => &t.image,
                None => &self.image,
            };
            let version = image.doc().version();
            if self.thumbs[i].is_some_and(|(v, ..)| v == version) {
                continue;
            }
            let tiles = image.composite.tiles();
            let (w, h) = (tiles.width() as f64, tiles.height() as f64);
            let scale = (side as f64 / w).min(side as f64 / h);
            let (tw, th) = (
                ((w * scale).round() as usize).max(1),
                ((h * scale).round() as usize).max(1),
            );
            let mut data = vec![0u8; tw * th * 4];
            for y in 0..th {
                for x in 0..tw {
                    let px = tiles.pixel(
                        ((x as f64 + 0.5) / scale) as i64,
                        ((y as f64 + 0.5) / scale) as i64,
                    );
                    data[(y * tw + x) * 4..][..4].copy_from_slice(&[
                        px.r(),
                        px.g(),
                        px.b(),
                        px.a(),
                    ]);
                }
            }
            let bitmap = Bitmap {
                width: tw as u32,
                height: th as u32,
                format: ImageFormat::Rgba,
                data,
            };
            let id = match self.thumbs[i] {
                Some((_, id, ..)) => {
                    self.painter.images.replace(id, bitmap);
                    id
                }
                None => self.painter.images.insert(bitmap),
            };
            self.thumbs[i] = Some((version, id, tw as i32, th as i32));
            self.damage.add(self.areas.tabs);
        }
    }

    fn pixel_under_pointer(&self) -> Option<(u32, u32)> {
        self.pixel_under(self.pointer)
    }

    // --- Accessibility -----------------------------------------------------------------

    pub fn access_tree(&mut self) -> TreeUpdate {
        let mut tree = AccessTree::new();
        let mut children = vec![self.tab_strip.access(&mut tree)];
        if !self.areas.clipboard_button.is_empty() {
            children.push(tree.push(
                Part::App(parts::NEW_FROM_CLIPBOARD, 0),
                access::clickable(
                    Role::Button,
                    NEW_FROM_CLIPBOARD,
                    self.areas.clipboard_button,
                ),
            ));
        }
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
        children.push(tree.push(
            Part::App(parts::RESIZE_CANVAS, 0),
            access::clickable(Role::Button, "Resize Canvas", self.areas.resize_button),
        ));
        if let Some(d) = &mut self.color_dialog {
            children.push(d.access(&mut self.painter, &mut tree));
            focus = d.access_focus();
        }
        if let Some((prompt, _)) = &self.prompt {
            children.push(prompt.access(&mut tree));
            focus = prompt.access_focus();
        }
        if let Some(d) = &mut self.resize_dialog
            && self.prompt.is_none()
        {
            children.push(d.access(&mut self.painter, &mut tree));
            focus = d.focus();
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
        if let Some(d) = &mut self.resize_dialog {
            let e = d.access_action(part, request, now);
            self.resize_event(e);
            return;
        }
        if part == Part::App(parts::NEW_FROM_CLIPBOARD, 0) && request.action == Action::Click {
            self.new_from_clipboard(ctx.clipboard_image());
        } else if part == Part::App(parts::RESIZE_CANVAS, 0) && request.action == Action::Click {
            self.open_resize(now);
        } else if let Some(e) = self.tab_strip.access_action(part, request) {
            self.tab_event(e);
        } else if let Some(e) = self.toolbox.access_action(part, request) {
            self.toolbox_event(e, now);
        } else if let Some(e) = self.options_bar.access_action(part, request) {
            self.settings.apply(self.tool, e);
            self.refresh_live();
            self.damage.add(self.areas.options);
        }
    }
}

/// Every tab's image, the one in view (`image`) included, by index.
fn images_mut<'a>(image: &'a mut Image, tabs: &'a mut [Option<Tab>]) -> Vec<&'a mut Image> {
    let mut active = Some(image);
    tabs.iter_mut()
        .map(|slot| match slot {
            Some(t) => &mut t.image,
            None => active.take().expect("one slot is the image in view"),
        })
        .collect()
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
        let (_, button) = tree
            .nodes
            .iter()
            .find(|(id, _)| *id == Part::App(parts::NEW_FROM_CLIPBOARD, 0).id())
            .unwrap();
        assert_eq!(button.role(), Role::Button);
        assert_eq!(button.label(), Some("New from Clipboard"));
        assert!(button.supports_action(Action::Click));
        assert_eq!(
            button.bounds(),
            Some(fude_kit::bounds(app.areas.clipboard_button))
        );
        assert_eq!(app.areas.tabs.right(), app.areas.clipboard_button.x);
    }

    #[test]
    fn new_from_clipboard_keeps_pixels_and_only_reuses_the_blank_tab() {
        let mut app = Sumi::new(Image::blank(800, 600, Px::WHITE));
        app.layout(640, 480, 1.0);
        app.new_from_clipboard(Some((2, 1, vec![255, 0, 0, 128, 0, 0, 0, 0])));
        assert_eq!((app.tabs.len(), app.active), (1, 0));
        assert_eq!(app.view.image, (2, 1));
        assert!(app.image.modified());
        assert!(app.image.path.is_none());
        assert!(!app.image.history.can_undo());
        assert!(app.floating.is_none());

        app.new_from_clipboard(Some((1, 1, vec![0, 0, 0, 255])));
        assert_eq!((app.tabs.len(), app.active), (2, 1));
        assert_eq!(app.image.doc().pixel(0, 0), Px::BLACK);
        app.switch_tab(0);
        assert_eq!(
            app.image.doc().pixel(0, 0),
            Px::from_straight(255, 0, 0, 128)
        );
        assert_eq!(app.image.doc().pixel(1, 0), Px::TRANSPARENT);
    }

    #[test]
    fn new_from_clipboard_only_commits_live_text_on_success() {
        let mut app = Sumi::new(Image::blank(100, 80, Px::WHITE));
        let mut text = TextEdit::new((0.0, 0.0), 16.0, false, true, Px::BLACK, app.image.doc());
        text.paste("Hello", Instant::now());
        app.text = Some(text);
        for invalid in [None, Some((0, 1, vec![])), Some((u32::MAX, 2, vec![0; 4]))] {
            app.new_from_clipboard(invalid);
            assert!(app.message.as_ref().unwrap().0.error);
            assert_eq!(app.tabs.len(), 1);
            assert!(app.text.is_some());
            assert!(!app.image.modified());
        }

        app.new_from_clipboard(Some((1, 1, vec![0; 4])));
        assert!(app.text.is_none());
        assert_eq!((app.tabs.len(), app.active), (2, 1));
        app.switch_tab(0);
        assert!(app.image.history.can_undo());
        assert_eq!(app.view.image, (100, 80));
    }

    #[test]
    fn resize_updates_the_view_and_saved_pixels_through_undo_and_redo() {
        use sumi_image::Anchor::{End, Start};
        let mut app = Sumi::new(Image::blank(130, 75, Px::BLACK));
        app.layout(640, 480, 1.0);
        app.open_resize(Instant::now());
        app.resize_event(ResizeEvent::Apply(130, 75, End, End));
        assert!(!app.image.modified());
        app.open_resize(Instant::now());
        app.resize_event(ResizeEvent::Apply(140, 64, End, Start));
        let saved = sumi_codec::encode(
            app.image.composite.tiles(),
            app.image.doc().metadata(),
            Format::Png,
            &EncodeOptions::default(),
        )
        .unwrap();
        let opened = sumi_codec::decode(&saved, sumi_codec::Limits::default())
            .unwrap()
            .document;
        assert_eq!((opened.width(), opened.height()), (140, 64));
        assert_eq!(opened.pixel(9, 63), Px::TRANSPARENT);
        assert_eq!(opened.pixel(10, 63), Px::BLACK);
        assert_eq!(app.view.image, (140, 64));
        app.undo(false);
        assert_eq!(app.view.image, (130, 75));
        assert_eq!(app.image.composite.tiles().pixel(9, 74), Px::BLACK);
        app.undo(true);
        assert_eq!(app.view.image, (140, 64));
        assert_eq!(app.image.composite.tiles().pixel(9, 63), Px::TRANSPARENT);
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
