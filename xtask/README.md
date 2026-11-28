# xtask

Development tasks: benchmarks for now; the image corpus, the UI test and screenshots as the phases land. Run with `cargo xtask <task>` (`cargo xtask` alone lists them). The tasks that run sumi build the release binary first unless given `--no-build`.

No dependencies.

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
| Launch → first frame | 10.8 ms median (10.3 to 11.8) |
| of which winit's event loop | 8.2 ms (as in fude: mostly libX11 and xkbcommon reading the Compose table) |
| the first frame | 1.1 ms, canvas and status bar |
| RSS at the first frame | 16.0 MB in a 1280×800 window; 20.4 MB in 1920×1080 (`-- --size 1920x1080`) |

Building the blank canvas's mips on threads cost 5 ms of startup (32 threads started and stopped before the event loop) until it stopped using threads for images with few pixel tiles.

## Canvas benchmark

```sh
env -u WAYLAND_DISPLAY xvfb-run -a -s "-screen 0 5200x3000x24 -noreset" cargo xtask bench-canvas [--no-build] [--headless] [SIZE@SCALE...]
```

Runs `sumi --bench-canvas` at 1920×1080@1, 3840×2160@2 and 5120×2880@2 (or the sizes given): pans the generated 24 MP image at 100%, zooms from fit to 400% and back, and pans at 40%, 360 frames after 10 to warm up, each timed as sampling the canvas, drawing the UI, and presenting. The screen has to be larger than the largest window; at 2× the window is asked for through `WINIT_X11_SCALE_FACTOR`, since X servers report no scale factor of their own. `--headless` draws without a window (no presenting), anywhere.

`SUMI_THREADS=8` limits sampling to 8 threads, to see what a laptop would. Results and the go/no-go they decided are in [sumi-ui](../crates/sumi-ui/README.md#performance).

## Other benchmarks

These don't need xtask:

```sh
sumi --bench-canvas --headless --size 3840x2160 --scale 2   # sampling only
sumi --demo --screenshot out.png --size 2200x1400 --zoom 50  # one frame to PNG
```

## Modules

| File | |
|---|---|
| `main.rs` | Task dispatch, `bench-startup`, `bench-canvas` |
