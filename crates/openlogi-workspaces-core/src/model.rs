//! Geometry, display identity, application references, and Space models.
//!
//! Every rectangle uses **global top-left coordinates** (origin at the top-left
//! of the primary display, matching `CGWindowList` and `AXUIElement`).

use serde::{Deserialize, Serialize};

/// A 2D point in global top-left display coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    /// Horizontal offset in points.
    pub x: f64,
    /// Vertical offset in points.
    pub y: f64,
}

impl Point {
    /// Construct a point at `(x, y)`.
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// A 2D size in logical points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Size {
    /// Width in points.
    pub width: f64,
    /// Height in points.
    pub height: f64,
}

impl Size {
    /// Construct a size of `(width, height)`.
    #[must_use]
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// A rectangle in global top-left coordinates (or normalized `0.0..=1.0` fractions).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    /// Left edge X coordinate.
    pub x: f64,
    /// Top edge Y coordinate.
    pub y: f64,
    /// Width in points (or normalized fraction).
    pub width: f64,
    /// Height in points (or normalized fraction).
    pub height: f64,
}

impl Rect {
    /// Construct a rectangle from origin and dimensions.
    #[must_use]
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Right edge X coordinate (`x + width`).
    #[must_use]
    pub fn max_x(self) -> f64 {
        self.x + self.width
    }

    /// Bottom edge Y coordinate (`y + height`).
    #[must_use]
    pub fn max_y(self) -> f64 {
        self.y + self.height
    }

    /// Horizontal midpoint.
    #[must_use]
    pub fn mid_x(self) -> f64 {
        self.x + self.width * 0.5
    }

    /// Vertical midpoint.
    #[must_use]
    pub fn mid_y(self) -> f64 {
        self.y + self.height * 0.5
    }

    /// Whether `point` lies inside or on the boundary of this rectangle.
    #[must_use]
    pub fn contains_point(self, point: Point) -> bool {
        point.x >= self.x && point.x <= self.max_x() && point.y >= self.y && point.y <= self.max_y()
    }

    /// Origin point `(x, y)`.
    #[must_use]
    pub const fn origin(self) -> Point {
        Point::new(self.x, self.y)
    }

    /// Dimensions `(width, height)`.
    #[must_use]
    pub const fn size(self) -> Size {
        Size::new(self.width, self.height)
    }
}

/// Stable hardware/OS description of a connected monitor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DisplayIdentity {
    /// Persistent display UUID (`CGDisplayCreateUUIDFromDisplayID` on macOS).
    pub uuid: String,
    /// Human-readable localized display name.
    pub name: String,
    /// Hardware vendor ID (`0` when unknown).
    pub vendor_id: u32,
    /// Hardware model ID (`0` when unknown).
    pub model_id: u32,
    /// Hardware serial number (`0` when unknown).
    pub serial: u32,
    /// Full display frame in global top-left coordinates.
    pub frame: Rect,
    /// Usable work area excluding menu bar and Dock.
    pub visible_frame: Rect,
    /// Whether this is the primary display.
    pub is_main: bool,
    /// Whether this is an internal laptop panel.
    pub is_built_in: bool,
    /// Backing scale factor (e.g. `2.0` for Retina).
    pub scale: f64,
}

/// Reference to an application captured in or targeted by a workspace profile.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AppRef {
    /// Platform bundle identifier (e.g. `com.apple.Safari`), if known.
    pub bundle_id: Option<String>,
    /// Display name of the application.
    pub name: String,
    /// Optional `.app` bundle path fallback when launching without a bundle ID.
    pub path: Option<String>,
}

impl AppRef {
    /// Construct an application reference from bundle ID and name.
    #[must_use]
    pub fn new(bundle_id: Option<&str>, name: impl Into<String>) -> Self {
        Self {
            bundle_id: bundle_id.map(str::to_owned),
            name: name.into(),
            path: None,
        }
    }

    /// Canonical lowercase key identifying this app (bundle ID when present,
    /// otherwise `name:<lowercase-name>`).
    #[must_use]
    pub fn identity_key(&self) -> String {
        if let Some(bundle_id) = self.bundle_id.as_deref()
            && !bundle_id.is_empty()
        {
            return bundle_id.to_ascii_lowercase();
        }
        format!("name:{}", self.name.to_ascii_lowercase())
    }

    /// Whether this is OpenLogi itself (any of its bundled processes), whose
    /// windows — the switcher, the overlays — never count as the user's
    /// front window or as a window to arrange.
    #[must_use]
    pub fn is_openlogi(&self) -> bool {
        self.bundle_id
            .as_deref()
            .is_some_and(|b| b.starts_with("org.openlogi."))
            || self.name.eq_ignore_ascii_case("OpenLogi")
    }
}

/// Kind of macOS Space reported by SkyLight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SpaceKind {
    /// Standard Desktop Space (SkyLight type `0`).
    Desktop,
    /// Native full-screen app or Split View Space (SkyLight type `4`).
    Fullscreen,
    /// Any other system Space type, carrying the raw SkyLight type code.
    Other(i32),
}

