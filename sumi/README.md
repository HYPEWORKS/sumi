# sumi (the application)

The binary: it wires the library crates together. It holds the open image with its history and composite, routes input to the tools and the chrome, paints, opens and saves files on workers, and draws only what changed. Tabs, more tools, the native format, hot exit and the single instance come with phase 3.

Dependencies: every sumi library crate, and fude's `fude-kit`, `fude-platform`, `fude-render` and `fude-text`.

## Command line

```
sumi [OPTIONS] [IMAGE]
  --demo        open a generated 24 MP, 10-layer image instead of a blank canvas
```

- **An image** given opens (PNG or JPEG). Without one, a blank canvas 1920×1080 and white opens, as in MS Paint: all uniform tiles, so it holds no pixel memory.
- **Development flags:** `--bench-startup`, `--bench-canvas` (with `--headless`), `--bench-brush`, `--screenshot <PATH>` (with `--zoom <PERCENT>`), sized by `--size WxH` and `--scale`. `--size` also sizes the window when given. See [xtask](../xtask/README.md) for the benchmarks built on them, and `sumi --help` for the full list.

## The window

The tool options bar along the top, the toolbox on the left, the canvas, and the status bar (the pixel under the pointer, messages, the image's size and the zoom), in fude's Sumi and Washi themes following the OS's light or dark appearance ([sumi-ui](../crates/sumi-ui/README.md#the-chrome)).

| | Keys (Cmd instead of Ctrl on macOS) |
|---|---|
| Tools | P pencil, B brush, E eraser, H pan, Z zoom; [ and ] brush size |
| Colors | Left button paints the primary color, right the secondary; X swaps them; click a swatch to edit it |
| Paint | Shift+click draws a straight line from where the last stroke ended; Escape abandons a stroke |
| Edit | Ctrl+Z undo, Ctrl+Y or Ctrl+Shift+Z redo |
| Files | Ctrl+N new, Ctrl+O open, Ctrl+S save, Ctrl+Shift+S save as, Ctrl+Q quit; drop a file on the window to open it |
| Pan | The wheel (Shift for sideways), a trackpad, the middle button, Space and drag, or the pan tool |
| Zoom | Ctrl+wheel or a pinch at the pointer, Ctrl+= / Ctrl+- in steps, Ctrl+0 to fit, Ctrl+1 for 100%; the zoom tool (right click or Alt to zoom out) |

## Painting

`paint.rs` runs a stroke of the pencil, brush or eraser from pointer down to up, with [sumi-brush](../crates/sumi-brush/README.md)'s stroke:

1. Pointer down takes a working copy of the document (O(1)) and starts the stroke on the current layer, unless it's locked or hidden (the status bar says so).
2. Each move paints up to the pointer; the tiles it dirtied are merged into the working copy's layer (copy-on-write), and the composite cache recomposites just those tiles, with their mips. Their rectangles on screen are the frame's damage.
3. Pointer up pushes the working copy as one history entry, named for the tool. Escape instead puts the composite back; history never saw it.

The brush and eraser show their outline at the pointer (dark and light rings, so it shows on any color), at the brush's size on screen.

## Drawing only what changed

Everything that changes the screen adds its rectangle to the frame's damage: the tiles a stroke touched, the status bar when the pointer moves to another pixel, the outline's old and new places, a hovered button. A view change (pan, zoom) damages the whole canvas; a dialog, everything.

Each frame draws only the damage: the presenter samples those rectangles, and the UI's draw list (built whole, it's small) is rasterized clipped to them. fude-platform says how many frames old the buffer's contents are, so the damage of the frames in between is added back; an unknown buffer is drawn whole. The platform then presents only the damage. A stroke on a 4K screen redraws about 15,000 pixels a frame instead of 8 million ([xtask](../xtask/README.md#brush-benchmark)).

## Files

`files.rs`: opening decodes on a worker thread, which wakes the window when it's done; the image is replaced and the view fits it. Saving encodes a snapshot of the composite on a worker (the image can keep changing) and writes it atomically: into a temporary file beside the target, flushed to disk, renamed over it, keeping the old file's permissions. A crash leaves the old file or the new one, never half of one.

- **Saving to a format that loses something says so first:** PNG and JPEG hold one layer (the file gets them flattened; the open image keeps its layers), and JPEG has no transparency (transparent pixels go over the secondary color).
- **Unsaved changes:** a new image counts once edited, an opened one once it differs from what was opened or last saved. Quitting, opening another image or starting a new one asks ("Save changes?": Save, Don't Save, Cancel); Save carries on once the file is written. The title shows `*` while there are unsaved changes. Hot exit replaces the question in phase 3.

## Fault isolation

Event handling, drawing and building the accessibility tree run inside `catch_unwind` (`main.rs`), as in fude: a bug costs an error message or a frame, not the image. The release profile keeps `panic = "unwind"` for this.

## Accessibility

The window's tree has the options bar, the toolbox, the canvas (an image, named for the document, its size and the current tool), the status bar (messages read out), and the color dialog or a prompt when one is open, with focus in it.

## Modules

| File | |
|---|---|
| `main.rs` | Startup, the window, fault isolation, the modes without a window |
| `args.rs` | The command line |
| `app.rs` | The application: layout, input, the tools' pointer handling, prompts, damage, drawing |
| `tools.rs` | The tools, their settings and options |
| `paint.rs` | A stroke from pointer down to up |
| `files.rs` | The open image, opening and saving on workers, atomic writes |
| `bench_canvas.rs` | `--bench-canvas`: the phase 0 go/no-go |
| `bench_brush.rs` | `--bench-brush`: pointer move to frame while painting |
| `demo.rs` | The generated 24 MP, 10-layer document for `--demo` and the benchmarks |

## Decisions

| Date | Decision |
|---|---|
| 2026-11-28 | sumi opens on a blank white 1920×1080 canvas, as MS Paint does, rather than an empty window: painting can start at once. |
| 2026-11-28 | Ctrl+0 fits the image and Ctrl+1 shows it at 100%, as in Photoshop and GIMP (Paint.NET uses Ctrl+B and Ctrl+0). |
| 2026-11-28 | A stroke previews through a working copy of the document and the composite cache, the same path as every other edit, rather than a special overlay in the presenter: the preview is exactly what's committed. |
| 2026-11-28 | Saving to a flat format flattens the file, not the open image, after saying so. |
| 2026-11-28 | Until tabs (phase 3), opening an image replaces the open one, asking about unsaved changes first. |
