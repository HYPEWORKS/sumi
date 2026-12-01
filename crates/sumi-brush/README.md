# sumi-brush

The brush engine: round dabs stamped along a smoothed path into a stroke buffer, the pencil's single pixels, merging a stroke into its layer once, when it ends, and shapes (`ARCHITECTURE.md`, "The brush engine").

Dependencies: `sumi-image`, `tiny-skia` (without its PNG support). Used by `sumi`; tested headless.

## Dabs

A dab is a round coverage mask ([`DabMask`]) from the brush's diameter and hardness: fully covered within `hardness` of the radius, a smoothstep falloff from there to the edge, and the edge itself antialiased (coverage from the distance to the radius). With antialiasing off, a pixel is in or out by its center. Masks are cached ([`DabCache`]) by size, hardness and the center's offset within its pixel rounded to a quarter pixel, so a stroke at one size stamps the same 16 masks over and over. A hard dab covers its circle's area within 5% (a test).

## Strokes

A [`Stroke`] takes pointer samples in image coordinates:

- **Smoothing:** a centripetal Catmull-Rom spline through the samples, so a stroke stays smooth however the platform batches pointer events. The segment to the newest sample is drawn at once, extending the curve past it in a straight line for its last control point, rather than waiting for the next sample: no event of lag.
- **Spacing:** dabs every 15% of the diameter along the curve (at least a pixel), carrying the remainder from segment to segment, so a fast flick is a line, not dots. The end of a stroke stamps its last point.
- **The stroke buffer:** dabs accumulate into a coverage mask of the stroke's own, by *maximum*, not addition. Overlapping dabs never go past the stroke's opacity, and the layer is untouched until the stroke ends: [`Stroke::apply`] gives a layer tile with the stroke merged (color at coverage × opacity × selection, over the pixels; or for the eraser, destination-out), for the preview each frame and, once, for the commit. Cancelling costs nothing.
- **The selection** clips the merge, tile by tile, so painting respects it without per-dab work.
- **The pencil:** one pixel, aliased, along Bresenham lines between samples, no smoothing, as in MS Paint.
- **Shift+click:** `line_to` draws a straight line from the last point, unsmoothed.

The app keeps a working copy of the document during a stroke and merges the tiles each move dirtied ([sumi](../../sumi/README.md#painting)).

## Shapes

A [`Shape`] is a line, arrow, rectangle, rounded rectangle or ellipse between two points, with an outline width, what's drawn ([`FillMode`]: the outline in the primary color, the inside in the secondary, or both) and antialiasing. `rasterize` draws it with `tiny-skia` in blocks of up to 512×512 pixels and returns a sparse tile grid with its position. The app clips this work to the canvas before placing the shape over the layer. An arrow points from the first endpoint to the second, with an open head sized to its stroke width and length. Lines have round caps, rectangles mitered corners, rounded rectangles quarter circles as cubic curves.

## Modules

| File | |
|---|---|
| `dab.rs` | [`DabMask`] and [`DabCache`] |
| `stroke.rs` | [`Stroke`]: smoothing, spacing, the stroke buffer, merging |
| `shape.rs` | [`Shape`]: lines, rectangles and ellipses through `tiny-skia` |

## Decisions

| Date | Decision |
|---|---|
| 2026-11-28 | The newest segment is drawn with an extrapolated last control point instead of waiting for the next sample: the dab appears under the pointer at once, at the cost of the last few pixels of a curve being slightly less smooth than if it had waited. |
| 2026-11-28 | Coverage accumulates by maximum: a stroke at 50% is 50% wherever it overlaps itself, as people expect from Paint.NET and Photoshop. Flow (build-up within a stroke) would be a separate setting. |

[`DabMask`]: src/dab.rs
[`DabCache`]: src/dab.rs
[`Stroke`]: src/stroke.rs
[`Shape`]: src/shape.rs
[`FillMode`]: src/shape.rs
[`Stroke::apply`]: src/stroke.rs
