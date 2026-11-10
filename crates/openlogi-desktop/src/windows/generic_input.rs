//! The "Any mouse" window: bindings for mice OpenLogi does not identify.

use gpui::{App, SharedString, Size, px};

use crate::features::generic_input::view::GenericInputView;
use crate::windows;

/// Opens the "Any mouse" window, or focuses it if it is already open.
pub fn open(cx: &mut App) {
    windows::open_or_focus(
        |reg| &mut reg.generic_input,
        window_title(),
        Size::new(px(620.), px(640.)),
        GenericInputView::new,
        cx,
    );
}

/// The window's native title, shared by open and the live-language retitle.
pub(crate) fn window_title() -> SharedString {
    tr!("generic_input.title")
}
