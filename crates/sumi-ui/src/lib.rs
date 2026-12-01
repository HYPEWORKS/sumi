//! sumi's UI: the canvas view and its presenter, the toolbox, the tool options bar and
//! the color dialog (the layers and history panels, effect dialogs and the rest come
//! with phases 3 and 4), drawn with fude-kit's design system.

pub mod color_dialog;
pub mod icons;
pub mod options;
pub mod parts;
pub mod presenter;
pub mod resize_dialog;
pub mod tabs;
pub mod toolbox;
pub mod view;

pub use color_dialog::{ColorDialog, ColorEvent};
pub use icons::{Icon, Icons};
pub use options::{Curve, OPTIONS_BAR_HEIGHT, OptionEvent, OptionSpec, OptionsBar};
pub use presenter::{CanvasImage, CanvasPresenter, CanvasStyle, CpuPresenter};
pub use resize_dialog::{ResizeDialog, ResizeEvent};
pub use tabs::{TAB_STRIP_HEIGHT, THUMBNAIL, TabEvent, TabInfo, TabStrip};
pub use toolbox::{
    PALETTE, TOOLBOX_WIDTH, ToolButton, Toolbox, ToolboxEvent, ToolboxState, Which, color_of,
    swatch,
};
pub use view::{CanvasView, MAX_ZOOM, MIN_ZOOM, ZOOM_STEPS};
