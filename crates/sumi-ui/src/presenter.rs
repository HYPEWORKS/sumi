//! The canvas presenter: draws the flattened image's tiles at the view's transform.
//!
//! [`CanvasPresenter`] is the seam between the canvas and whatever shows it. The CPU
//! presenter samples tiles straight into the frame's pixels, before the UI's draw list is
//! rasterized over them: nearest neighbor at or above 100% (with a pixel grid from 800%),
//! trilinear from the mips below. The transparency checkerboard is generated, not
//! stored. Bands of rows are sampled in parallel. (`ARCHITECTURE.md`, "Rendering".)

use fude_render::{Canvas, Rect};
use sumi_image::{MIP_LEVELS, MipGrid, Px, Row, TileGrid, level_size, scale};
use sumi_ops::par;

use crate::view::CanvasView;

/// How the canvas and what's around it look. Colors are `0x00RRGGBB`.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasStyle {
    /// Around the image: a neutral gray in both themes, so colors are judged against the
    /// same background.
    pub surround: u32,
    /// The transparency checkerboard: square size in logical pixels, and its colors.
    pub checker_size: f32,
    pub checker_light: u32,
    pub checker_dark: u32,
    /// The pixel grid shows from this zoom on, in this color and opacity.
    pub grid_from: f64,
    pub grid: u32,
    pub grid_alpha: u8,
    /// Blend two mip levels below 100% (trilinear), so zooming out has no visible steps
    /// as the level changes; otherwise sample the nearest larger level (bilinear).
    pub trilinear: bool,
}

impl Default for CanvasStyle {
    fn default() -> Self {
        CanvasStyle {
            surround: 0x76_7676,
            checker_size: 8.0,
            checker_light: 0xFF_FFFF,
            checker_dark: 0xCC_CCCC,
            grid_from: 8.0,
            grid: 0x80_8080,
            grid_alpha: 0x60,
            trilinear: true,
        }
    }
}

/// The flattened image to draw, with its tiles' mip chains.
#[derive(Clone, Copy)]
pub struct CanvasImage<'a> {
    pub tiles: &'a TileGrid,
    pub mips: &'a MipGrid,
}

/// Draws the canvas at a view.
pub trait CanvasPresenter {
    /// Draws the viewport (`view.area`) into `canvas`, touching only pixels in `damage`.
    /// `scale` is the window's scale factor, for sizes in logical pixels.
    fn draw(
        &mut self,
        image: CanvasImage<'_>,
        view: &CanvasView,
        canvas: &mut Canvas<'_>,
        damage: Rect,
        scale: f32,
    );
}

/// Samples the canvas on the CPU, on every core.
pub struct CpuPresenter {
    pub style: CanvasStyle,
    /// Threads to sample with (1 draws on the calling thread alone).
    pub threads: usize,
    /// The checkerboard's two row patterns, kept between frames.
    checker: [Vec<u32>; 2],
}

impl CpuPresenter {
    pub fn new(style: CanvasStyle) -> CpuPresenter {
        CpuPresenter {
            style,
            threads: par::threads(),
            checker: [Vec::new(), Vec::new()],
        }
    }
}

/// How screen pixels are sampled from the image.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Filter {
    /// Zoomed in (or at 100%): one canvas pixel each.
    Nearest,
    /// Zoomed out: bilinear from `level`, blended with the next level by `blend` / 256.
    Mip { level: usize, blend: u32 },
}

fn filter_for(zoom: f64, trilinear: bool) -> Filter {
    if zoom >= 1.0 - 1e-9 {
        return Filter::Nearest;
    }
    let f = (1.0 / zoom).log2().max(0.0);
    let level = (f.floor() as usize).min(MIP_LEVELS);
    let blend = if trilinear && level < MIP_LEVELS {
        ((f - level as f64) * 256.0) as u32
    } else {
        0
    };
    Filter::Mip {
        level,
        blend: blend.min(255),
    }
}

