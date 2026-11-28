//! sumi's brush engine: round dabs stamped along a smoothed path into a stroke buffer,
//! the pencil's single pixels, and merging a stroke into its layer once, when it ends
//! (`ARCHITECTURE.md`, "The brush engine"). No UI dependencies: tested headless.

pub mod dab;
mod stroke;

pub use dab::{DabCache, DabMask};
pub use stroke::{Stroke, StrokeMode, Tip};
