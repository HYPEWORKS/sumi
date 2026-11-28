//! `--bench-brush`: the painting budget (ARCHITECTURE.md, "Performance budgets"): pointer
//! move → frame submitted in under 4 ms of sumi's own work, at 4K over 10 layers.
//!
//! A scripted stroke over the generated 10-layer document at 100%, without a window: each
//! step is a pointer move (the stroke paints up to it, the touched tiles are merged and
//! recomposited with their mips) and a frame drawing only what changed, as the window
//! does when the platform keeps the last frame.

use std::time::{Duration, Instant};

use fude_platform::Canvas;
use sumi_image::Px;

use crate::app::Sumi;
use crate::args::Args;
use crate::demo;
use crate::files::Image;
use crate::paint::Painting;
use crate::tools::ToolKind;

/// Pointer samples in the stroke: a wave across the screen, 6 pixels apart (a quick
/// stroke at 120 Hz).
const STEPS: usize = 400;

pub fn run(args: &Args) -> Result<(), String> {
    let mut app = Sumi::new(Image::new("Benchmark", demo::document()));
    let (w, h) = args.size;
    let mut pixels = vec![0u32; w as usize * h as usize];
    app.layout(w, h, args.scale);
    app.view.zoom = 1.0;
    app.view.center();
    let mut canvas = Canvas::new(&mut pixels, w as usize, h as usize);
    app.draw(&mut canvas, args.scale);
    let area = app.view.area;
    let size = 40.0;
    app.settings.brush.size = size;
    app.settings.brush.hardness = 0.6;
    app.settings.brush.opacity = 0.8;
    let at = |i: usize| {
        let t = i as f32 / STEPS as f32;
        let x = area.x as f32 + 40.0 + t * (area.w as f32 - 80.0);
        let y = area.y as f32 + area.h as f32 / 2.0 + (t * 25.0).sin() * area.h as f32 * 0.3;
        (x, y)
    };
    let (x, y) = at(0);
    let start = app.image_point(x, y);
    let (mut painting, changed) = Painting::begin(
        &mut app.image,
        ToolKind::Brush,
        &app.settings,
        Px::opaque(0xE2553F),
        start,
        None,
    )
    .map_err(str::to_owned)?;
    app.damage_image(&changed);
    app.draw_damaged(&mut canvas, args.scale, 1);
    let mut moves = Vec::with_capacity(STEPS);
    let mut paint = Vec::with_capacity(STEPS);
    let mut drawn = Vec::with_capacity(STEPS);
    let mut pixels_drawn = 0u64;
    for i in 1..STEPS {
        let (x, y) = at(i);
        let t0 = Instant::now();
        let p = app.image_point(x, y);
        let changed = painting.to(&mut app.image, p);
        app.damage_image(&changed);
        let t1 = Instant::now();
        if let Some(regions) = app.draw_damaged(&mut canvas, args.scale, 1) {
            pixels_drawn += regions
                .iter()
                .map(|r| (r.w.max(0) * r.h.max(0)) as u64)
                .sum::<u64>();
        }
        let t2 = Instant::now();
        paint.push(t1 - t0);
        drawn.push(t2 - t1);
        moves.push(t2 - t0);
    }
    let (_, _) = painting.end(&mut app.image);
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let stat = |v: &mut Vec<Duration>| {
        v.sort();
        let n = v.len();
        format!(
            "median {:.2}  p99 {:.2}  max {:.2} ms",
            ms(v[n / 2]),
            ms(v[n * 99 / 100]),
            ms(v[n - 1])
        )
    };
    println!(
        "sumi brush benchmark: {w}x{h} @{}x, {}-layer {}x{} image at 100%, {size} px brush, {} pointer moves",
        args.scale,
        app.image.doc().layers().len(),
        demo::WIDTH,
        demo::HEIGHT,
        STEPS - 1
    );
    println!("  paint + recomposite: {}", stat(&mut paint));
    println!("  draw the damage:     {}", stat(&mut drawn));
    println!("  pointer → frame:     {}", stat(&mut moves));
    println!(
        "  {:.0} pixels redrawn per frame on average",
        pixels_drawn as f64 / (STEPS - 1) as f64
    );
    let over = moves
        .iter()
        .filter(|d| **d > Duration::from_millis(4))
        .count();
    println!("  {over} of {} moves over the 4 ms budget", moves.len());
    Ok(())
}