/// What every band of a frame shares.
struct Frame<'a> {
    image: CanvasImage<'a>,
    view: &'a CanvasView,
    width: usize,
    region: Rect,
    /// The screen columns whose centers are on the image, within the region.
    inside: (i32, i32),
    /// The image's top-left on screen, where the checkerboard starts.
    origin: (i32, i32),
    filter: Filter,
    checker: [&'a [u32]; 2],
    checker_size: i32,
    surround: u32,
    grid: Option<(u32, u32)>,
    /// Per mip level used, the image columns at that level the inside columns sample.
    columns: [(usize, usize); MIP_LEVELS + 1],
    /// Zoomed out, the horizontal taps of the filter's level and the next.
    taps: [Taps; 2],
}

/// A mip level's horizontal taps for the frame's inside columns: for each screen column,
/// the two gathered image columns it blends and the second's weight out of 256. The same
/// for every row, so worked out once a frame.
#[derive(Default)]
struct Taps {
    a: Vec<u32>,
    b: Vec<u32>,
    w: Vec<u32>,
}

impl Taps {
    fn new(view: &CanvasView, level: usize, inside: (i32, i32), cols: (usize, usize)) -> Taps {
        let last = (cols.1 - cols.0) as i64;
        let mut t = Taps::default();
        for x in inside.0..inside.1 {
            let u = level_coord(view.to_canvas(x as f64 + 0.5, 0.0).0, level) - cols.0 as f64;
            let c = u.floor();
            t.w.push((((u - c) * 256.0) as u32).min(255));
            let c = c as i64;
            t.a.push(c.clamp(0, last) as u32);
            t.b.push((c + 1).clamp(0, last) as u32);
        }
        t
    }
}

impl CanvasPresenter for CpuPresenter {
    fn draw(
        &mut self,
        image: CanvasImage<'_>,
        view: &CanvasView,
        canvas: &mut Canvas<'_>,
        damage: Rect,
        scale: f32,
    ) {
        let width = canvas.width();
        let region = view.area.intersect(damage).intersect(canvas.bounds());
        if region.is_empty() {
            return;
        }
        let img = view.image_rect();
        let inside = (
            img.x.clamp(region.x, region.right()),
            img.right().clamp(region.x, region.right()),
        );
        let s = &self.style;
        let checker_size = ((s.checker_size * scale).round() as i32).max(1);
        for (k, pattern) in self.checker.iter_mut().enumerate() {
            pattern.clear();
            pattern.extend((0..width as i32).map(|x| {
                if ((x - img.x).div_euclid(checker_size) + k as i32) % 2 == 0 {
                    s.checker_light
                } else {
                    s.checker_dark
                }
            }));
        }
        let filter = filter_for(view.zoom, s.trilinear);
        let mut columns = [(0, 0); MIP_LEVELS + 1];
        let mut taps = [Taps::default(), Taps::default()];
        if filter == Filter::Nearest {
            columns[0] = nearest_columns(view, inside);
        }
        if let Filter::Mip { level, blend } = filter {
            let levels = if blend > 0 { 2 } else { 1 };
            for (k, t) in taps.iter_mut().enumerate().take(levels) {
                columns[level + k] = mip_columns(view, level + k, inside);
                *t = Taps::new(view, level + k, inside, columns[level + k]);
            }
        }
        let frame = Frame {
            image,
            view,
            width,
            region,
            inside,
            origin: (img.x, img.y),
            filter,
            checker: [&self.checker[0], &self.checker[1]],
            checker_size,
            surround: s.surround,
            grid: (view.zoom >= s.grid_from - 1e-9).then_some((s.grid, u32::from(s.grid_alpha))),
            columns,
            taps,
        };
        let rows =
            &mut canvas.pixels_mut()[region.y as usize * width..region.bottom() as usize * width];
        // Enough rows per band that starting a thread is worth it.
        let bands = self.threads.min((region.h as usize / 32).max(1));
        par::bands(rows, width, bands, |first, band| {
            draw_band(&frame, region.y as usize + first, band);
        });
    }
}

/// The level-`level` image columns sampled by screen columns `inside`, bilinear taps
/// included, clamped to the level's size.
fn mip_columns(view: &CanvasView, level: usize, inside: (i32, i32)) -> (usize, usize) {
    let w = level_width(view.image.0, level) as i64;
    let at = |x: i32| level_coord(view.to_canvas(x as f64 + 0.5, 0.0).0, level).floor() as i64;
    let first = at(inside.0).clamp(0, w - 1);
    let last = (at(inside.1 - 1) + 1).clamp(0, w - 1);
    (first as usize, last.max(first) as usize)
}

