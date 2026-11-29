//! sumi 墨: a fast, uncomplicated paint program.

// Release builds on Windows are GUI apps (no console window). Output still reaches
// inherited pipes, which is what `cargo xtask bench-startup` uses.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod args;
mod bench_brush;
mod bench_canvas;
mod bench_save;
mod config;
mod demo;
mod files;
mod floating;
mod hot_exit;
mod jobs;
mod paint;
mod select;
mod session;
mod shapes;
mod text;
mod tools;

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use app::Sumi;
use args::{Args, Mode, USAGE};
use bench_canvas::CanvasBench;
use files::Image;
use fude_platform::{App, Canvas, Ctx, Event, StartupMark, WindowOptions};
use sumi_image::Px;

fn main() -> ExitCode {
    let started = Instant::now();
    let args = match args::parse(std::env::args_os().skip(1)) {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("sumi: {msg}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let result = match &args.mode {
        Mode::Help => {
            println!("{USAGE}");
            Ok(())
        }
        Mode::Version => {
            println!("sumi {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Mode::Window => run_window(&args, started),
        Mode::Screenshot(path) => screenshot(&args, path),
        Mode::BenchCanvas if args.headless => bench_canvas::headless(&args),
        Mode::BenchCanvas => bench_canvas::window(&args),
        Mode::BenchBrush => bench_brush::run(&args),
        Mode::BenchSave => bench_save::run(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("sumi: {msg}");
            ExitCode::FAILURE
        }
    }
}

/// What a launch opens: the file given, the generated image for `--demo`, otherwise a
/// blank white canvas the size of a 1080p screen, as MS Paint opens.
fn initial_image(args: &Args) -> Result<Image, String> {
    if let Some(path) = args.files.first() {
        let decoded = files::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        return Ok(Image::opened(path, decoded));
    }
    Ok(if args.demo {
        Image::new("Demo", demo::document())
    } else {
        Image::blank(1920, 1080, Px::WHITE)
    })
}

pub struct Window {
    pub app: Sumi,
    pub startup: Option<StartupBench>,
    pub canvas_bench: Option<CanvasBench>,
    /// When the last frame was presented, for the canvas benchmark.
    presented: Option<Instant>,
}

impl Window {
    pub fn new(app: Sumi) -> Window {
        Window {
            app,
            startup: None,
            canvas_bench: None,
            presented: None,
        }
    }
}

/// Startup milestones, printed as `sumi-bench ...` lines for `cargo xtask bench-startup`.
pub struct StartupBench {
    started: Instant,
    marks: Vec<(&'static str, Duration)>,
    first_frame: Option<app::FrameTiming>,
}

impl StartupBench {
    fn mark(&mut self, name: &'static str) {
        self.marks.push((name, self.started.elapsed()));
    }

    fn report(&self) {
        for (name, at) in &self.marks {
            println!("sumi-bench mark {name} {:.3}", at.as_secs_f64() * 1000.0);
        }
        if let Some(t) = self.first_frame {
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            println!("sumi-bench first-frame-canvas {:.3}", ms(t.canvas));
            println!("sumi-bench first-frame-ui {:.3}", ms(t.chrome));
        }
        if let Some(m) = fude_platform::memory_usage() {
            println!("sumi-bench rss-bytes {}", m.rss);
            println!("sumi-bench peak-rss-bytes {}", m.peak_rss);
        }
    }
}

fn run_window(args: &Args, started: Instant) -> Result<(), String> {
    let mut startup = args.bench_startup.then(|| StartupBench {
        started,
        marks: vec![],
        first_frame: None,
    });
    let (config, problems) = config::Config::load();
    let mut app = Sumi::new(Image::blank(1920, 1080, Px::WHITE));
    app.history_budget = config.history_mb << 20;
    app.image.history.set_budget(app.history_budget);
    // The session, unless measuring startup or another sumi has it.
    if config.hot_exit && !args.bench_startup && !args.demo {
        app.hot_exit = hot_exit::HotExit::new(config::state_dir());
        if let Some(state) = app.hot_exit.state.clone() {
            let (images, active, problems) = hot_exit::restore(&state);
            app.restore_tabs(images, active);
            if let Some(p) = problems.first() {
                app.say_now(p);
            }
        }
    }
    if args.demo || !args.files.is_empty() {
        let image = initial_image(args)?;
        app.open_image(image);
        for path in args.files.iter().skip(1) {
            let decoded = files::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            app.open_image(Image::opened(path, decoded));
        }
    }
    if let Some(p) = problems.first() {
        app.say_now(p);
    }
    if let Some(b) = &mut startup {
        b.mark("image-ready");
    }
    let (width, height) = if args.sized {
        let scale = f64::from(args.scale);
        (
            f64::from(args.size.0) / scale,
            f64::from(args.size.1) / scale,
        )
    } else {
        (1280.0, 800.0)
    };
    let options = WindowOptions {
        title: app.window_title(),
        width,
        height,
    };
    let mut window = Window::new(app);
    window.startup = startup;
    fude_platform::run(options, window).map_err(|e| e.to_string())
}

impl App for Window {
    fn startup_mark(&mut self, mark: StartupMark) {
        if let Some(b) = &mut self.startup {
            b.mark(match mark {
                StartupMark::EventLoopCreated => "event-loop",
                StartupMark::WindowCreated => "window",
                StartupMark::SurfaceCreated => "surface",
            });
        }
    }

    fn event(&mut self, ctx: &mut Ctx<'_>, event: Event) {
        // A bug in a command shouldn't take the image down with it: report it and keep
        // going (ARCHITECTURE.md, "Never losing work").
        let app = &mut self.app;
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| app.event(ctx, event)));
        if let Err(payload) = result {
            eprintln!("sumi: {}", panic_message(payload.as_ref()));
        }
    }

    fn draw(&mut self, canvas: &mut Canvas<'_>, scale: f32) {
        self.draw_damaged(canvas, scale, 0);
    }

    fn draw_damaged(
        &mut self,
        canvas: &mut Canvas<'_>,
        scale: f32,
        age: u8,
    ) -> Option<Vec<fude_platform::Rect>> {
        // As for events: a bug in drawing costs a frame, not the image.
        let app = &mut self.app;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            app.draw_damaged(canvas, scale, age)
        }));
        if let Some(b) = &mut self.startup {
            b.mark("first-draw");
            b.first_frame = Some(self.app.timing);
        }
        match result {
            Ok(damage) => damage,
            Err(payload) => {
                eprintln!("sumi: drawing: {}", panic_message(payload.as_ref()));
                None
            }
        }
    }

    fn access_tree(&mut self) -> fude_platform::accesskit::TreeUpdate {
        let app = &mut self.app;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| app.access_tree()));
        result.unwrap_or_else(|payload| {
            eprintln!("sumi: accessibility: {}", panic_message(payload.as_ref()));
            let mut tree = fude_kit::AccessTree::new();
            let mut window =
                fude_platform::accesskit::Node::new(fude_platform::accesskit::Role::Window);
            window.set_label(self.app.window_title());
            tree.push(fude_kit::Part::Window, window);
            tree.finish(fude_kit::Part::Window)
        })
    }

    fn presented(&mut self, ctx: &mut Ctx<'_>) {
        if let Some(b) = &mut self.startup {
            b.mark("first-present");
            b.report();
            ctx.exit();
        }
        if let Some(bench) = &mut self.canvas_bench {
            // Presenting can return before the frame is shown (X11 copies it later), and
            // then the next frame waits for its buffer: so the whole interval from one
            // frame presented to the next counts, less the drawing in it.
            let now = Instant::now();
            let interval = self.presented.map(|t| now - t).unwrap_or_default();
            self.presented = Some(now);
            let t = self.app.timing;
            let present = interval.saturating_sub(t.canvas + t.chrome);
            if bench.frame_done(&mut self.app, present) {
                bench.report();
                ctx.exit();
            } else {
                ctx.request_redraw();
            }
        }
    }
}

/// What a panic said.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown error".to_owned())
}

fn screenshot(args: &Args, path: &Path) -> Result<(), String> {
    let mut app = Sumi::new(initial_image(args)?);
    let (w, h) = args.size;
    let mut pixels = vec![0u32; w as usize * h as usize];
    app.layout(w, h, args.scale);
    if let Some(zoom) = args.zoom {
        app.view.zoom = zoom;
        app.view.center();
    }
    app.draw(
        &mut Canvas::new(&mut pixels, w as usize, h as usize),
        args.scale,
    );
    let png = fude_render::png::encode_rgb(w, h, &pixels);
    std::fs::write(path, png).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("wrote {} ({w}x{h} @{}x)", path.display(), args.scale);
    Ok(())
}
