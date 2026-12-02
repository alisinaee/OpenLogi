//! Pure, host-free Launch Shortcuts model and execution planner (`wasm32`-portable).
//!
//! Shortcuts open apps, folders, files, or URLs onto a symbolic [`DisplayRole`],
//! optional Desktop target, and either an [`AutoLayoutPreset`] across all items or
//! per-item [`WindowPlacement`] recipes.

use openlogi_core::binding::{ActionRingIcon, KeyCombo};
use openlogi_core::workspaces::{
    AutoLayoutPreset, DesktopTarget, DisplayRole, PRESET_LEFT_HALF_ID, PRESET_MAXIMIZE_ID,
    PRESET_RIGHT_HALF_ID, SizeTarget, WindowGaps, WindowPlacement, WindowSizeKind,
    WindowSizePreset,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::arrange::{ArrangeWindow, layout_frames};
use crate::layout::ZoneLayout;
use crate::model::{AppRef, DisplayIdentity, Point, Rect};
use crate::placement::{resolve_display, resolve_size, usable_frame};
use crate::stage_manager::StageGeometry;

/// How a Launch Shortcut lays out windows across its items.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutLayoutMode {
    /// Arrange every acquired window on the shortcut's target display with `AutoLayoutPreset`.
    Auto(AutoLayoutPreset),
    /// Apply each item's own optional [`WindowPlacement`] (falling back to equal slots).
    PerItem,
}

impl Default for ShortcutLayoutMode {
    fn default() -> Self {
        Self::Auto(AutoLayoutPreset::Columns)
    }
}

/// Resource target opened by [`LaunchTarget::Open`].
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Location {
    /// Directory path (defaults to Finder when `app` is `None`).
    Folder(String),
    /// Regular document or bundle path.
    File(String),
    /// HTTP(S) or custom scheme URL (defaults to default web browser when `app` is `None`).
    Url(String),
}

impl Location {
    /// Last path or URL segment used when matching an opened window's `AXDocument` or `AXTitle`.
    #[must_use]
    pub fn last_path_component(&self) -> Option<&str> {
        let raw = match self {
            Self::Folder(p) | Self::File(p) => p.as_str(),
            Self::Url(u) => u.as_str(),
        };
        let trimmed = raw.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        let seg = trimmed.rsplit('/').next().unwrap_or(trimmed);
        (!seg.is_empty()).then_some(seg)
    }
}

/// Target launched or opened by one [`ShortcutItem`].
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchTarget {
    /// Launch or focus an application without passing a document/URL.
    App {
        /// Target application.
        app: AppRef,
    },
    /// Open `location` using `app` (or the system default handler when `None`).
    Open {
        /// Optional explicit handler application.
        app: Option<AppRef>,
        /// Folder, file, or URL to open.
        location: Location,
    },
}

impl LaunchTarget {
    /// Explicit handler app, or default macOS Finder for bare [`Location::Folder`].
    #[must_use]
    pub fn effective_app(&self) -> Option<AppRef> {
        match self {
            Self::App { app } => Some(app.clone()),
            Self::Open { app: Some(a), .. } => Some(a.clone()),
            Self::Open {
                app: None,
                location: Location::Folder(_),
            } => Some(AppRef::new(Some("com.apple.finder"), "Finder")),
            Self::Open { app: None, .. } => None,
        }
    }
}

/// Whether running an item reuses a matching open window or opens a new one.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowPolicy {
    /// Reuse an existing matching window of the app when found.
    #[default]
    ReuseExisting,
    /// Open/launch a new window or tab even when the app already has windows open.
    AlwaysNew,
}

/// One launchable item inside a [`LaunchShortcut`].
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutItem {
    /// Stable item UUID.
    pub id: Uuid,
    /// App or location to launch/open.
    pub target: LaunchTarget,
    /// Optional per-item placement override (used when `ShortcutLayoutMode::PerItem`).
    #[serde(default)]
    pub placement: Option<WindowPlacement>,
    /// Window reuse policy for this item.
    #[serde(default)]
    pub window_policy: WindowPolicy,
}