/// The image columns under screen columns `inside` (their centers).
fn nearest_columns(view: &CanvasView, inside: (i32, i32)) -> (usize, usize) {
    let w = i64::from(view.image.0);
    let at = |x: i32| view.to_canvas(x as f64 + 0.5, 0.0).0.floor() as i64;
    let first = at(inside.0).clamp(0, w - 1);
    let last = at(inside.1 - 1).clamp(0, w - 1);
    (first as usize, last.max(first) as usize)
}

/// A canvas coordinate in level-`level` pixels, where pixel `c` is centered at `c`.
fn level_coord(u: f64, level: usize) -> f64 {
    u / f64::from(1u32 << level) - 0.5
}

fn level_width(size: u32, level: usize) -> u32 {
    size.div_ceil(1 << level).max(1)
}

/// Rows of the image kept while consecutive screen rows use them: zoomed in, image rows
/// as gathered from the tiles; zoomed out, a level's rows already filtered horizontally
/// (so each screen pixel only blends vertically, and the horizontal work is done once per
/// image row rather than once per screen row).
#[derive(Default)]
struct RowCache {
    slots: Vec<Slot>,
    clock: u64,
    scratch: Vec<u32>,
}

struct Slot {
    level: usize,
    row: usize,
    used: u64,
    data: Vec<u32>,
    /// The row is all this color (as zoomed out, a blank canvas's rows are).
    uniform: Option<u32>,
}

impl RowCache {
    /// Two rows for each of two levels, and two to spare for the next screen row.
    const SLOTS: usize = 6;

    /// The slot holding row `row` of level `level`, made ready without evicting the
    /// slots in `keep`.
    fn ensure(&mut self, frame: &Frame<'_>, level: usize, row: usize, keep: &[usize]) -> usize {
        self.clock += 1;
        if let Some(i) = self
            .slots
            .iter()
            .position(|s| (s.level, s.row) == (level, row))
        {
            self.slots[i].used = self.clock;
            return i;
        }
        let i = if self.slots.len() < Self::SLOTS {
            self.slots.push(Slot {
                level,
                row,
                used: 0,
                data: Vec::new(),
                uniform: None,
            });
            self.slots.len() - 1
        } else {
            (0..Self::SLOTS)
                .filter(|i| !keep.contains(i))
                .min_by_key(|&i| self.slots[i].used)
                .expect("more slots than kept")
        };
        let RowCache { slots, scratch, .. } = self;
        let slot = &mut slots[i];
        (slot.level, slot.row, slot.used) = (level, row, self.clock);
        match frame.filter {
            Filter::Nearest => {
                slot.uniform = gather(
                    frame.image,
                    level,
                    row,
                    frame.columns[level],
                    &mut slot.data,
                );
            }
            Filter::Mip { level: base, .. } => {
                slot.uniform = gather(frame.image, level, row, frame.columns[level], scratch);
                let taps = &frame.taps[level - base];
                slot.data.clear();
                if let Some(px) = slot.uniform {
                    slot.data.resize(taps.w.len(), px);
                    return i;
                }
                slot.data.extend(
                    taps.a
                        .iter()
                        .zip(&taps.b)
                        .zip(&taps.w)
                        .map(|((&a, &b), &w)| lerp(scratch[a as usize], scratch[b as usize], w)),
                );
            }
        }
        i
    }

    fn row(&self, slot: usize) -> &[u32] {
        &self.slots[slot].data
    }

    /// The one color of all these slots' rows, if they have one.
    fn uniform(&self, slots: &[usize]) -> Option<u32> {
        let first = self.slots[slots[0]].uniform?;
        slots
            .iter()
            .all(|&s| self.slots[s].uniform == Some(first))
            .then_some(first)
    }
}

/// A row of one premultiplied color over the checkerboard.
fn fill_row(px: u32, checker: &[u32], out: &mut [u32]) {
    match px >> 24 {
        255 => out.fill(px & 0x00FF_FFFF),
        0 => out.copy_from_slice(checker),
        _ => {
            for (o, &c) in out.iter_mut().zip(checker) {
                *o = over_checker(px, c);
            }
        }
    }
}

