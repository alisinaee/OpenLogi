//! Translated text for the overlay's labels, in the active locale.

use gpui::SharedString;

/// The catalog text for `key` in the active locale.
pub(crate) fn tr(key: &str) -> SharedString {
    SharedString::from(rust_i18n::t!(key).into_owned())
}