/// Persisted multi-item Launch Shortcut definition (`shortcuts/<uuid>.json`).
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchShortcut {
    /// Stable shortcut UUID.
    pub id: Uuid,
    /// Display name.
    pub name: String,
    /// Icon rendered in sidebar, switcher, and menus.
    #[serde(default = "default_shortcut_icon")]
    pub icon: ActionRingIcon,
    /// Optional global keyboard shortcut.
    #[serde(default)]
    pub hotkey: Option<KeyCombo>,
    /// Whether this shortcut appears on the App Switcher Workspaces page.
    #[serde(default = "default_true")]
    pub show_in_switcher: bool,
    /// Default target display role.
    #[serde(default)]
    pub display: DisplayRole,
    /// Default target Desktop Space.
    #[serde(default)]
    pub desktop: DesktopTarget,
    /// How item windows are tiled after acquisition.
    #[serde(default)]
    pub layout: ShortcutLayoutMode,
    /// Ordered items opened by this shortcut.
    #[serde(default)]
    pub items: Vec<ShortcutItem>,
    /// Creation timestamp (Unix ms).
    #[serde(default)]
    pub created_at_ms: i64,
    /// Last modification timestamp (Unix ms).
    #[serde(default)]
    pub updated_at_ms: i64,
}

const fn default_shortcut_icon() -> ActionRingIcon {
    ActionRingIcon::Layers
}

const fn default_true() -> bool {
    true
}

impl LaunchShortcut {
    /// Create a compact summary for lists and [`WorkspaceSnapshot`](crate::wire::WorkspaceSnapshot).
    #[must_use]
    pub fn summary(&self) -> LaunchShortcutSummary {
        LaunchShortcutSummary {
            id: self.id,
            name: self.name.clone(),
            icon: self.icon,
            hotkey: self.hotkey.clone(),
            show_in_switcher: self.show_in_switcher,
            item_count: self.items.len(),
            display: self.display.clone(),
            updated_at_ms: self.updated_at_ms,
        }
    }
}

/// Compact metadata describing a saved [`LaunchShortcut`].
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchShortcutSummary {
    /// Shortcut UUID.
    pub id: Uuid,
    /// User-visible name.
    pub name: String,
    /// Icon.
    pub icon: ActionRingIcon,
    /// Global keyboard shortcut, if bound.
    pub hotkey: Option<KeyCombo>,
    /// Whether visible in the App Switcher Workspaces page.
    pub show_in_switcher: bool,
    /// Number of items launched by this shortcut.
    pub item_count: usize,
    /// Primary target display role.
    pub display: DisplayRole,
    /// Last modification timestamp (Unix ms).
    pub updated_at_ms: i64,
}

/// Live host environment inputs consumed by [`plan_shortcut`].
#[derive(Clone, Debug, Default)]
pub struct ShortcutLiveContext {
    /// Connected displays in global top-left coordinates.
    pub displays: Vec<DisplayIdentity>,
    /// Current pointer coordinates (for [`DisplayRole::UnderPointer`]).
    pub pointer: Option<Point>,
    /// Frontmost display UUID (for [`DisplayRole::Current`]).
    pub current_display_uuid: Option<String>,
    /// Per-display Stage Manager insets.
    pub stage: Vec<StageGeometry>,
    /// Global window gaps.
    pub gaps: WindowGaps,
    /// User-configured window size presets.
    pub size_presets: Vec<WindowSizePreset>,
    /// User-configured zone layouts.
    pub layouts: Vec<ZoneLayout>,
}

/// Concrete resolved placement plan for one [`ShortcutItem`].
#[derive(Clone, Debug, PartialEq)]
pub struct ShortcutPlannedItem {
    /// Source item UUID.
    pub item_id: Uuid,
    /// App/folder/file/URL target.
    pub target: LaunchTarget,
    /// Resolved target display UUID.
    pub display_uuid: String,
    /// `true` when the requested [`DisplayRole`] wasn't present and fell back.
    pub display_fell_back: bool,
    /// Target Desktop Space.
    pub desktop: DesktopTarget,
    /// Target global top-left frame.
    pub target_frame: Rect,
    /// Whether this item requests macOS native full screen (`AXFullScreen = true`).
    pub native_full_screen: bool,
    /// Window reuse vs always-new policy.
    pub window_policy: WindowPolicy,
}

/// Dry-run / execution plan returned by [`plan_shortcut`].
#[derive(Clone, Debug, PartialEq)]
pub struct ShortcutPlan {
    /// Shortcut UUID.
    pub shortcut_id: Uuid,
    /// Shortcut name.
    pub shortcut_name: String,
    /// Planned item placements in execution order.
    pub items: Vec<ShortcutPlannedItem>,
    /// Human-readable warnings (e.g. display fallback notices).
    pub fallbacks: Vec<String>,
}