/// The two rows of level `level` a screen row at canvas `v` blends, and the second's
/// weight out of 256.
fn rows_at(view: &CanvasView, level: usize, v: f64) -> (usize, usize, u32) {
    let h = i64::from(level_width(view.image.1, level));
    let vl = level_coord(v, level);
    let r = vl.floor();
    let w = (((vl - r) * 256.0) as u32).min(255);
    let r = r as i64;
    (
        r.clamp(0, h - 1) as usize,
        (r + 1).clamp(0, h - 1) as usize,
        w,
    )
}

/// Row `row` of level `level`, columns `cols.0..=cols.1`, into `out`. Returns the row's
/// one color, if every tile it crossed was that color.
fn gather(
    image: CanvasImage<'_>,
    level: usize,
    row: usize,
    cols: (usize, usize),
    out: &mut Vec<u32>,
) -> Option<u32> {
    out.clear();
    let mut uniform = None;
    let mut mixed = false;
    let s = level_size(level);
    let (tr, y) = ((row / s) as u32, row % s);
    let mut c = cols.0;
    while c <= cols.1 {
        let tc = c / s;
        let end = (cols.1 + 1).min((tc + 1) * s);
        let (x0, n) = (c % s, end - c);
        let tile = image.tiles.tile(tc as u32, tr);
        let row = if level == 0 {
            tile.row(y)
        } else if let Some(mip) = image.mips.get(tc as u32, tr) {
            mip.row(level, y)
        } else {
            match tile.row(y << level) {
                Row::Fill(px) => Row::Fill(px),
                // No mips yet: every 2^level-th pixel of the tile itself.
                Row::Pixels(p) => {
                    out.extend((x0..x0 + n).map(|x| p[x << level]));
                    mixed = true;
                    c = end;
                    continue;
                }
            }
        };
        match row {
            Row::Fill(px) => {
                out.extend(std::iter::repeat_n(px.0, n));
                mixed |= uniform.is_some_and(|u| u != px.0);
                uniform = Some(px.0);
            }
            Row::Pixels(p) => {
                out.extend_from_slice(&p[x0..x0 + n]);
                mixed = true;
            }
        }
        c = end;
    }
    if mixed { None } else { uniform }
}

