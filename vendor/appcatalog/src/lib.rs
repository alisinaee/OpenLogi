//! Cross-platform discovery and identity for desktop applications.
//!
//! `appcatalog` deliberately separates registered applications from runtime
//! foreground observations. Presentation names are not identities: macOS uses
//! bundle identifiers, Windows uses executable paths, and Linux uses either
//! X11 `WM_CLASS` or Wayland application IDs.

mod error;
mod model;
mod platform;

pub use error::{Error, Result};
pub use model::{
    Application, ApplicationIdentity, ForegroundApplication, IconBitmap, IconSource, IdentityKind,
};

/// Discover desktop applications registered with the current operating system.
///
/// Discovery is best effort. A malformed individual registration is skipped;
/// an error is returned only when the platform catalog itself cannot be read.
/// Portable applications without an operating-system registration may not be
/// present.
///
/// # Errors
///
/// Returns an error when the current platform is unsupported or its catalog
/// cannot be accessed.
pub fn applications() -> Result<Vec<Application>> {
    platform::applications()
}

/// Observe the application that owns the foreground window right now.
///
/// This is a snapshot, not an event subscription. Consumers attributing an
/// input event should query as close to that event as possible.
///
/// # Errors
///
/// Returns an error when the current platform is unsupported or its foreground
/// application service cannot be queried. `Ok(None)` means there is currently
/// no observable foreground application.
pub fn foreground_application() -> Result<Option<ForegroundApplication>> {
    platform::foreground_application()
}

/// Render an application's icon at `size` × `size` pixels.
///
/// The identity resolves through the platform's application registry — on
/// macOS a bundle identifier is looked up via Launch Services and the icon
/// Finder shows is redrawn at the requested size, so the result stays orders
/// of magnitude smaller than the registration's largest rendition. The pixels
/// come back as an [`IconBitmap`] — straight-alpha RGBA8, ready for a GPU
/// texture or an image encoder without another decode step. The call does
/// blocking platform work and is safe to run off the main thread.
///
/// `Ok(None)` means no icon can be rendered: the identity's namespace does
/// not belong to this platform, no installed application matches it, or the
/// platform backend does not implement icon rendering yet (currently Linux
/// and Windows).
///
/// # Errors
///
/// Returns an error when the current platform is unsupported or its icon
/// services fail.
pub fn application_icon(identity: &ApplicationIdentity, size: u32) -> Result<Option<IconBitmap>> {
    platform::application_icon(identity, size)
}