/// Which rule acquired the live window for a shortcut item.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AcquisitionRule {
    /// Reused an already-open matching window (`WindowPolicy::ReuseExisting`).
    ReusedExisting,
    /// Acquired a newly appeared `CGWindowID` created after launching/opening.
    NewWindowId,
    /// Matched `AXDocument` or `AXTitle` against `Location::last_path_component`.
    DocumentOrTitleMatch,
    /// Fell back to the app's frontmost unclaimed window.
    FrontWindow,
    /// No window could be acquired before timeout.
    NotFound,
}

/// Outcome recorded for one item during shortcut execution.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutItemOutcome {
    /// Shortcut item UUID.
    pub item_id: Uuid,
    /// Acquired OS `CGWindowID`, if any.
    pub window_id: Option<u32>,
    /// Matching heuristic that claimed the window.
    pub rule: AcquisitionRule,
    /// Whether the window was successfully placed.
    pub placed: bool,
    /// Optional status/error note.
    pub detail: Option<String>,
}

/// Final report returned by running a [`LaunchShortcut`].
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutRunReport {
    /// Shortcut UUID.
    pub shortcut_id: Uuid,
    /// Outcomes per item in plan order.
    pub outcomes: Vec<ShortcutItemOutcome>,
    /// Display role fallback warnings surfaced during planning.
    pub fallbacks: Vec<String>,
    /// `true` when cancelled mid-run.
    pub cancelled: bool,
}

/// Build a concrete deterministic [`ShortcutPlan`] from `def` and `live`.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive match or pipeline over its cases; each step is short and splitting would only move them apart"
)]
pub fn plan_shortcut(def: &LaunchShortcut, live: &ShortcutLiveContext) -> ShortcutPlan {
    let mut fallbacks = Vec::new();
    let Some(base_pick) = resolve_display(
        &def.display,
        &live.displays,
        live.pointer,
        live.current_display_uuid.as_deref(),
    ) else {
        return ShortcutPlan {
            shortcut_id: def.id,
            shortcut_name: def.name.clone(),
            items: Vec::new(),
            fallbacks: vec!["No connected displays available.".to_owned()],
        };
    };

    if base_pick.fell_back {
        fallbacks.push(format!(
            "Requested display {:?} not found; fell back to {}.",
            def.display, base_pick.display.name
        ));
    }

    let base_stage = live
        .stage
        .iter()
        .find(|s| s.display_uuid.eq_ignore_ascii_case(&base_pick.display.uuid));
    let base_usable = usable_frame(&base_pick.display, base_stage);

    match def.layout {
        ShortcutLayoutMode::Auto(preset) => {
            let synthetic: Vec<ArrangeWindow> = def
                .items
                .iter()
                .enumerate()
                .map(|(i, _)| ArrangeWindow {
                    id: u32::try_from(i + 1).unwrap_or(u32::MAX),
                    pid: 0,
                    frame: Rect::new(
                        base_usable.x + f64::from(u32::try_from(i).unwrap_or(0)) * 20.0,
                        base_usable.y,
                        400.0,
                        300.0,
                    ),
                    min_size: None,
                    is_focused: i == 0,
                })
                .collect();
            let auto_frames = layout_frames(preset, &synthetic, base_usable, live.gaps);
            let mut items = Vec::with_capacity(def.items.len());
            for (idx, item) in def.items.iter().enumerate() {
                let target_frame = auto_frames.get(idx).map_or(base_usable, |(_, r)| *r);
                items.push(ShortcutPlannedItem {
                    item_id: item.id,
                    target: item.target.clone(),
                    display_uuid: base_pick.display.uuid.clone(),
                    display_fell_back: base_pick.fell_back,
                    desktop: def.desktop,
                    target_frame,
                    native_full_screen: false,
                    window_policy: item.window_policy,
                });
            }
            ShortcutPlan {
                shortcut_id: def.id,
                shortcut_name: def.name.clone(),
                items,
                fallbacks,
            }
        }
        ShortcutLayoutMode::PerItem => {
            let count = def.items.len().max(1);
            let fallback_slots: Vec<ArrangeWindow> = (0..count)
                .map(|i| ArrangeWindow {
                    id: u32::try_from(i + 1).unwrap_or(u32::MAX),
                    pid: 0,
                    frame: Rect::new(
                        base_usable.x + f64::from(u32::try_from(i).unwrap_or(0)) * 20.0,
                        base_usable.y,
                        400.0,
                        300.0,
                    ),
                    min_size: None,
                    is_focused: i == 0,
                })
                .collect();
            let default_frames = layout_frames(
                AutoLayoutPreset::Columns,
                &fallback_slots,
                base_usable,
                live.gaps,
            );

            let mut items = Vec::with_capacity(def.items.len());
            for (idx, item) in def.items.iter().enumerate() {
                let (pick, desktop, size_target) = if let Some(pl) = &item.placement {
                    let p = resolve_display(
                        &pl.display,
                        &live.displays,
                        live.pointer,
                        Some(&base_pick.display.uuid),
                    )
                    .unwrap_or_else(|| base_pick.clone());
                    if p.fell_back {
                        fallbacks.push(format!(
                            "Item {} requested display {:?}; fell back to {}.",
                            idx + 1,
                            pl.display,
                            p.display.name
                        ));
                    }
                    (p, pl.desktop, Some(&pl.size))
                } else {
                    (base_pick.clone(), def.desktop, None)
                };

                let st = live
                    .stage
                    .iter()
                    .find(|s| s.display_uuid.eq_ignore_ascii_case(&pick.display.uuid));
                let item_usable = usable_frame(&pick.display, st);
                let native_full_screen = matches!(
                    size_target,
                    Some(SizeTarget::Preset(id))
                        if live
                            .size_presets
                            .iter()
                            .find(|p| p.id == *id)
                            .is_some_and(|p| p.kind == WindowSizeKind::NativeFullScreen)
                );
                let target_frame = if let Some(size) = size_target {
                    resolve_size(
                        size,
                        &live.size_presets,
                        &live.layouts,
                        item_usable,
                        live.gaps,
                        item_usable,
                        None,
                    )
                } else {
                    default_frames.get(idx).map_or(item_usable, |(_, r)| *r)
                };
                items.push(ShortcutPlannedItem {
                    item_id: item.id,
                    target: item.target.clone(),
                    display_uuid: pick.display.uuid,
                    display_fell_back: pick.fell_back,
                    desktop,
                    target_frame,
                    native_full_screen,
                    window_policy: item.window_policy,
                });
            }
            ShortcutPlan {
                shortcut_id: def.id,
                shortcut_name: def.name.clone(),
                items,
                fallbacks,
            }
        }
    }
}

