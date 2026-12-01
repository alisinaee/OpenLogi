//! Stage Manager geometry types and strip-awareness primitives (pure, wasm-portable).

use serde::{Deserialize, Serialize};

/// Display edge where the Stage Manager thumbnail strip appears when enabled and visible.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StripEdge {
    /// Strip renders along the left edge (default when Dock is on bottom or right).
    #[default]
    Left,
    /// Strip renders along the right edge (e.g. when Dock is pinned to the left edge).
    Right,
}

/// Per-display Stage Manager state and reserved strip geometry.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StageGeometry {
    /// Persistent display UUID.
    pub display_uuid: String,
    /// Whether Stage Manager is globally enabled on this macOS session.
    pub enabled: bool,
    /// Edge occupied by the Stage Manager strip on this display.
    pub strip_edge: StripEdge,
    /// Whether the strip is currently visible rather than auto-hidden.
    pub strip_visible: bool,
    /// Width in points reserved for the strip when visible.
    pub inset_pt: f64,
}
