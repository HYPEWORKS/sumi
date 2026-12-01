# sumi-ui

sumi's UI: the canvas view and its presenter, the image tabs, the toolbox, the tool options bar and the color dialog, drawn with [fude-kit](https://github.com/HYPEWORKS/fude/tree/main/crates/fude-kit)'s design system. The layers and history panels and effect dialogs come with phase 4.

Dependencies: `sumi-image`, `sumi-ops` (mips, parallel bands), `fude-kit`, `fude-platform`, `fude-render`. Used by `sumi`.

## The canvas view

[`CanvasView`] says where the image is on screen: a zoom, a scroll position (the canvas point at the viewport's top-left), and the viewport.

- **Zoom is physical pixels per canvas pixel**, so at 100% every image pixel is one pixel of the display, unresampled, at any scale factor (as Photoshop and Paint.NET do on high-DPI screens).
- **Zooming keeps the point under the pointer still** (Ctrl+wheel, pinch, the zoom keys while the pointer is over the canvas); otherwise it zooms about the center. The wheel and the zoom keys step through fixed levels (1% to 12,800%, the familiar 25, 33.3, 50, 66.7, 100, 150, 200…); trackpads and pinches zoom continuously.
- **The image stays in view:** centered on an axis where it's smaller than the viewport, otherwise scrollable no further than a 32 px margin past its edges.
- **Opening** shows an image at 100% if it fits, fitted otherwise; resizing the window keeps the canvas point at the center where it was.

## The presenter

[`CanvasPresenter`] is the seam between the flattened image and what shows it (`ARCHITECTURE.md`, "Rendering"). [`CpuPresenter`] samples on the CPU:

- **Straight into the frame.** It writes the viewport's pixels into the buffer the platform presents (fude-render's `Canvas::pixels_mut`); the UI's draw list is rasterized over them afterwards. There's no viewport buffer of its own, and so no 33 MB copy per 4K frame.
- **Nearest neighbor at or above 100%**, with a pixel grid from 800%. Screen rows showing the same image row are copied from the row above rather than sampled again.
- **Trilinear below 100%:** bilinear from the two mip levels around the zoom, blended, so zooming out has no visible steps where the level changes. It's separable: each level's image rows are gathered from the tiles and filtered horizontally once (with taps worked out once a frame), then each screen pixel only blends vertically. Before that, zoomed-out frames cost 1.7× as much.
- **The checkerboard** under transparent pixels is generated, anchored to the image's corner (8 logical pixels, white and #CCCCCC); the surround is a neutral gray (#767676) in both themes.
- **Rows of one color** (a blank canvas, uniform tiles, empty ones) are filled without sampling.
- **In parallel:** bands of rows on scoped threads, one per core (about 10 µs to start each, so small regions use fewer). Results are identical for any number of threads (a test checks).
- **Damage:** only pixels inside the damage rectangle are drawn, which painting will rely on (phase 2).

Missing mip chains (not built yet) are sampled from the tile itself, every 2^level-th pixel: approximate now, exact later.

## The chrome

