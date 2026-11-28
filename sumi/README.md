# sumi (the application)

The binary: it wires the library crates together. For now it opens one document (a blank canvas, or a generated 10-layer demo), keeps its history (Ctrl+Z and Ctrl+Y, ready for the edits phase 2 brings), shows its composite through the CPU presenter with pan and zoom, and has the modes the benchmarks use. Documents, tools, commands, files, settings, hot exit and the single instance come with phases 2 and 3.

Dependencies: every sumi library crate, and fude's `fude-kit`, `fude-platform`, `fude-render` and `fude-text`.

## Command line

```
sumi [OPTIONS]
  --demo        open a generated 24 MP, 10-layer image instead of a blank canvas
```

- **A blank canvas** is 1920×1080 and white, as MS Paint opens: all uniform tiles, so it holds no pixel memory.
- **Development flags:** `--bench-startup`, `--bench-canvas` (with `--headless`), `--screenshot <PATH>` (with `--zoom <PERCENT>`), sized by `--size WxH` and `--scale`. `--size` also sizes the window when given. See [xtask](../xtask/README.md) for the benchmarks built on them, and `sumi --help` for the full list.

## The window

The canvas fills the window above the status bar, which shows the pixel under the pointer, the image's size and the zoom. The status bar comes from fude-kit, in fude's Sumi and Washi themes, following the OS's light or dark appearance.

| | Keys (Cmd instead of Ctrl on macOS) |
|---|---|
| Pan | The wheel (Shift for sideways), a trackpad, the middle button, or Space and drag |
| Zoom | Ctrl+wheel or a pinch at the pointer, Ctrl+= / Ctrl+- in steps, Ctrl+0 to fit, Ctrl+1 for 100% |
| Quit | Ctrl+Q |

## Fault isolation

Event handling, drawing and building the accessibility tree run inside `catch_unwind` (`main.rs`), as in fude: a bug costs an error message or a frame, not the image. The release profile keeps `panic = "unwind"` for this.

## Accessibility

The window's tree has the canvas (an image, named for the document and its size) and the status bar, through fude-kit. sumi's own widgets are `Part::App` kinds numbered in `app.rs` (`parts`).

## Modules

| File | |
|---|---|
| `main.rs` | Startup, the window, fault isolation, the modes without a window |
| `args.rs` | The command line |
| `app.rs` | The application: the image, the canvas view, input, drawing |
| `bench_canvas.rs` | `--bench-canvas`: the phase 0 go/no-go |
| `demo.rs` | The generated 24 MP, 10-layer document for `--demo` and the benchmark |

## Decisions

| Date | Decision |
|---|---|
| 2026-11-28 | sumi opens on a blank white 1920×1080 canvas, as MS Paint does, rather than an empty window: painting can start at once. |
| 2026-11-28 | Ctrl+0 fits the image and Ctrl+1 shows it at 100%, as in Photoshop and GIMP (Paint.NET uses Ctrl+B and Ctrl+0). |