/// Draws screen rows from `first_row`, the band's rows of the frame.
fn draw_band(frame: &Frame<'_>, first_row: usize, band: &mut [u32]) {
    let view = frame.view;
    let w = frame.width;
    let (rx0, rx1) = (frame.region.x as usize, frame.region.right() as usize);
    let (ix0, ix1) = (frame.inside.0 as usize, frame.inside.1 as usize);
    let height = f64::from(view.image.1);
    let mut cache = RowCache::default();
    // The image row and checker phase the previous screen row showed, if it can be
    // copied (nearest neighbor, no grid line).
    let mut previous: Option<(usize, usize)> = None;
    let grid_columns = frame.grid.map(|_| grid_columns(frame)).unwrap_or_default();
    let rows = band.len() / w;
    for i in 0..rows {
        let y = (first_row + i) as i32;
        let v = view.to_canvas(0.0, y as f64 + 0.5).1;
        let row = &mut band[i * w..(i + 1) * w];
        if v < 0.0 || v >= height || ix0 >= ix1 {
            row[rx0..rx1].fill(frame.surround);
            previous = None;
            continue;
        }
        row[rx0..ix0].fill(frame.surround);
        row[ix1..rx1].fill(frame.surround);
        let phase = ((y - frame.origin.1).div_euclid(frame.checker_size) % 2) as usize;
        let checker = &frame.checker[phase][ix0..ix1];
        match frame.filter {
            Filter::Nearest => {
                let vi = v as usize;
                let line_row = frame.grid.is_some() && {
                    let above = view.to_canvas(0.0, y as f64 - 0.5).1;
                    above < 0.0 || above.floor() as usize != vi
                };
                if previous == Some((vi, phase)) && i > 0 {
                    let (done, rest) = band.split_at_mut(i * w);
                    rest[ix0..ix1].copy_from_slice(&done[(i - 1) * w + ix0..(i - 1) * w + ix1]);
                } else {
                    let slot = cache.ensure(frame, 0, vi, &[]);
                    let cols = frame.columns[0].0;
                    let out = &mut band[i * w + ix0..i * w + ix1];
                    match cache.uniform(&[slot]) {
                        Some(px) => fill_row(px, checker, out),
                        None => nearest(frame, cache.row(slot), cols, checker, out),
                    }
                    if let Some((color, alpha)) = frame.grid {
                        let row = &mut band[i * w..(i + 1) * w];
                        for &x in &grid_columns {
                            row[x] = mix(row[x], color, alpha);
                        }
                    }
                }
                let row = &mut band[i * w..(i + 1) * w];
                if line_row && let Some((color, alpha)) = frame.grid {
                    for p in &mut row[ix0..ix1] {
                        *p = mix(*p, color, alpha);
                    }
                }
                previous = (!line_row).then_some((vi, phase));
            }
            Filter::Mip { level, blend } => {
                let out = &mut band[i * w + ix0..i * w + ix1];
                let (r0, r1, wy) = rows_at(view, level, v);
                let a0 = cache.ensure(frame, level, r0, &[]);
                let a1 = cache.ensure(frame, level, r1, &[a0]);
                if blend == 0 {
                    if let Some(px) = cache.uniform(&[a0, a1]) {
                        fill_row(px, checker, out);
                        continue;
                    }
                    let (top, bottom) = (cache.row(a0), cache.row(a1));
                    for (((o, &t), &b), &c) in out.iter_mut().zip(top).zip(bottom).zip(checker) {
                        *o = over_checker(lerp(t, b, wy), c);
                    }
                } else {
                    let (s0, s1, wy2) = rows_at(view, level + 1, v);
                    let b0 = cache.ensure(frame, level + 1, s0, &[a0, a1]);
                    let b1 = cache.ensure(frame, level + 1, s1, &[a0, a1, b0]);
                    if let Some(px) = cache.uniform(&[a0, a1, b0, b1]) {
                        fill_row(px, checker, out);
                        continue;
                    }
                    let rows = (cache.row(a0), cache.row(a1), cache.row(b0), cache.row(b1));
                    for (x, (o, &c)) in out.iter_mut().zip(checker).enumerate() {
                        let fine = lerp(rows.0[x], rows.1[x], wy);
                        let coarse = lerp(rows.2[x], rows.3[x], wy2);
                        *o = over_checker(lerp(fine, coarse, blend), c);
                    }
                }
            }
        }
    }
}

/// Screen columns where an image column starts, for the pixel grid.
fn grid_columns(frame: &Frame<'_>) -> Vec<usize> {
    let view = frame.view;
    let (ix0, ix1) = (frame.inside.0, frame.inside.1);
    (ix0..ix1)
        .filter(|&x| {
            let u = view.to_canvas(x as f64 + 0.5, 0.0).0.floor();
            let before = view.to_canvas(x as f64 - 0.5, 0.0).0.floor();
            u != before
        })
        .map(|x| x as usize)
        .collect()
}

/// One screen row zoomed in: each pixel the image pixel under its center.
fn nearest(frame: &Frame<'_>, src: &[u32], first_col: usize, checker: &[u32], out: &mut [u32]) {
    let view = frame.view;
    let x0 = frame.inside.0 as f64 + 0.5;
    let start = view.to_canvas(x0, 0.0).0 - first_col as f64;
    let mut u = (start * 4_294_967_296.0) as i64;
    let step = (4_294_967_296.0 / view.zoom) as i64;
    let last = src.len() - 1;
    for (o, &c) in out.iter_mut().zip(checker) {
        let s = src[((u >> 32) as usize).min(last)];
        *o = over_checker(s, c);
        u += step;
    }
}

/// `a` towards `b` by `t` / 256, all four channels.
#[inline]
fn lerp(a: u32, b: u32, t: u32) -> u32 {
    const M: u32 = 0x00FF_00FF;
    let s = 256 - t;
    let rb = (((a & M) * s + (b & M) * t) >> 8) & M;
    let ag = (((a >> 8) & M) * s + ((b >> 8) & M) * t) & !M;
    rb | ag
}

/// A premultiplied pixel over an opaque checkerboard pixel, as `0x00RRGGBB`.
#[inline]
fn over_checker(s: u32, checker: u32) -> u32 {
    match s >> 24 {
        255 => s & 0x00FF_FFFF,
        0 => checker,
        a => (s + scale(checker, 255 - a)) & 0x00FF_FFFF,
    }
}

