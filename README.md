# sumi 墨

**sumi** ("ink"): a fast, uncomplicated paint program, and [fude](https://github.com/HYPEWORKS/fude)'s companion.

A cross-platform paint program somewhere between MS Paint and Paint.NET: instant startup, instant response at any image size, low memory use. Windows, macOS and Linux, with BSD as a bonus.

> **Status: phase 3.** MS Paint's tools: selections (rectangle, ellipse, lasso, magic wand) and moving pixels, the pencil, brush and eraser, fill, shapes, text, the color picker, the clipboard, tabs, undo, sumi's own layered format, PNG and JPEG, and hot exit, over a layered, tiled image model drawn on the CPU ([roadmap](ARCHITECTURE.md#roadmap)). The layers panel, adjustments and effects come in phase 4.

- Starts in 12 ms with a blank canvas, at 21 MB of memory and no CPU while idle
- Paints with about 1 ms from pointer move to frame at 4K, over 10 layers
- Fills a 4000×4000 region in 14 ms
- Hot exit: quitting never asks, and unsaved work comes back
- Pans and zooms a 24 MP, 10-layer image at 120 Hz in a 4K window, drawn on the CPU
- Nearest neighbor zoomed in with a pixel grid from 800%, trilinear from mips zoomed out, a checkerboard under transparency

## Building

Requires Rust 1.100 or later, and a checkout of [fude](https://github.com/HYPEWORKS/fude) next to this one (sumi uses its crates; see [Open decisions](ARCHITECTURE.md#open-decisions)):

```sh
git clone https://github.com/HYPEWORKS/fude ../fude
cargo run --release              # a blank canvas
cargo run --release -- --demo    # a generated 24 MP image
```

## Using

```sh
sumi photo.jpg
```

| | Keys (Cmd instead of Ctrl on macOS) |
|---|---|
| Select | S rectangle, ellipse, lasso (again for the next); M magic wand; V move pixels or the selection; Ctrl+A all, Ctrl+D none, Ctrl+I invert; Ctrl+drag adds, Alt+drag subtracts |
| Paint | P pencil, B brush, E eraser, F fill, K color picker; [ and ] brush size; Shift+click draws a straight line |
| Shapes, text | L line, A arrow, R rectangle (again for rounded), O ellipse, T text; Enter commits |
| Colors | The left button uses the primary color, the right the secondary; X swaps them; click a swatch to edit it |
| Edit | Ctrl+Z undo, Ctrl+Y redo; Ctrl+C, Ctrl+X, Ctrl+V; Delete erases the selection, Backspace fills it |
| New from Clipboard | Click **New from Clipboard** beside the tabs or press Ctrl+Shift+V to open a copied image at its original size. |
| Files and tabs | Ctrl+N new, Ctrl+O open, Ctrl+S save, Ctrl+Shift+S save as (`.sumi` keeps layers), Ctrl+W close, Ctrl+Tab switch, Ctrl+Q quit |
| Canvas size | Click **Resize Canvas…** in the status bar or press Ctrl+Shift+R. Enter the width and height in pixels and choose an anchor. |
| Pan | The wheel (Shift for sideways), a trackpad, the middle button, or Space and drag |
| Zoom | Ctrl+wheel or a pinch at the pointer, Ctrl+= / Ctrl+- in steps, Ctrl+0 to fit, Ctrl+1 for 100% |

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
```

- [ARCHITECTURE.md](ARCHITECTURE.md): goals, budgets, how the crates fit together. Each crate has a README with its own design.
- [xtask](xtask/README.md): the startup, canvas and brush benchmarks and the UI test (`cargo xtask`).
- [fuzz](fuzz/README.md): fuzzing the image model and the decoders.

## License

sumi is licensed under the [Apache License 2.0](LICENSE).

Through fude-text it bundles [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono), licensed under the SIL Open Font License 1.1.
