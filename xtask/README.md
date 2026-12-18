# xtask

Development tasks: benchmarks and the UI test; the image corpus and screenshots as the phases land. Run with `cargo xtask <task>` (`cargo xtask` alone lists them). The tasks that run sumi build the release binary first unless given `--no-build`.

Dependencies: `sumi-codec` and `sumi-image` (the UI test writes and reads PNGs); `x11rb` with XTest on Linux and the BSDs, for the UI test.

## Startup benchmark

```sh
cargo xtask bench-startup [--runs N] [--warmup N] [--budget-ms MS] [--check] [-- SUMI_ARGS...]
```

Launches the release build repeatedly with `--bench-startup` (which exits right after the first frame is presented and prints timings) and reports launch to first frame, milestones and RSS. The budget is 40 ms; `--check` fails over it. On Linux it runs off-screen under Xvfb (`-noreset` matters: by default Xvfb resets whenever its last client exits, which adds about 30 ms to every launch after the first):

```sh
env -u WAYLAND_DISPLAY xvfb-run -a -s "-screen 0 1920x1080x24 -noreset" cargo xtask bench-startup
```

Latest (Linux, X11 under Xvfb, a blank 1920×1080 canvas):

| | |
|---|---|
| Launch → first frame | 12.3 ms median (11.7 to 13.1) |
| of which winit's event loop | 8.2 ms (as in fude: mostly libX11 and xkbcommon reading the Compose table) |
| the first frame | about 2.5 ms: the canvas, the tab strip with its thumbnail, the options bar, the toolbox (its icons rasterized) and the status bar |
| RSS at the first frame | 17.2 MB in a 1280×800 window; 21.9 MB in 1920×1080 (`-- --size 1920x1080`) |

The benchmark runs without a session (`--bench-startup` doesn't keep one).

Starting threads before the window opens slows winit's event loop creation by about 5 ms (32 threads started and stopped first), so building the blank canvas's composite and mips stays on one thread: they parallelize only for enough tiles with pixels.

## Canvas benchmark

```sh
env -u WAYLAND_DISPLAY xvfb-run -a -s "-screen 0 5200x3000x24 -noreset" cargo xtask bench-canvas [--no-build] [--headless] [SIZE@SCALE...]
```

Runs `sumi --bench-canvas` at 1920×1080@1, 3840×2160@2 and 5120×2880@2 (or the sizes given): pans the generated 24 MP image at 100%, zooms from fit to 400% and back, and pans at 40%, 360 frames after 10 to warm up, each timed as sampling the canvas, drawing the UI, and presenting. The screen has to be larger than the largest window; at 2× the window is asked for through `WINIT_X11_SCALE_FACTOR`, since X servers report no scale factor of their own. `--headless` draws without a window (no presenting), anywhere.

`SUMI_THREADS=8` limits sampling to 8 threads, to see what a laptop would. Results and the go/no-go they decided are in [sumi-ui](../crates/sumi-ui/README.md#performance).

## Brush benchmark

```sh
sumi --bench-brush --size 3840x2160 --scale 2
```

The painting budget: pointer move to frame in under 4 ms of sumi's own work at 4K over 10 layers. A 400-sample stroke of a 40 px brush (60% hard, 80% opaque) across the generated 10-layer document at 100%, without a window: each step paints up to the pointer, merges and recomposites the tiles it touched with their mips, and draws a frame of only the damage, as the window does when the platform keeps the last frame.

| Screen | Threads | Paint and recomposite | Draw the damage | Pointer → frame |
|---|---|---|---|---|
| 3840×2160 @2× | 32 | 0.15 / 0.87 ms | 0.19 / 0.32 ms | 0.31 / 1.09 ms |
| 3840×2160 @2× | 8 | 0.11 / 0.60 ms | 0.16 / 0.24 ms | 0.25 / 0.75 ms |
| 1920×1080 | 32 | 0.05 / 0.37 ms | 0.10 / 0.21 ms | 0.19 / 0.58 ms |

Median and 99th percentile; no move over the budget. About 15,000 pixels are redrawn per frame at 4K. Presenting the damage isn't included (it's the platform's, and small).

## UI test

```sh
env -u WAYLAND_DISPLAY xvfb-run -a -s "-screen 0 1920x1080x24 -noreset" cargo xtask ui-test
```

Drives the real window through X11 under Xvfb (Linux and the BSDs; an X server without a window manager), with fude's XTest driver, with settings and a session of its own (temporary `XDG_CONFIG_HOME` and `XDG_STATE_HOME`). It opens a white 400×300 PNG and paints with the pencil (a line, then Shift+click for a straight one), the brush in a palette color, undoes and redoes, swaps the colors and paints with both buttons, erases to transparency, and types a color into the color dialog. Then the core tools: a rectangle selection clipping the brush and Delete erasing it, a fill inside a closed outline, the magic wand and Backspace, a rectangle shape, an arrow with an edited endpoint, copy, paste and moving the pasted pixels, and text. It opens and closes a tab, then quits with an unsaved change (hot exit: no question), launches again, and checks the change is back. It resizes the canvas to 460×280, undoes and redoes the resize, and checks the PNG dimensions and the retained, cropped and newly transparent pixels. It copies the result and clicks **New from Clipboard** to check that an unsaved image opens. The test has 22 checks. Positions assume scale 1 and the 1280×800 window.

## Other benchmarks

These don't need xtask:

```sh
sumi --bench-canvas --headless --size 3840x2160 --scale 2   # sampling only
sumi --bench-save                                           # sumi's format, backups
sumi --demo --screenshot out.png --size 2200x1400 --zoom 50  # one frame to PNG
cargo run --release -p sumi-ops --example bench             # flood fill
```

Results: [sumi's format](../crates/sumi-codec/README.md#sumis-format), [flood fill](../crates/sumi-ops/README.md#flood-fill).

## Modules

| File | |
|---|---|
| `main.rs` | Task dispatch, `bench-startup`, `bench-canvas` |
| `ui_test.rs` | The UI test (Linux and the BSDs) |
