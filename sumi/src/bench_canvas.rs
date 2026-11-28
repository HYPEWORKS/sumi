//! `--bench-canvas`: phase 0's go/no-go on presenting the canvas from the CPU
//! (ARCHITECTURE.md, "Phase 0 go/no-go").
//!
//! Pans and zooms the generated 24 MP image: panning at 100%, a zoom from fit to 400%
//! and back, and panning at 40% (blending two mip levels). Each frame is timed in three
//! parts: sampling the canvas, drawing the UI over it, and presenting (in a window). The
//! split says what to do about a platform that misses 120 Hz: parallelize the sampler
//! further if drawing is the problem, build a GPU presenter if presenting is.

use std::time::{Duration, Instant};

use fude_platform::{Canvas, WindowOptions};

use crate::app::Sumi;
use crate::args::Args;
use crate::files::Image;
use crate::{Window, demo};

/// A 120 Hz frame.
const BUDGET: Duration = Duration::from_micros(8333);

/// One frame of the script: the view to draw, and what part of the run it belongs to.
#[derive(Clone, Copy, Debug)]
struct Step {
    part: usize,
    zoom: f64,
    /// The canvas point at the viewport's center.
    center: (f64, f64),
}

const PARTS: [&str; 3] = ["pan at 100%", "zoom fit ↔ 400%", "pan at 40%"];

fn script(fit: f64) -> Vec<Step> {
    let (w, h) = (f64::from(demo::WIDTH), f64::from(demo::HEIGHT));
    let mut steps = Vec::new();
    for i in 0..120 {
        let t = f64::from(i);
        steps.push(Step {
            part: 0,
            zoom: 1.0,
            center: (w * 0.3 + t * 17.0, h * 0.35 + t * 11.0),
        });
    }
    for i in 0..120 {
        // Geometric from fit up to 400% over 60 frames, then back down.
        let k = if i < 60 { i } else { 119 - i };
        let zoom = fit * (4.0 / fit).powf(f64::from(k) / 59.0);
        steps.push(Step {
            part: 1,
            zoom,
            center: (w * 0.55, h * 0.5),
        });
    }
    for i in 0..120 {
        let t = f64::from(i);
        steps.push(Step {
            part: 2,
            zoom: 0.4,
            center: (w * 0.25 + t * 29.0, h * 0.4 + t * 9.0),
        });
    }
    steps
}

#[derive(Default)]
struct Times {
    canvas: Vec<Duration>,
    chrome: Vec<Duration>,
    present: Vec<Duration>,
}

pub struct CanvasBench {
    steps: Vec<Step>,
    next: usize,
    times: Vec<Times>,
    size: (u32, u32),
    scale: f32,
    window: bool,
    /// Frames before measuring: the first frames fault pages in and warm caches.
    warmup: usize,
    /// The size frames were drawn at (a window can come out smaller than asked).
    drawn_at: (u32, u32),
}

impl CanvasBench {
    fn new(app: &mut Sumi, size: (u32, u32), scale: f32, window: bool) -> CanvasBench {
        app.layout(size.0, size.1, scale);
        let steps = script(app.view.fit_zoom());
        let bench = CanvasBench {
            steps,
            next: 0,
            times: (0..PARTS.len()).map(|_| Times::default()).collect(),
            size,
            scale,
            window,
            warmup: 10,
            drawn_at: size,
        };
        bench.apply(app);
        bench
    }

    /// Sets the view for the next frame.
    fn apply(&self, app: &mut Sumi) {
        let step = self.steps[self.next.min(self.steps.len() - 1)];
        let a = app.view.area;
        app.view.zoom = step.zoom;
        app.view.scroll = (
            step.center.0 - f64::from(a.w) / 2.0 / step.zoom,
            step.center.1 - f64::from(a.h) / 2.0 / step.zoom,
        );
    }

    /// Records the frame just drawn (and presented, in `present`), and sets the view
    /// for the next. True when the script is done.
    pub fn frame_done(&mut self, app: &mut Sumi, present: Duration) -> bool {
        self.drawn_at = app.frame_size();
        if self.warmup > 0 {
            self.warmup -= 1;
            return false;
        }
        let part = self.steps[self.next].part;
        let t = &mut self.times[part];
        t.canvas.push(app.timing.canvas);
        t.chrome.push(app.timing.chrome);
        t.present.push(present);
        self.next += 1;
        if self.next == self.steps.len() {
            return true;
        }
        self.apply(app);
        false
    }

