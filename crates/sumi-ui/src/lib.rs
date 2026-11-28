//! sumi's UI: the canvas view and its presenter, and (as the phases land) the toolbox,
//! the tool options bar, the colors, layers and history panels, effect dialogs and the
//! status bar, all drawn with fude-kit's design system.

pub mod presenter;
pub mod view;

pub use presenter::{CanvasImage, CanvasPresenter, CanvasStyle, CpuPresenter};
pub use view::{CanvasView, MAX_ZOOM, MIN_ZOOM, ZOOM_STEPS};