impl SpaceKind {
    /// Construct a [`SpaceKind`] from SkyLight's raw integer `type` field.
    #[must_use]
    pub const fn from_raw(raw: i32) -> Self {
        match raw {
            0 => Self::Desktop,
            4 => Self::Fullscreen,
            other => Self::Other(other),
        }
    }

    /// Raw SkyLight integer `type` code.
    #[must_use]
    pub const fn raw_type(self) -> i32 {
        match self {
            Self::Desktop => 0,
            Self::Fullscreen => 4,
            Self::Other(raw) => raw,
        }
    }
}

/// One live Space on a display, in Mission Control order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceInfo {
    /// SkyLight `ManagedSpaceID` (`id64`).
    pub id: u64,
    /// Space UUID (may be empty for the first Desktop of a display).
    pub uuid: String,
    /// Desktop, full-screen, or system Space.
    pub kind: SpaceKind,
    /// 0-based position on its display in Mission Control order.
    pub index: u32,
    /// Whether this Space is currently active on its display.
    pub is_current: bool,
    /// PID of the app owning a full-screen Space, if applicable.
    pub full_screen_owner_pid: Option<i32>,
    /// Window IDs belonging to a full-screen / Split View Space.
    pub full_screen_window_ids: Vec<u32>,
    /// Display names of the apps owning a full-screen Space.
    pub owner_app_names: Vec<String>,
}

impl SpaceInfo {
    /// Whether this Space is a macOS Split View holding more than one window.
    #[must_use]
    pub fn is_split_view(&self) -> bool {
        self.kind == SpaceKind::Fullscreen && self.full_screen_window_ids.len() > 1
    }
}

/// All Spaces belonging to one display, in Mission Control order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplaySpaces {
    /// SkyLight display identifier (`"Main"` or the display UUID).
    pub display_identifier: String,
    /// Localized display name when matched against a live screen.
    pub display_name: Option<String>,
    /// Currently active Space ID on this display.
    pub current_space_id: u64,
    /// Ordered Spaces on this display.
    pub spaces: Vec<SpaceInfo>,
}

impl DisplaySpaces {
    /// 1-based "Desktop N" number among Desktop Spaces only (ignoring
    /// full-screen Spaces), or `None` for non-Desktop Spaces.
    #[must_use]
    pub fn desktop_number(&self, space_id: u64) -> Option<u32> {
        let mut desktop_idx = 0_u32;
        for space in &self.spaces {
            if space.kind == SpaceKind::Desktop {
                desktop_idx += 1;
                if space.id == space_id {
                    return Some(desktop_idx);
                }
            }
        }
        None
    }
}

/// Where a saved window sits in Mission Control on its display.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SpacePlacement {
    /// Normal Desktop `number` (1-based among Desktops of its display).
    Desktop {
        /// 1-based Desktop number.
        number: u32,
    },
    /// Native full-screen Space at 0-based `position` in Mission Control order.
    FullScreen {
        /// 0-based position among all Spaces of its display.
        position: u32,
    },
    /// Window assigned to all Desktops.
    AllDesktops,
    /// Space placement could not be determined.
    Unknown,
}

/// Metadata for a live window from the window server catalog (never carries
/// `kCGWindowName` titles so Screen Recording permission is never requested).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CatalogWindow {
    /// Window server ID (`CGWindowID`).
    pub window_id: u32,
    /// Owning process ID.
    pub pid: i32,
    /// Owning app bundle ID, when resolved.
    pub bundle_id: Option<String>,
    /// Owning app display name.
    pub app_name: String,
    /// Global top-left window frame.
    pub frame: Rect,
    /// Window layer (`0` = normal application window).
    pub layer: i32,
    /// Whether the window is currently on-screen.
    pub on_screen: bool,
    /// Space IDs this window belongs to.
    pub space_ids: Vec<u64>,
}

/// Resolve a live window's authoritative [`SpacePlacement`] and owning display
/// UUID from SkyLight's [`DisplaySpaces`] list (resolving `"Main"` against
/// `displays`).
#[must_use]
pub fn resolve_space_and_display(
    space_ids: &[u64],
    spaces: &[DisplaySpaces],
    displays: &[DisplayIdentity],
) -> (SpacePlacement, Option<String>) {
    if space_ids.len() > 1 {
        return (SpacePlacement::AllDesktops, None);
    }
    let Some(&space_id) = space_ids.first() else {
        return (SpacePlacement::Unknown, None);
    };
    let resolve_disp = |id: &str| -> String {
        if id.eq_ignore_ascii_case("Main") {
            displays
                .iter()
                .find(|d| d.is_main)
                .map_or_else(|| id.to_owned(), |d| d.uuid.clone())
        } else {
            id.to_owned()
        }
    };
    for ds in spaces {
        if let Some(num) = ds.desktop_number(space_id) {
            return (
                SpacePlacement::Desktop { number: num },
                Some(resolve_disp(&ds.display_identifier)),
            );
        }
        if let Some(sp) = ds.spaces.iter().find(|s| s.id == space_id)
            && sp.kind == SpaceKind::Fullscreen
        {
            return (
                SpacePlacement::FullScreen { position: sp.index },
                Some(resolve_disp(&ds.display_identifier)),
            );
        }
    }
    (SpacePlacement::Unknown, None)
}
