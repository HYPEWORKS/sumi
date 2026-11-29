# sumi architecture

**sumi** (墨, "ink"): a paint program, and [fude](https://github.com/HYPEWORKS/fude)'s companion.

A cross-platform paint program that sits between MS Paint and Paint.NET. It should start instantly, respond instantly at any image size, use little memory, and look and feel polished on every platform.

> Status: phases 0 to 3 done: the `fude-kit` split and the CPU presenter (a go on Linux); the image model (layers, document tree, history, selection masks, blend modes, the composite cache); painting (the brush engine, colors, PNG and JPEG, the toolbox and options bar, partial redraws); and the core tools: selections and floating selections, shapes, text, fill, the magic wand, the color picker, the clipboard, tabs, sumi's own format and hot exit. Next: phase 4, the Paint.NET parts. Last updated 2026-11-28.
>
> This is the high-level design: goals, how the system fits together, and the decisions that cut across crates. Each crate's README has its own design, measurements and decisions ([Crates](#crates)). Parts that aren't built yet are *(planned)* until their phase lands.

---

## Goals

- **Platforms:** Windows, macOS, Linux. BSD is a nice-to-have; the stack (shared with fude) supports it with little extra effort. What about Web?
- **Fast:** near-instant launch, no perceptible brush latency, smooth pan and zoom.
- **Large images:** photos of tens of megapixels open quickly and stay responsive. Images over about 1 GB of pixels are a later goal ([Large images](#large-images)).
- **Light:** low RAM use and zero CPU when idle.
- **Good UX:** a consistent, polished UI on every platform, built from fude's design system.
- **Uncomplicated:** MS Paint's tools plus the parts of Paint.NET people actually use (layers, history, adjustments, effects). Not Photoshop.

## Principles

1. **The UI thread never does work proportional to image size.** A frame costs O(visible pixels); a brush dab costs O(brush area). Anything proportional to the image (decoding, encoding, flood fill, magic wand, effects, resize, rotate, mip generation, thumbnails) runs on worker threads over a snapshot and streams results back.
2. **Approximate now, exact later.** Show a downscaled preview of a large image immediately; sample a coarser mip level while zooming and sharpen when the exact one arrives; render an effect's preview for the visible tiles first.
3. **Event-driven, zero idle CPU.** No redraw loop. Repaint only what changed, only when something changed.
4. **Lazy startup.** Nothing loads before the first frame unless the first frame needs it. No GPU device is created before the first frame ([Rendering](#rendering)).
5. **Pixels live on the CPU.** The CPU copy of every layer is the only source of truth. Anything else (a GPU texture, a mip, a composite cache) is a disposable cache of it.
6. **Preserve what we don't understand.** Metadata from an opened file (ICC profile, EXIF, PNG text chunks) is kept and written back on save in the same format.
7. **Every dependency has to earn its place,** measured in startup time, RAM and binary size.
8. **Budgets are tests.** CI fails when a performance budget regresses ([Testing](#testing)).

## Performance budgets

| Metric | Target | Measured |
|---|---|---|
| Launch → first frame, warm cache | < 40 ms | 12.3 ms median (Linux, X11), a blank canvas with the tabs, toolbox and options bar |
| Launch → first frame, cold | < 150 ms | |
| Idle RAM, blank 1920×1080 canvas, 1080p window | < 30 MB | 21.9 MB (Linux, X11; RSS at the first frame) |
| Open a 24 MP JPEG → first screen | < 100 ms (a downscaled preview) | |
| Open a 24 MP JPEG → fully loaded and editable | < 500 ms | |
| RAM for an open, unedited image | ≈ 1.1 × its decoded RGBA size (96 MB for 6000×4000) | |
| Pointer move → frame submitted, painting | < 4 ms of sumi's own work at 4K, 10 layers | 0.31 ms median, 1.09 ms p99 (16 cores); 0.25 / 0.75 ms on 8 ([xtask](xtask/README.md#brush-benchmark)) |
| Pan and zoom, 24 MP, 10 layers | 120 Hz at 4K on Linux and Windows; 5K Retina measured ([Rendering](#rendering)) | Linux, X11: 4K 3.3 ms median, 5.8 ms p99, none of 360 frames over 8.3 ms (16 cores); 8 cores: 4.0 / 10.5 ms, 27 of 360 over ([sumi-ui](crates/sumi-ui/README.md#performance)). Ten layers cost the same as one: the presenter reads the composite cache (21 ms to build for the benchmark document) |
| Flood fill of a 4000×4000 region | < 50 ms | 14 ms, finding the region and painting it (21 ms when every tile has a hole); the same on 8 cores ([sumi-ops](crates/sumi-ops/README.md#flood-fill)) |
| Idle CPU | 0 % | 0 CPU ticks over 5 s |
| Release binary | < 12 MB | 9.4 MB (Linux x86-64), with sumi's format, PNG, JPEG, shapes, text and images on the clipboard (0.1 MB of that) |

Measured on the same machines as fude, with the same caveat: a fast desktop (16 cores) is a best case, so laptop and per-platform numbers follow. `SUMI_THREADS` limits sampling to fewer cores to estimate a laptop.

## UX principles

Inherited from fude, with the changes a paint program needs:

- **Look consistent, behave native.** One visual design everywhere; platform conventions for behavior: Cmd vs Ctrl, trackpad pinch-to-zoom and momentum, native file dialogs, the macOS menu bar.
- **One design system.** fude's tokens and widget kit ([Crates](#crates)). No one-off styling.
- **Keyboard first, mouse friendly.** Every action is a command, in the command palette with its shortcut. Tools have single-key shortcuts (B brush, P pencil, E eraser, F fill, S select, M magic wand, T text, L line, R rectangle, O ellipse, K color picker, Z zoom, H pan).
- **Chrome that earns its space.** A paint program needs more than fude's tabs and status bar, so:
  - a narrow **toolbox** on the left
  - a **tool options bar** under the tabs (size, hardness, opacity, antialiasing, fill mode, tolerance), showing only the current tool's options
  - **image tabs** with thumbnails
  - a collapsible right **sidebar** with colors, layers and history
  - a **status bar** with cursor position, selection size, image size and zoom; each item doubles as a control (click the zoom to type a level, the image size to resize)
- **Only modal when necessary.** Effects and adjustments open as small in-window dialogs with a live preview on the canvas. Long operations show progress and can be cancelled.
- **Never lose work.** Hot exit, background backups, atomic saves.
- **Themes.** Light and dark follow the OS. The canvas surround is a neutral gray in both, so colors are judged against the same background.

## Crates

```
┌──────────────────────────────── sumi (binary) ─────────────────────────────────┐
│ documents, tools, commands, open/save, settings, hot exit, one instance        │
├────────────────────────────────────────────────────────────────────────────────┤
│ sumi-ui     canvas view and presenter, toolbox, options bar, layers / history /│
│             colors panels, effect dialogs, status bar                          │
├──────────────┬──────────────┬──────────────┬───────────────────────────────────┤
│ sumi-brush   │ sumi-ops     │ sumi-codec   │ from fude:                        │
│ dab engine,  │ effects,     │ native, ora, │  fude-kit   widgets, tokens,      │
│ stroke       │ adjustments, │ png, jpeg,   │             palette, menus, a11y  │
│ buffer,      │ fill, wand,  │ gif, webp,   │  fude-text  fonts, shaping        │
│ shapes       │ resample,    │ bmp, ico     │  fude-render draw list, raster    │
│              │ mips         │              │  fude-platform winit, input,      │
├──────────────┴──────────────┴──────────────┤             clipboard, dialogs    │
│ sumi-image                                 │                                   │
│ tiles, layers, document tree, history,     │                                   │
│ selection masks, blending                  │                                   │
└────────────────────────────────────────────┴───────────────────────────────────┘
```

Dependencies point downward only. `sumi-image`, `sumi-brush`, `sumi-ops` and `sumi-codec` have no UI dependencies and are tested headless. Only `fude-platform` knows about winit.

| Crate | Purpose |
|---|---|
| [`sumi-image`](crates/sumi-image/README.md) | Tiles, layers, the persistent document tree, history, selection masks, blend modes |
| `sumi-brush` | Dab engine, stroke smoothing, the stroke buffer, shape and line rasterization |
| [`sumi-ops`](crates/sumi-ops/README.md) | Effects and adjustments, flood fill, magic wand, resampling, rotate and flip, mip generation; a tile job pool |
| `sumi-codec` | The native format, OpenRaster, PNG, JPEG, GIF, WebP, BMP, ICO; metadata pass-through |
| [`sumi-ui`](crates/sumi-ui/README.md) | Canvas view and `CanvasPresenter`, toolbox, options bar, panels, effect dialogs, color picker, status bar |
| [`sumi`](sumi/README.md) | The application: documents, tools, commands, files, settings, hot exit, single instance |
| `sumi-mcp` *(stretch)* | A separate MCP server binary: attached to a running sumi, or headless over the library crates ([MCP server](#mcp-server-stretch)) |
| [`xtask`](xtask/README.md) | Benchmarks, the image corpus, the UI test, screenshots |
| `fuzz` | Fuzz targets for `sumi-image` and `sumi-codec` (a separate workspace) |

### What comes from fude

| fude crate | Used as | Changes needed |
|---|---|---|
| `fude-render` | As is | Done: `Canvas::pixels_mut`, so the presenter samples straight into the frame and the chrome's draw list is rasterized over it (instead of the planned blit command; [Decision log](#decision-log)). Damage-rect rasterizing, which `rasterize` already accepts, gets used for real. |
| `fude-text` | As is | None expected. The text tool shapes with it, so CJK, fallback and emoji come for free. |
| `fude-platform` | As is | Done: pinch gestures (`Event::Pinch`, macOS; elsewhere pinches arrive as Ctrl+scroll), cursor shapes for a canvas, present with damage (`App::draw_damaged`, told the buffer's age), and images on the clipboard behind a `clipboard-images` feature only sumi turns on (arboard's image support: 0.1 MB of sumi's binary). Later, pen input ([Risks](#risks)). |
| `fude-ui` | Split | The generic parts (tokens, widgets, menus, command palette, prompts, accessibility tree helpers) move into a new `fude-kit` crate that both apps use. The editor view, tabs and find bar stay in `fude-ui`. |

The split is done in the fude repo first, as phase 0's first change, and fude must pass its own tests and budgets afterwards. *Done* (merged into fude's main): fude's 209 tests and its UI test pass, startup and frame times are unchanged, and its binary is 4 KB larger. Menus are generic over the app's action type, and each app numbers its own widgets' accessibility ids (`Part::App`). sumi depends on fude's crates by path for now ([Open decisions](#open-decisions)).

## The image model

`sumi-image` plays the role `fude-buffer`'s rope plays in fude.

### Tiles

- **A layer is a sparse grid of 64×64 tiles.** A tile is one of:
  - **Empty:** fully transparent; nothing allocated.
  - **Uniform:** one solid color; 4 bytes.
  - **Pixels:** 64 × 64 × 4 = 16 KB.

  A new transparent layer costs nothing. Filling a whole canvas with one color costs one uniform tile per grid cell and no pixel memory. A tile that becomes uniform after an edit is demoted back (checked cheaply on commit).
- **Tiles are `Arc`s, and edits are copy-on-write.** Editing clones a tile on first touch; untouched tiles are shared between the current document and every history state.
- **Pixels are RGBA8, premultiplied, sRGB.** Premultiplied makes compositing and resampling correct and cheap. Conversion to straight alpha happens only at the codec boundary. 16-bit per channel is a later goal.
- **Why 64×64:** small enough that a dab or a stroke touches few bytes it doesn't change (a 16 KB copy-on-write is cheap), large enough that per-tile overhead (the `Arc`, the grid slot, a job) is negligible. Revisit with measurements in phase 1.

### The document

- **A document is a persistent tree:** canvas size, the layer stack (each with name, visibility, opacity, blend mode, lock and its tile grid), the selection and metadata.
- **A snapshot is an O(1) clone of the root.** Workers read snapshots without locks, exactly like fude's rope snapshots.
- **Versions and generations** work as in fude: every document state has a version, worker results are tagged with the version they were computed from and dropped if it's no longer current, and each job carries a generation so a newer request (dragging an effect's slider) cancels an older one.

### History

- **Undo is a list of document roots.** Each history entry holds the root after the edit and a name for the history panel ("Brush", "Gaussian Blur", "Resize Canvas"). Undo and redo swap roots, so they're O(1) whatever the edit was.
- **Memory is only what changed.** Entries share every untouched tile, so a stroke's entry costs the tiles it touched. Structural edits (resize, crop, layer add, delete or reorder) are the same mechanism; resize just touches everything.
- **A byte budget caps history** (default 1 GB, set in the settings). Unique tile bytes are counted as entries are pushed; past the budget (counting only what past states hold beyond the current image), the oldest entries are dropped. *(Later, if measurements call for it)* tiles only reachable from entries older than the 20 most recent are compressed with lz4 on a worker and decompressed on undo.
- **One gesture, one entry.** A stroke, a shape commit, an effect apply and a whole drag-to-move are each a single entry.

### Selections

- **A rectangle fast path,** since most selections are rectangles, plus **a mask**: 8-bit coverage in the same sparse tile structure (empty, uniform 255 and pixel tiles), so selecting all costs nothing and soft edges are possible.
- **Combine modes:** replace, add, subtract, intersect (Shift, Ctrl, Alt modifiers, as in Paint.NET).
- **The outline** (marching ants) is traced from the mask: inline for a rectangle, on a worker for a large mask, approximated by the mask's tile bounds until it's ready.
- **A floating selection** is pixels lifted out of a layer into a temporary layer with a transform (move, scale, rotate). The preview samples nearest-neighbor during the drag; the resample at full quality happens once, on commit.

## Layers and transparency

Transparency is part of v1 everywhere, not added on later.

- **Every pixel has alpha** (premultiplied RGBA8). The eraser, the antialiased edge of a dab, a soft brush and a feathered selection all produce partial transparency.
- **New images** start with a white, secondary-color or transparent background, chosen in the new image dialog.
- **Layer properties:** name, visibility, opacity (0–100 %), blend mode, lock. Opacity and blend mode apply when compositing and are never baked into pixels, so they can be changed at any time.
- **Colors carry alpha.** The primary and secondary colors, the color dialog (an alpha slider) and the color picker all include alpha, so painting with a 50 % color works.
- **The checkerboard** under the bottom layer is generated by the presenter; its size and colors are a setting.
- **The layers panel:** thumbnails on a checkerboard (rendered on workers from the mips), drag to reorder, an eye toggle and an inline opacity slider.
- **Saving keeps alpha** where the format can hold it:

  | Format | Alpha |
  |---|---|
  | `.sumi`, OpenRaster | Every layer, as is |
  | PNG, WebP, ICO | Full alpha, flattened |
  | GIF | 1-bit, thresholded at 50 % (a setting) |
  | BMP | 32-bit with alpha when the image has any transparency; 24-bit otherwise |
  | JPEG | None: flattened onto the secondary color (white by default), and the save prompt says so |

### Stretch goals

- **Layer masks:** an 8-bit mask per layer, in the same sparse tile type as selection masks. Painting on the mask paints in grayscale; a mask can be disabled, applied or deleted. The composite cache treats a mask edit like a pixel edit.
- **Lock transparency (alpha lock):** painting changes a layer's colors but not its alpha. This is a small change in the stroke buffer's merge.
- **Clipping layers:** a layer shows only where the layer below it is opaque.
- **Layer groups,** with their own opacity and blend mode (pass-through by default), and a composite cache per group, so editing inside a group recomposites only that group.
- **Alpha to selection:** select a layer's opaque pixels (Ctrl+click its thumbnail), reusing the mask type.

## Threads and snapshots

```
UI thread (winit event loop)                           Worker threads (tile job pool)
 input → tool → edit document (new root) ─snapshot─▶  decode, encode, backup
 composite dirty visible tiles             ─snapshot─▶  flood fill, magic wand
 build draw list → rasterize                ─snapshot─▶  effects, adjustments, resample
 present                                    ─snapshot─▶  mips, thumbnails, mask outlines
   ▲                                                          │
   └──── results tagged with document version ◀────────────────┘
         (results for an older version are dropped; a Waker wakes the UI)
```

- **The UI thread owns every document,** as in fude.
- **Brush strokes run on the UI thread.** A dab costs O(brush area), well under the 4 ms budget, and doing it inline means zero latency between input and pixels.
- **Fills and wand selections always run on a worker.** Their cost depends on the region, not the image, and can't be known in advance. A small fill returns before the next frame, so it still feels instant; a large one shows progress. One code path, no thresholds to tune.
- **Tile parallelism.** Effects, resampling and mips split into per-tile jobs on a fixed pool (one thread per core, minus the UI thread). Plain threads and channels, no async runtime, like fude. `rayon` only if the hand-rolled pool turns out to lose to it in measurements.

## Rendering

**CPU-authoritative, CPU-rendered first; a GPU presenter only if measurements require it.**

### The canvas pipeline

1. **Composite cache.** Each tile caches the flattened result of all visible layers. An edit invalidates only the tiles it touched (plus, during a stroke, the tiles under the stroke buffer). Painting over 10 layers recomposites a few tiles, not the viewport.
2. **Mips.** Each flattened tile has a lazily built mip chain (box-filtered, on a worker). Zoomed out, the view samples the level nearest the zoom and falls back to a coarser one that's ready (approximate now, exact later).
3. **The `CanvasPresenter`** draws flattened tiles at the view's transform. This is the seam:
   - **CPU presenter** (v1): samples tiles straight into the frame being presented. Nearest-neighbor at or above 100 %, with a pixel grid from 800 %; trilinear from the mips below 100 %, filtering each level's rows horizontally once (separable). The transparency checkerboard is generated, not stored. Row bands of the viewport are sampled in parallel on scoped threads ([sumi-ui](crates/sumi-ui/README.md#the-presenter)).
   - **GPU presenter** *(only if phase 0 says so)*: dirty flattened tiles are uploaded to a texture atlas, and the GPU samples and presents. Data flows one way, CPU to GPU; nothing is ever read back.
4. **The chrome** is fude's draw list, rasterized over the sampled canvas: the selection outline, shape handles and brush cursor draw on top of it, the panels around it.
5. **Damage.** While painting, only the damaged rectangles of the canvas are resampled and presented (`softbuffer`'s present with damage). Pan and zoom change every pixel, so they're full-viewport frames, which is what the budgets are about.

### Why not the GPU from the start

| Cost of a GPU-first canvas | |
|---|---|
| Startup and RAM | Device setup often costs 100 ms or more and tens of MB of driver memory: the launch and idle budgets by themselves |
| Two copies of the truth | Fill, wand, codecs, undo, hot exit and the clipboard all need pixels on the CPU; GPU-resident layers mean readbacks, sync and handling device loss |
| Binary size | `wgpu` would take most of the 12 MB budget; native backends mean Metal, Direct3D 11 and something for Linux |
| Determinism | CPU output is bit-exact, so pixel snapshot tests catch blend mode and resampling bugs; GPU output varies by driver |
| Not needed for painting | A dab touches 64² to 300² pixels; a stroke recomposites a few tiles. Microseconds of SIMD work |

Where a GPU **would** win: full-viewport pan and zoom at 4K/5K and 120 Hz, and above all **presenting on macOS Retina**, where a 5K frame is about 59 MB and copying it 120 times a second is about 7 GB/s before any drawing. Live previews of large-radius effects are the other case (v1.x).

### If a GPU presenter is built

- **Lazy:** the first frame is always drawn by the CPU through `softbuffer`. The GPU device is created on a background thread after it; the presenter swaps in once it's ready.
- **Optional:** if the device is missing (VMs, remote desktop), fails or is lost, the CPU presenter takes over without the user noticing. A setting can force either.
- **Narrow:** the presenter samples tiles and presents. It does not composite layers, run effects or own any pixels. The likely shape is a small Metal presenter for macOS, a few hundred lines behind the seam, and no GPU on other platforms unless they miss the budget too.

### Phase 0 go/no-go

`sumi --bench-canvas` pans and zooms a generated 24 MP, 10-layer image (mixed blend modes) at 1080p, 4K and 5K, reporting the median and 99th-percentile frame time, split into sampling and presenting. If the CPU holds 120 Hz on a platform, that platform has no GPU presenter. If it misses, the split says whether to parallelize the sampler further (drawing is the problem) or build the GPU presenter (presenting is the problem).

### SIMD

Blending, dab compositing and sampling are bound by memory bandwidth, and tiles keep them cache-friendly. Inner loops are written for autovectorization first; the `wide` crate where that falls short. Integer blending follows `fude-render`'s approach (red and blue in two 16-bit lanes of one `u32`), so results are exact and reproducible.

## The brush engine

`sumi-brush` is where the program feels refined or doesn't.

- **Dabs along a smoothed path.** Pointer samples go through a centripetal Catmull-Rom spline; dabs are stamped at a spacing of 15 % of the diameter (a setting per tool). Strokes stay smooth however winit batches pointer events, and fast flicks don't turn into dotted lines.
- **Dab masks** are generated from size and hardness and cached by (size, hardness, subpixel offset quantized to ¼ pixel).
- **The stroke buffer.** During a stroke, dabs accumulate into a separate coverage mask by *maximum*, not addition. For display, the mask is composited over the layer with the stroke's color and opacity; on pointer-up it's merged into the layer's tiles once. As a result:
  - overlapping dabs never darken past the stroke's opacity (the opacity behavior people expect)
  - the layer's tiles are untouched until the stroke ends, so the stroke is one history entry and cancelling (Escape mid-stroke) is free
  - the selection mask clips the stroke buffer, so painting respects the selection without per-dab work
- **Variants on one engine:**
  - brush: antialiased round dabs
  - eraser: the same, composited with destination-out
  - pencil: aliased, 1 px Bresenham, no smoothing, as in MS Paint
  - color replace and recolor: v1.x
- **The antialiasing toggle** in the options bar switches the dab and shape rasterizers between coverage and hard edges.
- **Shift+click** draws a straight stroke from the last point, for every painting tool.

## Tools

- **One trait:** pointer down, move, up and cancel; keys; `options()` (what the options bar shows); and `overlay()`, which draws handles, previews, outlines and the brush cursor into the draw list. Tools produce edits; they never change a document directly, so every change goes through history.
- **Shapes stay live** until committed, as in MS Paint: a line, rectangle, ellipse or rounded rectangle keeps editable handles (move, resize, change color, width or fill mode) until you click elsewhere, switch tools or press Enter. Then it's rasterized once into its bounding box with `tiny-skia` and composited into the layer's tiles.
- **Text stays live** the same way, shaped and rasterized with `fude-text`. Its input box is a `fude-editor` instance (an editor inside a shape), so IME, selection, undo and the clipboard work as they do everywhere in fude.
- **Fill and magic wand** share one flood-fill core in `sumi-ops`: tolerance, contiguous or global, sampling the layer or the image. Fill also has a fill-the-selection mode.
- **Color picker** samples the layer or the image, a single pixel or an average.
- **Colors:** primary and secondary (X swaps them), a palette, and a color dialog drawn in the window (hue wheel or square, HSV and RGB sliders, alpha, hex). The dialog is a `fude-kit` widget.

## Effects and adjustments

- **One trait per operation:** a parameter schema, from which the dialog is generated (sliders, checkboxes, choices), and `render_tile(snapshot, coord, params, out)`. Neighborhood effects (blur, sharpen) read through a tile accessor that samples across tile borders, with edge clamping at the canvas bounds.
- **Previews:** while a dialog is open, the visible tiles are rendered first at the view's zoom (from the mips when zoomed out), then the rest at full resolution. Changing a parameter bumps the generation, which cancels the jobs in flight. OK commits only once every tile is done, as one history entry.
- **Scope:** an effect applies to the current layer, clipped by the selection.
- **v1 adjustments:** invert, black and white, sepia, brightness and contrast, hue and saturation, levels, posterize.
- **v1 effects:** Gaussian blur, sharpen, add noise, pixelate.
- **External filters:** the counterpart of fude's external tools. Any program can be a command: sumi writes the layer or selection to the program's stdin as PNG and reads a PNG back from its stdout, as a new history entry. That covers ImageMagick, `pngquant`, `oxipng` and personal scripts in any language, with no plugin API.

## Image operations

- **Resize image** (resample every layer) and **resize canvas** (anchor, extend or crop): Lanczos3, bicubic, bilinear or nearest. `fast_image_resize` if it earns its place in binary size, otherwise our own separable filter in `sumi-ops`.
- **Crop to selection, rotate 90° and 180°, flip** for the image or one layer. Rotations by 90° rewrite tile grids and reuse uniform and empty tiles as they are.
- **Rotate layer by any angle** is a floating-selection transform over the whole layer.

## Files and formats

### The native format

A simple container written by `sumi-codec`, extension `.sumi`:

- a header (magic, version, canvas size, color profile)
- a document table (layer names, order, visibility, opacity, blend modes, locks, the selection)
- per layer, the tile grid: empty and uniform tiles as a few bytes each, pixel tiles as zstd-compressed chunks
- the metadata kept from the original file

Saving compresses tiles in parallel on the pool. Opening shows a flattened preview (stored as a small PNG in the file) immediately, then loads tiles on workers.

### Interchange

| Format | Read | Write | Crate (to evaluate) |
|---|---|---|---|
| PNG | ✓ | ✓ | `png` or `zune-png` |
| JPEG | ✓ | ✓ | `zune-jpeg` to decode, `jpeg-encoder` to encode |
| GIF (first frame) | ✓ | ✓ | `gif` |
| WebP | ✓ | ✓ | `image-webp` |
| BMP, ICO | ✓ | ✓ | hand-written; they're small |
| OpenRaster (.ora) | ✓ | ✓ | zip (stored) + PNG + `stack.xml`; layered interop with Krita and GIMP |
| TIFF | later | later | |

- **Saving to a flat format flattens** and says so in the save prompt. Nothing is silently lost: if the document has more than one layer, saving as PNG asks whether to flatten.
- **Fast first screen for large files:** JPEG's DCT scaling decodes a 1/8 preview almost for free; PNG shows rows as they decode. The full image replaces the preview when it's in, and becomes editable then.
- **Metadata pass-through:** the ICC profile, EXIF and PNG text chunks are kept and written back when saving in the same format.

### Never losing work

- **Atomic saves,** as in fude: the original is never truncated before the new file is safely on disk.
- **Hot exit and crash recovery:** the session and every unsaved document are backed up in the native format, two seconds after the last change. Backups are incremental for free: comparing tile `Arc` pointers against the last backup's says exactly which tiles changed, so a stroke on a 24 MP image writes a few tiles, not 96 MB.
- **Fault isolation:** event handling and drawing run inside `catch_unwind`, as in fude.

### The clipboard

Copying, pasting and pasting as a new image are a core MS Paint workflow (screenshots). Image data goes through `arboard`; its `image-data` feature's binary cost is measured before adopting it, with a hand-written PNG/DIB conversion as the fallback. Pasting creates a floating selection.

## Commands

As in fude: everything is a named command (`tool.brush`, `edit.undo`, `image.resize`, `layer.add`, `layer.merge_down`, `adjust.hue_saturation`, `effect.gaussian_blur`, `view.zoom_in`, `view.actual_size`, `view.fit`), and keybindings, menus, the context menu and the command palette are front-ends over one table. Commands are also the seam for any future scripting.

## Large images

v1 holds images in memory and keeps every operation on the UI thread independent of their size:

- **Loading** decodes on workers, showing a preview first ([Files and formats](#files-and-formats)).
- **Rendering** costs O(viewport): the composite cache, mips and the presenter never touch off-screen tiles.
- **Editing** costs O(changed tiles) for memory, history and backups.
- **Images over 1 GB of pixels** (about 16k × 16k) ask before opening.
- **Later:** paging cold tiles to disk. Tiles make this an addition behind `sumi-image`'s API, not a rewrite.

## Accessibility

Through `fude-kit` and AccessKit, as in fude: every widget (toolbox, options bar, panels, dialogs) describes itself. The canvas is an image with a name (the document), its size, the current tool and the cursor position, and announces commands as they run ("Gaussian Blur applied"). Layers and history panels are lists with selectable items.

## Extensibility

No plugin API in v1, for fude's reasons: an API is a compatibility promise, third-party code can't be held to the "no O(n) on the UI thread" rule, plugins cost startup, and Rust has no stable ABI.

1. **Built in:** the effects and adjustments people install plugins for.
2. **Data, not code** *(later)*: palettes (GIMP `.gpl`), brush presets and themes in the config directory.
3. **External filters** ([Effects and adjustments](#effects-and-adjustments)).
4. **MCP** *(stretch)*: AI agents view and edit images through the command table ([MCP server](#mcp-server-stretch)).

Commands remain the seam if an embedded runtime is ever needed.

## MCP server (stretch)

Lets an AI agent (Claude Code, the Claude desktop app, any MCP client) look at an image and edit it, while the user watches in the window and can undo anything.

### Shape

- **A separate binary, `sumi-mcp`,** that MCP clients start over stdio. This keeps the protocol code (JSON-RPC, JSON schemas, base64 images) out of sumi's binary and its startup.
- **Two modes, same tools:**
  - **Attached:** if sumi is running, `sumi-mcp` connects to it through the single-instance channel (loopback TCP and a token, as in fude) and works on the open documents. Edits show up live in the window and in the history panel, and are undoable.
  - **Headless:** if it isn't, `sumi-mcp` links the headless crates (`sumi-image`, `sumi-brush`, `sumi-ops`, `sumi-codec`) and edits files directly, for scripts and CI. It's the same code underneath, because everything is a command.
- **No async runtime.** MCP over stdio is newline-delimited JSON-RPC, so a hand-written loop with `serde_json` is a few hundred lines, far smaller than an SDK that brings in tokio. Follow the current MCP spec revision at the time it's implemented.

### Threads

In attached mode, requests arrive on the channel's thread and are posted to the UI thread as commands through winit's event loop proxy, so nothing touches a document off the UI thread. Long operations (effects, saves) go to workers as usual, and the reply is sent once the result is applied. A `view` request takes a snapshot and renders on a worker, so it never stalls painting.

### Tools

Generated from the command table where possible, so a new command becomes an MCP tool for free (effects already have parameter schemas for their dialogs). Plus document-level tools:

| Tool | |
|---|---|
| `list_documents` | Open documents: id, name, path, size, unsaved changes |
| `new_image`, `open_image`, `save`, `export` | Files |
| `describe` | Canvas size; layers (name, visibility, opacity, blend mode, lock); selection bounds; primary and secondary colors; the document version |
| `view` | A PNG of the composite, one layer or a region, downscaled to `max_size` (default 1024 px on the long edge); optional coordinate grid and transparency checkerboard |
| `sample` | Colors at points, or a small region's pixels |
| `draw` | Lines, rectangles, ellipses, polygons and text: color, width, fill mode, antialiasing |
| `stroke` | A brush, pencil or eraser stroke along a list of points, with size, hardness and opacity |
| `fill` | Flood fill at a point: color, tolerance, mode |
| `select` | Rectangle, ellipse, polygon, magic wand at a point, all, none, invert; combine mode |
| `layer` | Add, delete, duplicate, reorder, rename, set visibility, opacity and blend mode, merge down, flatten |
| `transform` | Resize the image or canvas, crop, rotate, flip, move a selection's pixels |
| `apply` | An adjustment or effect by name with parameters |
| `list_commands`, `run_command` | Every named command and its parameter schema; run any of them |
| `history`, `undo`, `redo` | The history list, and moving through it |
| `begin_group`, `end_group` | Group several edits into one history entry |

**Resources:** each open document's composite and layers as `sumi://` resources, with change notifications on new versions, so a client can re-read after the user paints.

### Designed for agents

- **Canvas coordinates everywhere,** in pixels with the origin at the top left. `view` can draw a labeled grid, so a model can locate what it sees, and every `view` reports its scale relative to the canvas.
- **Small images by default.** `view` downscales and crops: a full 24 MP image is no more useful to a model than a 1024 px one and costs far more tokens. Region views give detail where it's needed.
- **Versions in every reply.** Edits can pass `if_version` and fail cleanly if the user changed the image in between; the agent re-reads and tries again.
- **Actionable errors:** out of bounds, unknown layer, locked layer, each with what is valid.

### Safety and control

- **Off by default.** A setting turns on attached mode. While a client is connected, the window shows an indicator with a button to disconnect it.
- **Everything is undoable.** MCP edits are ordinary history entries labeled with their source ("Gaussian Blur (MCP)"), so a bad edit is one Ctrl+Z away.
- **Local only:** the channel listens on loopback and requires the per-session token, as fude's single instance does.
- **Files:** in attached mode, saving to a new path, or overwriting a file the document didn't come from, asks in the window first (a setting can allow it). Headless mode writes where it's told, atomically.
- **The user comes first:** the user is never blocked by an agent's request. If both edit at once, the agent's `if_version` check fails and it re-reads.

## Platform support

| | Windows | macOS | Linux | BSD |
|---|---|---|---|---|
| Window and input | winit | winit | winit (X11 + Wayland) | winit |
| Canvas present | softbuffer | softbuffer; Metal presenter if phase 0 requires | softbuffer | softbuffer |
| Pinch to zoom | Precision touchpad | native gesture | Wayland gestures; X11 Ctrl+wheel | Ctrl+wheel |
| Clipboard images | ✓ | ✓ | ✓ (X11 and Wayland) | ✓ |
| File dialogs, menus, single instance | as fude | as fude | as fude | as fude |

## Testing

- **Unit and property tests** in every headless crate. `sumi-image`: undo/redo round-trips, copy-on-write sharing (an edit never changes a snapshot), uniform-tile demotion, history budget accounting.
- **Pixel snapshot tests:** blend modes, dabs, shapes, text, every effect and resampler, against checked-in PNGs. CPU output is deterministic, so they compare exactly.
- **Codec round-trips:** opening and saving an unedited image in the same format keeps its pixels and metadata; the native format round-trips every document state.
- **Fuzzing:** `sumi-image` edit sequences, and every decoder (decoders read untrusted files).
- **Benchmarks:** startup, `--bench-canvas` (pan and zoom), `--bench-brush` (a scripted stroke at 4K, 10 layers), fill, effects, open and save, on a generated image corpus ([xtask](xtask)).
- **UI test:** `cargo xtask ui-test` drives the real window (as fude's does): paint, fill, select, undo, save, and check the saved file's pixels.
- **CI** on Windows, macOS and Linux, plus FreeBSD in a VM: formatting, clippy, tests, a release build, the benchmarks, failing a missed budget on Linux.

## Scope

**v1**

- Files: tabs, open and save in the formats above, recent files, drag and drop, hot exit, single instance, clipboard.
- Tools: pencil, brush, eraser, fill, line, rectangle, ellipse, rounded rectangle, text, color picker, rectangle select, ellipse select, lasso select, magic wand, move selection, move pixels, zoom, pan.
- Layers: add, delete, duplicate, reorder, merge down, flatten, visibility, opacity, blend modes (normal, multiply, screen, overlay, darken, lighten, additive, difference), lock, properties.
- History: undo and redo, a history panel to jump to any state.
- Image: resize image and canvas, crop to selection, rotate, flip.
- Adjustments and effects: the v1 lists above, and external filters.
- View: zoom (fit, actual size, pinch, Ctrl+wheel), pixel grid, rulers, light and dark.

**v1.x:** pen pressure, curves, gradients, clone stamp, color replace, more effects (motion blur, emboss, outline), animated GIF frames as layers.

**Stretch goals:**

- **Layers:** layer masks, lock transparency, clipping layers, layer groups, alpha to selection ([Layers and transparency](#stretch-goals)).
- **MCP:** a `sumi-mcp` server so AI agents can view and edit images, headless or attached to the open window ([MCP server](#mcp-server-stretch)).

**Later:** paging tiles to disk for huge images, 16-bit per channel, color management (converting on load), live previews of heavy effects on the GPU, TIFF.

**Non-goals:** a plugin API, non-destructive adjustment layers, vector editing, CMYK and print workflows, RAW development, animation timelines.

## Roadmap

| Phase | Deliverable |
|---|---|
| 0. Skeleton and budgets *(done)* | Split `fude-kit` out of `fude-ui` (fude passes its tests and budgets afterwards); the sumi workspace; a window showing a tiled canvas with pan and zoom through the CPU presenter; `--bench-startup`, `--bench-canvas`; CI. **Go/no-go on CPU presenting per platform:** go on Linux; Windows and macOS report from CI. |
| 1. Image model *(done)* | `sumi-image`: tiles, copy-on-write, the document tree, history with its budget, selection masks, blend modes; property tests and fuzzing. Plus the composite cache (`sumi-ops`) and a 10-layer benchmark document. |
| 2. Painting *(done)* | `sumi-brush`: dab engine, stroke buffer, pencil, brush, eraser; colors and the color dialog; PNG and JPEG; the toolbox and options bar. A usable MS Paint. Plus partial redraws (present with damage), atomic saves, and the UI test. |
| 3. Core tools *(done)* | Selections and floating selections, shapes, text, fill, magic wand, color picker, clipboard, tabs, the native format, hot exit. Floating selections move by whole pixels; scaling and rotating them come with phase 4. |
| 4. Paint.NET parts | Layers and the layers panel, the history panel, adjustments and effects with previews, external filters, resize, rotate, crop, OpenRaster, GIF, WebP, BMP, ICO. |
| 5. Large images and polish | Mips, previews while loading, budgets on the large-image corpus, accessibility, the GPU presenter if phase 0 called for it. |
| 6. Release | Packaging as fude does it: macOS bundle and notarization, Windows portable build and installer, Linux AppImage and Flatpak. |
| 7. Stretch | Layer masks, lock transparency, clipping layers, groups. `sumi-mcp` headless mode first (plain library calls, easy to test), then attached mode over the single-instance channel. |

## Risks

| Risk | Mitigation |
|---|---|
| Pen pressure: winit's tablet support is thin | Mouse-first v1. Pressure (v1.x) goes behind `fude-platform`, possibly with a small per-OS input module (WinTab/Windows Ink, NSEvent pressure, libinput/Wayland tablet) |
| CPU pan and zoom at 4K/5K and 120 Hz; macOS present cost | Composite cache, mips and a parallel sampler; measured in phase 0; a narrow, lazy GPU presenter behind `CanvasPresenter` as plan B ([Rendering](#rendering)) |
| Color management (wide-gamut photos look washed out when treated as sRGB) | v1 assumes sRGB and keeps ICC profiles intact; converting on load is a later goal |
| Huge images (20k × 20k is 1.6 GB of RGBA) | Ask before opening; tiles allow paging to disk later |
| Correctness of blend modes, resampling and premultiplied alpha | Pixel snapshot tests from phase 1 |
| Decoders and untrusted files | Pure-Rust decoders, fuzzed; size limits checked before allocating |
| Premultiplied RGBA8 loses color precision at very low alpha: lowering a layer's alpha to 1 % and raising it again changes its colors | Opacity and masks never bake into pixels, so only destructive alpha edits are affected; 16-bit per channel (later) removes it |
| An agent's edits over MCP are wrong or destructive | Off by default; every edit is a labeled history entry; `if_version` checks; asks before overwriting files in attached mode |
| MCP spec churn | A separate binary with a small, hand-written protocol layer, updated without touching sumi itself |
| Splitting `fude-kit` out of fude disturbs fude | Done as one change in fude with its full test suite and budgets; sumi pins fude by revision |

## Dependencies

Shared with fude (already evaluated there): `winit`, `softbuffer`, `rfd`, `arboard`, `muda`, `fontique`, `harfrust`, `swash`, `accesskit`, `accesskit_winit`, `toml`.

To evaluate for sumi, each for startup, RAM and binary size when introduced:

| Crate | Purpose | Used in |
|---|---|---|
| `tiny-skia` (in use, without its PNG feature) | Antialiased paths for shapes | sumi-brush |
| `lz4_flex` | Compressing old history tiles (deferred) | sumi-image |
| `ruzstd` (in use: its fastest level, about zstd level 1) | Native-format tile chunks | sumi-codec |
| `png` (in use) | PNG | sumi-codec |
| `zune-jpeg`, `jpeg-encoder` (in use) | JPEG | sumi-codec |
| `gif` | GIF | sumi-codec |
| `image-webp` | WebP | sumi-codec |
| `fast_image_resize` | SIMD resampling | sumi-ops |
| `wide` | SIMD where autovectorization falls short | sumi-image, sumi-brush, sumi-ops |
| `zip` (stored entries only) | OpenRaster | sumi-codec |
| `serde_json` | MCP's JSON-RPC (stretch); not linked into `sumi` itself | sumi-mcp |

The binary budget is fude's 12 MB. sumi drops syntect and its grammars (2.4 MB in fude), which pays for the codecs.

## Open decisions

Defaults taken so work can start; each can be revisited.

| Decision | Default | Alternative |
|---|---|---|
| Repository | A new `HYPEWORKS/sumi` repo depending on fude's crates by git revision. For now by path, to a checkout of fude next to sumi's (CI checks out fude's main beside it), while sumi still needs changes in fude | A monorepo with fude, so a `fude-kit` change can't break one app without the other noticing. Easy to move to later |
| Pen pressure | v1.x | v1, which pulls tablet input into phase 2 |
| Native format | `.sumi` (tiled, fast, incremental), with OpenRaster for interop | OpenRaster as the only layered format: simpler, but saves are slower on large images |
| Name | sumi | |
| MCP attached mode | Off until turned on in the settings | On whenever sumi is running, with the connection indicator only |

## Decision log

| Date | Decision |
|---|---|
| 2026-11-27 | Rust, sharing fude's text, render and platform crates and a `fude-kit` split out of `fude-ui`. |
| 2026-11-27 | Layers are sparse grids of 64×64 copy-on-write tiles (empty, uniform or pixels), RGBA8 premultiplied sRGB. |
| 2026-11-27 | A document is a persistent tree; undo is a list of roots, capped by a byte budget. |
| 2026-11-27 | Pixels live on the CPU. The canvas is drawn by a CPU presenter first. A GPU presenter is built only if phase 0 measurements require it on a platform, and then only for sampling and presenting: started lazily after the first frame, optional, one-way (no readback). |
| 2026-11-27 | Brush strokes accumulate in a stroke buffer (by maximum) and merge into the layer on pointer-up: one history entry per stroke. |
| 2026-11-27 | Shapes and text stay editable until committed, as in MS Paint. |
| 2026-11-27 | Fills and magic wand always run on a worker. |
| 2026-11-27 | No plugin API in v1. Extensibility through built-in effects, data files and external filters (PNG over stdin and stdout). |
| 2026-11-27 | Apache-2.0 license, as fude. |
| 2026-11-28 | Per-pixel alpha, layer opacity and blend modes are v1; layer masks, lock transparency, clipping layers and groups are stretch goals. |
| 2026-11-28 | Phase 0: the CPU presenter is a go on Linux. At 4K every frame of the pan and zoom benchmark fits 120 Hz on 16 cores; on 8, 7% miss, all zoomed out near fit, where sampling (not presenting, 1.7 ms) is the cost. The sampler gets cheaper in phase 5; no GPU presenter for Linux. |
| 2026-11-28 | The presenter samples straight into the frame the platform presents (`Canvas::pixels_mut` in fude-render), before the UI's draw list is rasterized over it, rather than through a new draw command that blits a canvas buffer: no viewport buffer, and no 1.1 ms copy of it per 4K frame. |
| 2026-11-28 | A layer's tiles are a persistent grid: chunks of 16×16 tiles behind `Arc`s, so a snapshot is one reference count and an edit copies at most the chunk list and one chunk of tile handles. |
| 2026-11-28 | Phase 1: the history budget limits only what past states hold beyond the current image (counting the image itself would drop undo steps without freeing memory); lz4 compression of old history tiles is deferred until a measured session needs it. |
| 2026-11-28 | Phase 2: a stroke previews through a working copy of the document and the composite cache, the same path as every edit; frames draw only what changed (the platform reports the buffer's age, and presents the damage). Painting costs 1.1 ms p99 from pointer to frame at 4K over 10 layers. The color dialog lives in sumi-ui until fude needs one; tool icons are drawn from shapes, not shipped. |
| 2026-11-28 | Phase 3: the native format's tiles are zstd through `ruzstd` (pure Rust, its fastest level), after a byte delta per channel; backups and saves reuse compressed tiles by storage, so a backup after a stroke costs what the stroke touched (24 ms against 94 ms for the whole 24 MP, 10-layer document). The selection outline doesn't march, to keep idle CPU at zero. The text tool uses the bundled monospace font, so fude-editor's own layout places its caret. Tabs swap the image in view into the app's fields. Images on the clipboard cost 0.1 MB, measured, so arboard's image support was adopted. |
| 2026-11-28 | MCP as a stretch goal, in a separate `sumi-mcp` binary: headless over the library crates, or attached to a running sumi through the single-instance channel, with every edit an ordinary, labeled history entry. Hand-written JSON-RPC, no async runtime. |
