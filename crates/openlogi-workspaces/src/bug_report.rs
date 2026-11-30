//! Redacted diagnostics / bug-report collector for native Workspaces.
//!
//! Always scrubs `$HOME` paths to `<HOME>` and never reads clipboard storage
//! or secrets.

use openlogi_workspaces_core::wire::SkyLightHealth;
use serde::{Deserialize, Serialize};

/// Privacy-safe diagnostics summary exported by Settings → Diagnostics or CLI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactedDiagnosticsReport {
    /// Host operating system identifier.
    pub os: String,
    /// Whether Accessibility is granted.
    pub accessibility_granted: bool,
    /// SkyLight capability diagnostics.
    pub skylight: SkyLightHealth,
    /// Number of connected displays.
    pub display_count: usize,
    /// Number of saved workspace profiles.
    pub profile_count: usize,
    /// Redacted workspace storage root path (`$HOME` replaced with `<HOME>`).
    pub store_root: String,
}

/// Scrub every occurrence of `home_dir` from `input`, replacing it with `<HOME>`.
#[must_use]
pub fn redact_home_paths(input: &str, home_dir: Option<&str>) -> String {
    let Some(home) = home_dir.filter(|h| !h.is_empty()) else {
        return input.to_owned();
    };
    input.replace(home, "<HOME>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_home_directory_paths() {
        let raw = "/Users/alice/Library/Application Support/OpenLogi/workspaces";
        let scrubbed = redact_home_paths(raw, Some("/Users/alice"));
        assert_eq!(
            scrubbed,
            "<HOME>/Library/Application Support/OpenLogi/workspaces"
        );
        assert!(!scrubbed.contains("alice"));
    }
}
