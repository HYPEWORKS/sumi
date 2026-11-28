//! Operations over images, run in parallel over tiles: mip generation for now; effects,
//! adjustments, fill, the magic wand and resampling as the phases land
//! (`ARCHITECTURE.md`, "Effects and adjustments"). No UI dependencies.

pub mod mips;
pub mod par;
