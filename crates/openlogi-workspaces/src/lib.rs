//! Host runtime, atomic storage, and OS backends for OpenLogi native Workspaces.

#![deny(missing_docs)]

pub mod agent_installer;
pub mod auto_profile;
pub mod bug_report;
pub mod engine;
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "macOS workspace backend interfaces with CoreGraphics, SkyLight SPI, and AXUIElement C FFI"
)]
pub mod macos;
pub mod pin_watcher;
pub mod platform;
pub mod shortcut_runner;
pub mod snap;
pub mod space_backup;
pub mod space_guard;
pub mod store;
pub mod stub;
pub mod virtual_ws;

use std::sync::Arc;

/// Construct the default [`platform::WorkspacePlatform`] for the current host OS.
#[must_use]
pub fn host_platform() -> Arc<dyn platform::WorkspacePlatform> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(macos::MacOsWorkspacePlatform)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(stub::StubWorkspacePlatform)
    }
}
