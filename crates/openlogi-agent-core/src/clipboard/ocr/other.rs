//! Non-macOS OCR stub.

pub(super) fn recognize_image_text(_image_bytes: &[u8]) -> Option<String> {
    None
}
