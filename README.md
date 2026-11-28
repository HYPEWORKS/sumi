# sumi 墨

**sumi** ("ink"): a fast, uncomplicated paint program, and [fude](https://github.com/HYPEWORKS/fude)'s companion.

A cross-platform paint program somewhere between MS Paint and Paint.NET: instant startup, instant response at any image size, low memory use. Windows, macOS and Linux, with BSD as a bonus.

> **Status: phase 2.** A usable MS Paint: the pencil, brush and eraser with undo, colors from a palette or the color dialog, PNG and JPEG, over a layered, tiled image model drawn on the CPU ([roadmap](ARCHITECTURE.md#roadmap)). Selections, shapes, text, fill, the clipboard and tabs come in phase 3.

- Starts in 12 ms with a blank canvas, at 21 MB of memory and no CPU while idle
- Paints with about 1 ms from pointer move to frame at 4K, over 10 layers
- Pans and zooms a 24 MP, 10-layer image at 120 Hz in a 4K window, drawn on the CPU
- Nearest neighbor zoomed in with a pixel grid from 800%, trilinear from mips zoomed out, a checkerboard under transparency

## Building

Requires Rust 1.100 or later, and a checkout of [fude](https://github.com/HYPEWORKS/fude) next to this one (sumi uses its crates; see [Open decisions](ARCHITECTURE.md#open-decisions)):

```sh
git clone https://github.com/HYPEWORKS/fude ../fude   # with the fude-kit split
cargo run --release              # a blank canvas
cargo run --release -- --demo    # a generated 24 MP image
```

## Using

```sh
sumi photo.jpg
```

| | Keys (Cmd instead of Ctrl on macOS) |
|---|---|
| Tools | P pencil, B brush, E eraser, H pan, Z zoom; [ and ] brush size |
| Colors | Left button paints the primary color, right the secondary; X swaps them; click a swatch to edit it |
| Paint | Shift+click draws a straight line from where the last stroke ended; Escape abandons a stroke |
| Edit | Ctrl+Z undo, Ctrl+Y or Ctrl+Shift+Z redo |
| Files | Ctrl+N new, Ctrl+O open, Ctrl+S save, Ctrl+Shift+S save as, Ctrl+Q quit |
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