/// `color` over `p` at `alpha` / 255 (both opaque `0x00RRGGBB`).
fn mix(p: u32, color: u32, alpha: u32) -> u32 {
    Px(color | 0xFF00_0000)
        .scale(alpha as u8)
        .over(Px(p | 0xFF00_0000))
        .0
        & 0x00FF_FFFF
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumi_image::{TILE, Tile};
    use sumi_ops::mips;

    /// Draws `tiles` at `view` into a `w` × `h` frame, with `threads`.
    fn draw(tiles: &TileGrid, view: &CanvasView, w: usize, h: usize, threads: usize) -> Vec<u32> {
        let mips = mips::build_grid(tiles);
        let mut px = vec![0xDEAD_BEEF; w * h];
        let mut canvas = Canvas::new(&mut px, w, h);
        let mut presenter = CpuPresenter::new(CanvasStyle::default());
        presenter.threads = threads;
        let image = CanvasImage { tiles, mips: &mips };
        presenter.draw(
            image,
            view,
            &mut canvas,
            Rect::new(0, 0, w as i32, h as i32),
            1.0,
        );
        px
    }

    fn gradient(w: u32, h: u32) -> TileGrid {
        TileGrid::from_fn(w, h, |col, row| {
            let mut t = Tile::Empty;
            for (i, p) in t.pixels_mut().iter_mut().enumerate() {
                let x = col as usize * TILE + i % TILE;
                let y = row as usize * TILE + i / TILE;
                *p = Px::opaque(((x & 0xFF) << 16 | (y & 0xFF) << 8 | (x * y) & 0xFF) as u32).0;
            }
            t
        })
    }

    #[test]
    fn at_100_percent_pixels_are_copied_exactly() {
        let tiles = gradient(300, 200);
        let mut view = CanvasView::new(300, 200);
        view.set_area(Rect::new(0, 0, 400, 300));
        view.zoom = 1.0;
        view.center();
        let px = draw(&tiles, &view, 400, 300, 1);
        // Centered: the image starts at (50, 50).
        assert_eq!(px[50 * 400 + 50], tiles.pixel(0, 0).0 & 0xFF_FFFF);
        assert_eq!(px[249 * 400 + 349], tiles.pixel(299, 199).0 & 0xFF_FFFF);
        assert_eq!(px[49 * 400 + 50], CanvasStyle::default().surround);
        assert_eq!(px[50 * 400 + 350], CanvasStyle::default().surround);
        for y in 0..200 {
            for x in 0..300 {
                assert_eq!(
                    px[(y + 50) * 400 + x + 50],
                    tiles.pixel(x as i64, y as i64).0 & 0xFF_FFFF
                );
            }
        }
    }

    #[test]
    fn threads_draw_what_one_thread_does() {
        let tiles = gradient(700, 500);
        for zoom in [0.07, 0.3, 0.5, 0.71, 1.0, 2.5, 9.0] {
            let mut view = CanvasView::new(700, 500);
            view.set_area(Rect::new(10, 20, 380, 270));
            view.zoom_at(zoom, 100.0, 100.0);
            assert_eq!(
                draw(&tiles, &view, 400, 300, 1),
                draw(&tiles, &view, 400, 300, 7),
                "{zoom}"
            );
        }
    }

    #[test]
    fn zoomed_in_each_pixel_is_a_block_with_a_grid() {
        let tiles = gradient(64, 64);
        let mut view = CanvasView::new(64, 64);
        view.set_area(Rect::new(0, 0, 160, 160));
        view.zoom = 10.0;
        view.scroll = (0.0, 0.0);
        let px = draw(&tiles, &view, 160, 160, 1);
        let p = |x, y| tiles.pixel(x, y).0 & 0xFF_FFFF;
        // Inside the block, the pixel; on its first row and column, the grid over it.
        assert_eq!(px[5 * 160 + 15], p(1, 0));
        assert_eq!(px[15 * 160 + 25], p(2, 1));
        assert_ne!(px[10 * 160 + 15], p(1, 1), "grid line");
        assert_ne!(px[15 * 160 + 10], p(1, 1), "grid line");
        assert_eq!(px[19 * 160 + 19], p(1, 1));
    }

    #[test]
    fn transparency_shows_the_checkerboard() {
        let mut tiles = TileGrid::new(64, 64);
        tiles.set(0, 0, Tile::uniform(Px::from_straight(0, 0, 0, 128)));
        let mut view = CanvasView::new(64, 64);
        view.set_area(Rect::new(0, 0, 64, 64));
        view.zoom = 1.0;
        view.scroll = (0.0, 0.0);
        let px = draw(&tiles, &view, 64, 64, 1);
        // Half black over white, and over the dark squares.
        assert_eq!(px[0], 0x7F_7F7F);
        assert_eq!(px[8], 0x66_6666);
        assert_eq!(px[8 * 64], 0x66_6666);
        assert_eq!(px[8 * 64 + 8], 0x7F_7F7F);
        let empty = draw(&TileGrid::new(64, 64), &view, 64, 64, 1);
        assert_eq!((empty[0], empty[8]), (0xFF_FFFF, 0xCC_CCCC));
    }

    #[test]
    fn zoomed_out_a_uniform_image_stays_uniform() {
        let tiles = TileGrid::filled(5000, 3000, Px::opaque(0x336699));
        for zoom in [0.9, 0.5, 0.26, 0.1, 0.013] {
            let mut view = CanvasView::new(5000, 3000);
            view.set_area(Rect::new(0, 0, 300, 200));
            view.zoom_at(zoom, 150.0, 100.0);
            let px = draw(&tiles, &view, 300, 200, 3);
            let r = view.image_rect().intersect(Rect::new(0, 0, 300, 200));
            for y in r.y..r.bottom() {
                for x in r.x..r.right() {
                    assert_eq!(
                        px[y as usize * 300 + x as usize],
                        0x33_6699,
                        "{zoom} at ({x}, {y})"
                    );
                }
            }
        }
    }

    #[test]
    fn zoomed_out_averages_fine_detail() {
        // Alternating black and white columns: at 50% (level 1) every pixel is gray.
        let tiles = TileGrid::from_fn(256, 256, |_, _| {
            let mut t = Tile::Empty;
            for (i, p) in t.pixels_mut().iter_mut().enumerate() {
                *p = if i % 2 == 0 { Px::WHITE.0 } else { Px::BLACK.0 };
            }
            t
        });
        let mut view = CanvasView::new(256, 256);
        view.set_area(Rect::new(0, 0, 128, 128));
        view.zoom = 0.5;
        view.scroll = (0.0, 0.0);
        let px = draw(&tiles, &view, 128, 128, 1);
        for &p in &px[10 * 128 + 10..10 * 128 + 100] {
            assert_eq!(p, 0x80_8080);
        }
    }

    #[test]
    fn damage_limits_what_is_drawn() {
        let tiles = gradient(300, 200);
        let mips = mips::build_grid(&tiles);
        let mut view = CanvasView::new(300, 200);
        view.set_area(Rect::new(0, 0, 300, 200));
        view.zoom = 1.0;
        view.scroll = (0.0, 0.0);
        let mut px = vec![7u32; 300 * 200];
        let mut canvas = Canvas::new(&mut px, 300, 200);
        let mut presenter = CpuPresenter::new(CanvasStyle::default());
        let image = CanvasImage {
            tiles: &tiles,
            mips: &mips,
        };
        presenter.draw(image, &view, &mut canvas, Rect::new(10, 10, 5, 5), 1.0);
        let drawn = px.iter().filter(|&&p| p != 7).count();
        assert_eq!(drawn, 25);
    }

    #[test]
    fn filters() {
        assert_eq!(filter_for(1.0, true), Filter::Nearest);
        assert_eq!(filter_for(4.0, true), Filter::Nearest);
        assert_eq!(filter_for(0.5, true), Filter::Mip { level: 1, blend: 0 });
        assert_eq!(filter_for(0.75, false), Filter::Mip { level: 0, blend: 0 });
        assert!(matches!(
            filter_for(0.75, true),
            Filter::Mip {
                level: 0,
                blend: 106
            }
        ));
        assert_eq!(filter_for(0.001, true), Filter::Mip { level: 6, blend: 0 });
    }
}