fn template_item_id(shortcut_id: Uuid, idx: u128) -> Uuid {
    Uuid::from_u128(shortcut_id.as_u128() ^ ((idx + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)))
}

/// Template 1: Open 3 Finder folders side-by-side (`~/Downloads`, `~/Documents`, `~/Desktop`).
#[must_use]
pub fn template_three_finder_folders(id: Uuid, now_ms: i64) -> LaunchShortcut {
    let finder = AppRef::new(Some("com.apple.finder"), "Finder");
    let item = |idx: u128, folder: &str| ShortcutItem {
        id: template_item_id(id, idx),
        target: LaunchTarget::Open {
            app: Some(finder.clone()),
            location: Location::Folder(folder.to_owned()),
        },
        placement: None,
        window_policy: WindowPolicy::AlwaysNew,
    };
    LaunchShortcut {
        id,
        name: "3 Finder Folders".to_owned(),
        icon: ActionRingIcon::Layers,
        hotkey: None,
        show_in_switcher: true,
        display: DisplayRole::Current,
        desktop: DesktopTarget::Current,
        layout: ShortcutLayoutMode::Auto(AutoLayoutPreset::Columns),
        items: vec![
            item(0, "~/Downloads"),
            item(1, "~/Documents"),
            item(2, "~/Desktop"),
        ],
        created_at_ms: now_ms,
        updated_at_ms: now_ms,
    }
}

