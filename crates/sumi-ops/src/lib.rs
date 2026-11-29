//! Operations over images, split over tiles and cores: the composite cache and mip
//! generation for now; effects, adjustments, fill, the magic wand and resampling as the
//! phases land (`ARCHITECTURE.md`, "Effects and adjustments"). No UI dependencies.

pub mod composite;
pub mod fill;
pub mod mips;
pub mod par;
pub mod transform;

pub use composite::Composite;
