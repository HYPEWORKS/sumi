# fuzz

`cargo-fuzz` targets for [sumi-image](../crates/sumi-image/README.md) and [sumi-codec](../crates/sumi-codec/README.md). It's a separate workspace, so sumi-image can be built with tiny chunks (the `small-chunks` feature: 2×2 tiles instead of 16×16), which lets the fuzzer's small images span many chunks of the persistent grid.

| Target | Checks |
|---|---|
| `edits` | Random edits (pixels, rectangles, layers added, removed, moved, duplicated, merged; opacity, blend mode, visibility), undo and redo, with and without a small history budget, against a model of plain pixel arrays: every state the history holds composites as the model says |
| `blend` | Every blend mode at every opacity gives valid premultiplied pixels, never more transparent than what's below, and blending with nothing changes nothing |
| `selection` | Rectangles and ellipses combined in every mode agree pixel by pixel with combining their coverage directly; a mask that's a rectangle comes back as one |
| `decode` | Arbitrary bytes (behind each format's magic number: sumi's, PNG, JPEG) never panic the decoders or get past their size limit; whatever decodes encodes again and decodes to the same pixels (sumi's format, PNG) or size (JPEG) |

Needs nightly Rust and [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz):

```sh
cd fuzz
cargo +nightly fuzz run -O edits    # or blend, selection, decode
```

CI runs each target for 45 seconds to catch regressions; long runs happen locally.