/// Template 2: Open VS Code maximized on Display 2.
#[must_use]
pub fn template_vscode_second_display(id: Uuid, now_ms: i64) -> LaunchShortcut {
    let vscode = AppRef::new(Some("com.microsoft.VSCode"), "Visual Studio Code");
    LaunchShortcut {
        id,
        name: "Code on Display 2".to_owned(),
        icon: ActionRingIcon::Monitor,
        hotkey: None,
        show_in_switcher: true,
        display: DisplayRole::Nth(2),
        desktop: DesktopTarget::Current,
        layout: ShortcutLayoutMode::PerItem,
        items: vec![ShortcutItem {
            id: template_item_id(id, 0),
            target: LaunchTarget::App { app: vscode },
            placement: Some(WindowPlacement {
                display: DisplayRole::Nth(2),
                desktop: DesktopTarget::Current,
                size: SizeTarget::Preset(PRESET_MAXIMIZE_ID),
            }),
            window_policy: WindowPolicy::ReuseExisting,
        }],
        created_at_ms: now_ms,
        updated_at_ms: now_ms,
    }
}

/// Template 3: Safari (Left ½) + Notes (Right ½).
#[must_use]
pub fn template_browser_and_notes(id: Uuid, now_ms: i64) -> LaunchShortcut {
    LaunchShortcut {
        id,
        name: "Browser & Notes".to_owned(),
        icon: ActionRingIcon::Grid,
        hotkey: None,
        show_in_switcher: true,
        display: DisplayRole::Main,
        desktop: DesktopTarget::Current,
        layout: ShortcutLayoutMode::PerItem,
        items: vec![
            ShortcutItem {
                id: template_item_id(id, 0),
                target: LaunchTarget::App {
                    app: AppRef::new(Some("com.apple.Safari"), "Safari"),
                },
                placement: Some(WindowPlacement {
                    display: DisplayRole::Main,
                    desktop: DesktopTarget::Current,
                    size: SizeTarget::Preset(PRESET_LEFT_HALF_ID),
                }),
                window_policy: WindowPolicy::ReuseExisting,
            },
            ShortcutItem {
                id: template_item_id(id, 1),
                target: LaunchTarget::App {
                    app: AppRef::new(Some("com.apple.Notes"), "Notes"),
                },
                placement: Some(WindowPlacement {
                    display: DisplayRole::Main,
                    desktop: DesktopTarget::Current,
                    size: SizeTarget::Preset(PRESET_RIGHT_HALF_ID),
                }),
                window_policy: WindowPolicy::ReuseExisting,
            },
        ],
        created_at_ms: now_ms,
        updated_at_ms: now_ms,
    }
}

/// Template 4: Reference URL + Docs folder side-by-side.
#[must_use]
pub fn template_url_and_docs(id: Uuid, now_ms: i64) -> LaunchShortcut {
    LaunchShortcut {
        id,
        name: "Docs & Browser".to_owned(),
        icon: ActionRingIcon::Applications,
        hotkey: None,
        show_in_switcher: true,
        display: DisplayRole::UnderPointer,
        desktop: DesktopTarget::Current,
        layout: ShortcutLayoutMode::Auto(AutoLayoutPreset::Columns),
        items: vec![
            ShortcutItem {
                id: template_item_id(id, 0),
                target: LaunchTarget::Open {
                    app: None,
                    location: Location::Url("https://docs.rs".to_owned()),
                },
                placement: None,
                window_policy: WindowPolicy::AlwaysNew,
            },
            ShortcutItem {
                id: template_item_id(id, 1),
                target: LaunchTarget::Open {
                    app: None,
                    location: Location::Folder("~/Documents".to_owned()),
                },
                placement: None,
                window_policy: WindowPolicy::AlwaysNew,
            },
        ],
        created_at_ms: now_ms,
        updated_at_ms: now_ms,
    }
}

#[cfg(test)]
mod tests {
    use openlogi_core::workspaces::default_window_size_presets;

    use super::*;

    fn disp(uuid: &str, name: &str, x: f64, width: f64, is_main: bool) -> DisplayIdentity {
        DisplayIdentity {
            uuid: uuid.to_owned(),
            name: name.to_owned(),
            frame: Rect::new(x, 0.0, width, 900.0),
            visible_frame: Rect::new(x, 25.0, width, 875.0),
            vendor_id: 0,
            model_id: 0,
            serial: 0,
            is_main,
            is_built_in: is_main,
            scale: 2.0,
        }
    }