- **Tabs** ([`TabStrip`]): an image per tab along the top, each with a thumbnail over a checkerboard (the app makes it from the composite when the image changes: a few hundred samples), its name, a dot for unsaved changes, and × to close (or the middle button). Double-click the empty strip for a new image.
- **Toolbox** ([`Toolbox`]): a 76-pixel strip on the left with the tools in two columns (the current one marked with the accent), the primary and secondary colors overlapping as in Paint.NET (click one to edit it; the arrows swap them), and a palette in two columns (left click sets the primary color, right click the secondary; the last swatch is transparent).
- **Tool options bar** ([`OptionsBar`]): the current tool's name and only its options, as sliders (drag, or the wheel over one; size runs on a squared curve so small brushes get most of the track), toggles, and choices (a row of buttons: a selection's mode, a fill's reach).
- **Color dialog** ([`ColorDialog`]): drawn in the window over a scrim. A saturation and value square for the hue in a bar beside it, an alpha bar over a checkerboard, the new color over the old, a hex field (`#RRGGBB` or `#RRGGBBAA`; a fude-kit text field, so it has IME, selection and the clipboard), and the values in RGB and HSV. Hue, saturation, value and alpha are kept apart from the color, so a gray keeps the hue it was given. Enter is OK, Escape Cancel, Tab moves to the hex field and back. Its gradients are images regenerated in place when the hue changes (fude-render's `ImageStore::replace`). The architecture has the color dialog in fude-kit; it lives here until fude needs one.
- **Icons** ([`Icons`]): a few strokes and shapes on a 20×20 grid per tool, rasterized from 4×4 samples per pixel at whatever size the scale factor needs and cached. No icon files ship.
- **Accessibility:** the toolbox is a toolbar of buttons (the current tool pressed), the color buttons say their colors in hex and opacity; the options bar is a toolbar of sliders and checkboxes that take increments and values from assistive technologies; the color dialog is a modal dialog with hue, saturation, value and alpha sliders and the hex field. sumi's own parts are `Part::App` kinds numbered in `parts.rs`.

## Performance

The phase 0 go/no-go (`ARCHITECTURE.md`, "Phase 0 go/no-go"): [`sumi --bench-canvas`](../../xtask/README.md#canvas-benchmark) pans at 100%, zooms from fit to 400% and back, and pans at 40% over the generated 24 MP image, 360 frames, timing each in three parts. Linux, X11 under Xvfb (presenting through softbuffer), on a Ryzen AI Max+ 395 (16 cores, 32 threads); with `SUMI_THREADS=8` for a laptop's core count. Milliseconds, median and 99th percentile:

| Window | Threads | Canvas | UI | Present | Frame | Frames over 8.3 ms |
|---|---|---|---|---|---|---|
| 1920×1080 | 32 | 0.87 / 1.71 | 0.02 / 0.06 | 0.39 / 0.69 | 1.29 / 2.21 | 0 of 360 |
| 3840×2160 @2× | 32 | 1.23 / 3.79 | 0.06 / 0.14 | 1.78 / 2.22 | 3.26 / 5.83 | 0 of 360 |
| 5120×2880 @2× | 32 | 1.80 / 4.88 | 0.09 / 0.21 | 3.08 / 3.43 | 4.93 / 8.21 | 5 of 360 |
| 1920×1080 | 8 | 1.13 / 2.84 | 0.01 / 0.04 | 0.32 / 0.47 | 1.42 / 3.27 | 0 of 360 |
| 3840×2160 @2× | 8 | 2.26 / 8.36 | 0.05 / 0.12 | 1.67 / 2.08 | 4.00 / 10.46 | 27 of 360 |
| 5120×2880 @2× | 8 | 3.45 / 11.50 | 0.08 / 0.16 | 2.91 / 3.44 | 6.48 / 14.99 | 121 of 360 |

"Present" is the whole interval from one frame presented to the next, less the drawing in it: on X11 presenting returns before the copy is done, and the next frame waits for its buffer.

**Verdict for Linux: the CPU presenter is a go**, and no GPU presenter. The frames that miss 120 Hz are zoomed out between 50% and 100% at 4K and 5K, where the sampler blends a full-resolution level with the next (each screen row then needs about two new image rows of 6,000 pixels filtered), and presenting a 5K frame costs 3 ms of the 8.3. Both point at the sampler, which gets cheaper in phase 5 (bilinear while a zoom gesture is moving, trilinear when it stops; SIMD for the blends). Windows and macOS (Retina presenting above all) are measured in CI, report-only, before phase 5 decides on a Metal presenter.

At a single thread, a 4K frame costs 8.8 ms at 100% (memory-bound: 33 MB written) and 21 ms zoomed out; the go/no-go assumes a machine with a few cores.

## Modules

| File | |
|---|---|
| `view.rs` | [`CanvasView`]: zoom, scroll, and conversions between screen and canvas |
| `presenter.rs` | [`CanvasPresenter`] and [`CpuPresenter`]: sampling the image into the frame |
| `tabs.rs` | [`TabStrip`]: image tabs with thumbnails |
| `toolbox.rs` | [`Toolbox`], swatches, the palette |
| `options.rs` | [`OptionsBar`]: sliders and toggles |
| `color_dialog.rs` | [`ColorDialog`]: HSV and hex |
| `resize_dialog.rs` | Canvas dimensions and anchor |
| `icons.rs` | [`Icons`]: tool icons drawn from shapes |
| `parts.rs` | sumi's accessibility parts |

## Decisions

| Date | Decision |
|---|---|
| 2026-11-28 | The CPU presenter samples straight into the frame the platform presents, before the UI's draw list is rasterized over it, rather than through a new draw command that blits a canvas buffer: no viewport-sized buffer and no copy of it per frame (1.1 ms at 4K on its own). Partial redraws while painting will resample only the damage. |
| 2026-11-28 | Scoped threads per frame (`std::thread::scope`, about 10 µs each to start) rather than a persistent pool: the frame's buffer is borrowed, and handing a borrow to a pool's threads needs `unsafe`. 84 µs for 8 threads, 1% of a 120 Hz frame. |
| 2026-11-28 | Zoomed-out sampling is separable, with each level's rows filtered horizontally once and cached while consecutive screen rows use them: 35 → 21 ms single-threaded for a 4K frame at 40%. |
| 2026-11-28 | Zoom is physical pixels per canvas pixel: 100% shows every pixel unresampled on any display. |
| 2026-11-28 | Tool icons are drawn from a few shapes each, rasterized at the size needed, rather than shipped as images: no assets, crisp at any scale factor, about 150 lines. |
| 2026-11-28 | The color dialog lives in sumi-ui rather than fude-kit until fude needs one: the kit stays what both apps use. |

[`CanvasView`]: src/view.rs
[`CanvasPresenter`]: src/presenter.rs
[`CpuPresenter`]: src/presenter.rs
[`Toolbox`]: src/toolbox.rs
[`TabStrip`]: src/tabs.rs
[`OptionsBar`]: src/options.rs
[`ColorDialog`]: src/color_dialog.rs
[`Icons`]: src/icons.rs
