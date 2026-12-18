//! sumi's own accessibility parts, beside fude-kit's: the kinds of `Part::App` its
//! widgets use.

pub const CANVAS: u16 = 0;
pub const TOOLBOX: u16 = 1;
/// Tool button `i`.
pub const TOOL: u16 = 2;
/// The primary (0) and secondary (1) colors, and the swap button (2).
pub const COLOR: u16 = 3;
/// Palette color `i`.
pub const PALETTE: u16 = 4;
pub const OPTIONS_BAR: u16 = 5;
/// The options bar's option `i`.
pub const OPTION: u16 = 6;
pub const COLOR_DIALOG: u16 = 7;
/// The color dialog's hue, saturation, value and alpha sliders.
pub const COLOR_SLIDER: u16 = 8;
/// A dialog's OK (0) and Cancel (1).
pub const DIALOG_BUTTON: u16 = 9;
pub const TABS: u16 = 10;
/// Tab `i`, and its close button.
pub const TAB: u16 = 11;
pub const TAB_CLOSE: u16 = 12;
pub const RESIZE_CANVAS: u16 = 13;
pub const RESIZE_DIALOG: u16 = 14;
/// Which point of the artwork stays fixed, in row-major order.
pub const ANCHOR: u16 = 15;
pub const NEW_FROM_CLIPBOARD: u16 = 16;