    fn live_ctx(display_count: usize) -> ShortcutLiveContext {
        let mut displays = vec![disp("D1", "Built-in", 0.0, 1440.0, true)];
        if display_count >= 2 {
            displays.push(disp("D2", "External 27", 1440.0, 1920.0, false));
        }
        if display_count >= 3 {
            displays.push(disp("D3", "Side 24", 3360.0, 1440.0, false));
        }
        ShortcutLiveContext {
            displays,
            pointer: Some(Point::new(200.0, 200.0)),
            current_display_uuid: Some("D1".to_owned()),
            stage: Vec::new(),
            gaps: WindowGaps::default(),
            size_presets: default_window_size_presets(),
            layouts: Vec::new(),
        }
    }

    #[test]
    fn plans_all_four_acceptance_examples_cleanly() {
        let ctx2 = live_ctx(2);

        // 1. 3 Finder folders -> 3 ordered left-to-right non-overlapping columns, AlwaysNew.
        let finder3 = template_three_finder_folders(Uuid::from_u128(1), 1);
        let p1 = plan_shortcut(&finder3, &ctx2);
        assert_eq!(p1.items.len(), 3);
        assert!(p1.fallbacks.is_empty());
        assert!(
            p1.items
                .iter()
                .all(|i| i.window_policy == WindowPolicy::AlwaysNew)
        );
        assert!(p1.items[0].target_frame.x < p1.items[1].target_frame.x);
        assert!(p1.items[1].target_frame.x < p1.items[2].target_frame.x);

        // 2. VS Code on Display 2 full size.
        let vscode = template_vscode_second_display(Uuid::from_u128(2), 1);
        let p2 = plan_shortcut(&vscode, &ctx2);
        assert_eq!(p2.items.len(), 1);
        assert_eq!(p2.items[0].display_uuid, "D2");
        assert!(!p2.items[0].display_fell_back);
        assert!((p2.items[0].target_frame.width - 1920.0).abs() < 20.0);

        // 3. Browser (Left 1/2) + Notes (Right 1/2) in PerItem mode.
        let bn = template_browser_and_notes(Uuid::from_u128(3), 1);
        let p3 = plan_shortcut(&bn, &ctx2);
        assert_eq!(p3.items.len(), 2);
        assert!(p3.items[0].target_frame.max_x() <= p3.items[1].target_frame.x + 1.0);

        // 4. URL + Docs -> effective default app None for URL, Finder for Folder.
        let ud = template_url_and_docs(Uuid::from_u128(4), 1);
        let p4 = plan_shortcut(&ud, &ctx2);
        assert_eq!(p4.items.len(), 2);
        assert!(p4.items[0].target.effective_app().is_none());
        assert_eq!(
            p4.items[1]
                .target
                .effective_app()
                .and_then(|a| a.bundle_id)
                .as_deref(),
            Some("com.apple.finder")
        );
    }

    #[test]
    fn display_roles_across_1_2_3_displays_report_fallbacks() {
        let mut sc = template_vscode_second_display(Uuid::from_u128(5), 1);
        sc.display = DisplayRole::Nth(2);

        // 1 display connected -> falls back to D1 and reports fallback.
        let plan1 = plan_shortcut(&sc, &live_ctx(1));
        assert_eq!(plan1.items[0].display_uuid, "D1");
        assert!(plan1.items[0].display_fell_back);
        assert!(!plan1.fallbacks.is_empty());

        // 2 displays -> hits D2 with zero fallbacks.
        let plan2 = plan_shortcut(&sc, &live_ctx(2));
        assert_eq!(plan2.items[0].display_uuid, "D2");
        assert!(!plan2.items[0].display_fell_back);
        assert!(plan2.fallbacks.is_empty());

        // 3 displays asking for Nth(3) -> hits D3.
        sc.display = DisplayRole::Nth(3);
        sc.items[0].placement = None;
        let plan3 = plan_shortcut(&sc, &live_ctx(3));
        assert_eq!(plan3.items[0].display_uuid, "D3");
        assert!(!plan3.items[0].display_fell_back);
    }

    #[test]
    fn location_last_component_extracts_folder_file_or_url_segment() {
        assert_eq!(
            Location::Folder("~/Downloads/".into()).last_path_component(),
            Some("Downloads")
        );
        assert_eq!(
            Location::File("/tmp/report.pdf".into()).last_path_component(),
            Some("report.pdf")
        );
        assert_eq!(
            Location::Url("https://docs.rs/".into()).last_path_component(),
            Some("docs.rs")
        );
    }
}
