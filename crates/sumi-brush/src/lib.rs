//! sumi's brush engine: round dabs stamped along a smoothed path into a stroke buffer,
//! the pencil's single pixels, merging a stroke into its layer once, when it ends, and
//! shapes rasterized with `tiny-skia` (`ARCHITECTURE.md`, "The brush engine"). No UI
//! dependencies: tested headless.

pub mod dab;
mod shape;
mod stroke;

pub use dab::{DabCache, DabMask};
pub use shape::{FillMode, Shape, ShapeKind};
pub use stroke::{Stroke, StrokeMode, Tip};