    pub fn report(&mut self) {
        let (w, h) = self.drawn_at;
        if self.drawn_at != self.size {
            println!(
                "(asked for {}x{}, the window is {w}x{h})",
                self.size.0, self.size.1
            );
        }
        let threads = sumi_ops::par::threads();
        println!(
            "sumi canvas benchmark: {w}x{h} @{}x, {}x{} image, {threads} threads{}",
            self.scale,
            demo::WIDTH,
            demo::HEIGHT,
            if self.window {
                ""
            } else {
                ", without a window"
            }
        );
        println!("  median / p99 ms        canvas         UI    present      frame");
        let mut all = Times::default();
        for (name, t) in PARTS.iter().zip(&mut self.times) {
            all.canvas.extend(&t.canvas);
            all.chrome.extend(&t.chrome);
            all.present.extend(&t.present);
            line(name, t, self.window);
        }
        line("all", &mut all, self.window);
        let frames = totals(&all);
        let missed = frames.iter().filter(|&&f| f > BUDGET).count();
        println!("  {missed} of {} frames over 8.3 ms (120 Hz)", frames.len());
    }
}

fn totals(t: &Times) -> Vec<Duration> {
    t.canvas
        .iter()
        .zip(&t.chrome)
        .zip(&t.present)
        .map(|((a, b), c)| *a + *b + *c)
        .collect()
}

fn line(name: &str, t: &mut Times, window: bool) {
    let mut frames = totals(t);
    let stat = |v: &mut Vec<Duration>| {
        v.sort();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let n = v.len();
        format!(
            "{:>5.2} {:>5.2}",
            ms(v[n / 2]),
            ms(v[(n * 99 / 100).min(n - 1)])
        )
    };
    let present = if window {
        stat(&mut t.present)
    } else {
        "    -     -".to_owned()
    };
    println!(
        "  {name:<18} {}  {}  {present}  {}",
        stat(&mut t.canvas),
        stat(&mut t.chrome),
        stat(&mut frames)
    );
}

fn bench_app() -> Sumi {
    let started = Instant::now();
    let doc = demo::document();
    let generated = started.elapsed();
    let image = Image::new("Benchmark", doc);
    let c = &image.composite;
    let layer_bytes: usize = image
        .doc()
        .layers()
        .iter()
        .map(|l| l.tiles.pixel_bytes())
        .sum();
    eprintln!(
        "generated {} layers in {:.0} ms, composited them and built mips in {:.0} ms ({:.1} MB of layer pixels, {:.1} MB composite, {:.1} MB of mips)",
        image.doc().layers().len(),
        generated.as_secs_f64() * 1000.0,
        (started.elapsed() - generated).as_secs_f64() * 1000.0,
        layer_bytes as f64 / 1e6,
        c.tiles().pixel_bytes() as f64 / 1e6,
        c.mips().bytes() as f64 / 1e6,
    );
    Sumi::new(image)
}

/// Without a window: sampling and the UI only.
pub fn headless(args: &Args) -> Result<(), String> {
    let mut app = bench_app();
    let (w, h) = args.size;
    let mut pixels = vec![0u32; w as usize * h as usize];
    let mut bench = CanvasBench::new(&mut app, args.size, args.scale, false);
    loop {
        app.draw(
            &mut Canvas::new(&mut pixels, w as usize, h as usize),
            args.scale,
        );
        if bench.frame_done(&mut app, Duration::ZERO) {
            break;
        }
    }
    bench.report();
    Ok(())
}

/// In a window of `--size`: sampling, the UI and presenting.
pub fn window(args: &Args) -> Result<(), String> {
    let mut app = bench_app();
    let (w, h) = args.size;
    let options = WindowOptions {
        title: "sumi canvas benchmark".to_owned(),
        width: f64::from(w) / f64::from(args.scale),
        height: f64::from(h) / f64::from(args.scale),
    };
    let bench = CanvasBench::new(&mut app, args.size, args.scale, true);
    let mut window = Window::new(app);
    window.canvas_bench = Some(bench);
    fude_platform::run(options, window).map_err(|e| e.to_string())
}
