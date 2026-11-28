# sumi 墨

**sumi** ("ink"): a fast, uncomplicated paint program, and [fude](https://github.com/HYPEWORKS/fude)'s companion.

A cross-platform paint program somewhere between MS Paint and Paint.NET: instant startup, instant response at any image size, low memory use. Windows, macOS and Linux, with BSD as a bonus.

> **Status: phase 1.** A window shows a layered, tiled canvas with pan and zoom through the CPU presenter, with the benchmarks that decided it, over the image model: layers with blend modes, a persistent document tree, undo history and selections ([roadmap](ARCHITECTURE.md#roadmap)). Painting comes in phase 2.

- Starts in 11 ms with a blank canvas, at 20 MB of memory and no CPU while idle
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

| | Keys (Cmd instead of Ctrl on macOS) |
|---|---|
| Pan | The wheel (Shift for sideways), a trackpad, the middle button, or Space and drag |
| Zoom | Ctrl+wheel or a pinch at the pointer, Ctrl+= / Ctrl+- in steps, Ctrl+0 to fit, Ctrl+1 for 100% |
| Quit | Ctrl+Q |

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
```

- [ARCHITECTURE.md](ARCHITECTURE.md): goals, budgets, how the crates fit together. Each crate has a README with its own design.
- [xtask](xtask/README.md): the startup and canvas benchmarks (`cargo xtask`).
- [fuzz](fuzz/README.md): fuzzing the image model.

## License

sumi is licensed under the [Apache License 2.0](LICENSE).

Through fude-text it bundles [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono), licensed under the SIL Open Font License 1.1.
