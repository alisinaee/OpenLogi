# Native Workspaces & Window Management in OpenLogi — Architecture & Design Specification

**Date:** 2026-11-28  
**Status:** Approved architecture (native first-class OpenLogi feature in Rust + GPUI, unified with App Switcher, Desktop Switcher, Actions Ring, Mouse Gestures, Workflows, Clipboard, CLI & MCP)  
**Feature capability reference:** `/Users/ali/Works/windows_manager` (310 Swift files, ~54.7k LOC, MIT)  
**Target workspace:** `/Users/ali/Works/openlogi` (Rust edition 2024, MSRV 1.99, GPUI 0.3.4 / `gpui-component` v0.6.1, macOS 13.0+ / Linux / Windows)

---

## 1. Vision: A Native Pillar of OpenLogi (Not a Bolted-On Sub-App)

Window & Workspace Management is designed as a **native pillar of OpenLogi**, built the exact same way OpenLogi builds **Flow**, **Actions Ring**, **App Switcher / Dashboard**, and **Clipboard History**:

- **One product identity & UX:** No separate "Windows Manager" branding, no duplicate onboarding or Accessibility banners, no SF-Symbol assumptions, and no parallel settings/shortcut/macro engines. Every screen uses OpenLogi's `Palette`, `ui::components`, `ActionRingIcon` / Lucide icons, `appcatalog`, `openlogi-permissions`, and `gpui-kit-design-guides`.
- **Unified Main Window:** OpenLogi's primary desktop window offers four peer top-level sections: **`Devices` | `Workspaces` | `Switcher` | `Clipboard`**. The **Workspaces** tab hosts the interactive Workspace Studio & Zone Layout Editor inline.
- **Deep fusion across every OpenLogi surface:**
  - **Hardware Input & Gestures:** Bind any mouse button, gesture direction (e.g., thumb button + Left/Right/Up/Down to snap/cycle windows or switch workspaces), thumbwheel, keypad LCD key, or keyboard F-key directly to native window & workspace `Action` variants (including per-app overrides).
  - **App Switcher / Dashboard (`openlogi-overlay`):** Native `RowKind::Workspaces` section and live `Widget::Workspace` tile sit right beside Apps and Clipboard in the Switcher card — click or mouse-gesture to run a workspace profile, switch virtual workspaces, or snap the focused window.
  - **Desktop Switcher (`desktop_switch.rs`):** Unified with the Spaces & Virtual Workspaces engine so switching real macOS Spaces or Virtual Workspaces drives the same visual HUD.
  - **Actions Ring (`ring.rs`):** Native radial slots for Run Workspace Profile, Capture Workspace, Snap to Zone, Cycle Window Size, Move to Display, and Switch Workspace.
  - **Snap-on-Drag HUD (`openlogi-overlay`):** Transparent, click-through per-display zone overlay during Option-drag (or configured modifier).
  - **Unified Workflows & Action Recorder:** Extend OpenLogi's existing `Action::Workflow(Vec<WorkflowStep>)` with recorded AX UI steps (`ClickElement`, `WaitForElement`, `TerminalCommand`), so recorded UI automations run BOTH as before/after steps on a Workspace Profile AND directly on any mouse button, Actions Ring slot, or App Switcher tile.
  - **Unified Shortcuts, Config & Permissions:** Reuses `openlogi_core::binding::KeyCombo` + `ShortcutRecorder`, `config.toml` (`[workspaces]`) + `openlogi config`, and `openlogi-permissions` + the main window's `Attention` footer.
  - **Unified CLI & MCP Server:** Native `openlogi workspace ...` subcommands plus a unified **`openlogi mcp`** server (and one-click Connect to Claude Code / Claude Desktop in OpenLogi's `Settings → AI Agent`) exposing Devices, Workspaces, Clipboard, and Config as one coherent OpenLogi AI surface.
  - **Maccy-style optional migration:** One clean **"Import from Windows Manager…"** tool in Settings → Workspaces (and `openlogi workspace import-legacy`) mirroring Clipboard's `Import from Maccy` — non-destructive, zero legacy schema leaking into OpenLogi's own types.

---

## 2. Full Functional Scope

Every functional capability from `/Users/ali/Works/windows_manager` is natively built into OpenLogi:

1. **Display, Accessibility & SkyLight Engine:** stable display identity & coordinate mapping, Accessibility window inspection/move/resize, off-space remote AX (`_AXUIElementCreateWithRemoteToken`), resize-limit probing & learning, SkyLight Space reading/health diagnostics, Stage Manager classification.
2. **Workspace Profiles & Restore Engine:** full & selective capture, dry-run planning, scoped restore (whole / monitor / desktop / app), multi-signal window matching, sequential/parallel app launch order, content restorer (documents, folders, opt-in browser tabs), Electron 1s settle pass, live compare/verify, per-app window rules, and automatic profile triggers (monitor change, wake, unlock, debounce & cooldown).
3. **Zone Layouts, Snap-on-Drag HUD & Window Controls:** custom zone grids & presets, Option-drag click-through Snap HUD in `openlogi-overlay`, snap-to-zone (`1..9`), directional size cycling (`1/2 → 2/3 → 1/3` for Left/Right/Top/Bottom/Center), move-to-next/previous display, triggered by global hotkeys OR any OpenLogi mouse button / gesture / Actions Ring / Switcher tile.
4. **Workspace Studio & Zone Layout Editor (inline in `Workspaces` tab):** collapsible profile sidebar with live Draft row, interactive multi-monitor/Space GPUI canvas (zoom/pan/fit, tile drag, 8-handle resize, edge/zone/grid/magnet snapping with Option bypass, linked resize, tile stacking), App Library (`appcatalog`), tabbed Inspector (Selection, Apps, Options, Launch Order, Workflows), Live Compare badges, Restore Preview, Capture Selection, draft autosave & crash recovery, and inline Zone Layout Editor.
5. **Spaces Management:** Mission Control Dock AX desktop add/remove (`mc.display`, `mc.spaces.add`, `AXRemoveDesktop`), 4-method `SpaceMover` (`bridgedExported`, `bridgedScanned`/`performWithWMBridgeDelegate`, `compatID`, `legacy`), Space order tracking + Space Guard drift watch & auto-repair, `com.apple.spaces` + Mission Control shortcut backups/restore, and app-to-Space Pin Rules + `PinWatcher`.
6. **Virtual Workspaces, Trackpad Gestures & Recorded Workflows:** virtual workspaces (hide / corner-park / mixed mode, activation observer, app-switch follower, startup crash recovery journal), `MultitouchSupport` trackpad multi-finger swipe recognizer, and unified `ActionRecorder` / `WorkflowStep` runner (AX element search, terminal command coalescing, AX click fallback, Studio recording & review panels).
7. **Unified CLI, Unified MCP Server, Diagnostics & Live Debug Harness:** `openlogi workspace ...` (JSON envelope + NDJSON streaming + exit codes `0..6`), unified `openlogi mcp` JSON-RPC 2.0 server + Claude Code/Desktop connect in `Settings → AI Agent`, redacted diagnostics bundle + `SkyLightHealth` + live `DebugTestRunner` inside `Settings → Diagnostics` and `openlogi diag`.

---

## 3. Global Engineering Contracts

- **Rust & workspace lints:** Edition 2024, MSRV `1.99`, workspace lint table (`unsafe_code = "deny"`, `clippy::pedantic`, `unwrap_used`, `expect_used`, `allow_attributes_without_reason`, `undocumented_unsafe_blocks`, zero `#![allow(...)]`).
- **Process boundary:** `openlogi-desktop` and `openlogi-overlay` are **pure IPC clients** — zero direct AX, SkyLight, HID, or window-mutation FFI. `openlogi-agent` owns all Accessibility trust, SkyLight calls, global hotkeys, watchers, restore execution, and persistence. `openlogi-cli` uses the running agent by default (`--via app|direct|auto`) and allows direct OS inspection only for explicit diagnostics/fallback.
- **Cross-platform & `wasm32` CI:** `openlogi-core` (`--no-default-features`) and `openlogi-workspaces-core` MUST compile cleanly for `wasm32-unknown-unknown` (no OS clock, no `getrandom`, no FFI, no filesystem I/O; `uuid` with `default-features = false, features = ["serde"]`). Host OS code in `openlogi-workspaces` sits behind `#[cfg(target_os = "macos")]` with typed `UnsupportedPlatform` stubs on Linux and Windows.
- **Positional bincode IPC safety:** Every wire-eligible type in `openlogi-core`, `openlogi-workspaces-core`, and `openlogi-ipc` MUST avoid `skip_serializing_if`, `untagged`, `flatten`, and internal serde tags (`#[serde(tag = ...)]`) so positional bincode framing stays deterministic (matching `crates/openlogi-core/src/clipboard.rs`). Legacy JSON decoders (which parse tagged Swift `Codable` JSON) live strictly in `legacy_import.rs` and never cross IPC.
- **IPC versioning:** Wire changes are strictly **append-only** (new `Agent` methods, `Action` variants, `WorkflowStep` variants, `Widget` variants, `RowKind` variants, and struct fields go last). Branch `feat/app-switcher-designer` already sits on unreleased `PROTOCOL_VERSION = 45` (latest release is `44`), so all additions join v45 (extend the `/// v45:` doc note, leave `PROTOCOL_VERSION` at `45`, and update `crates/openlogi-ipc/tests/wire_format.rs` goldens).
- **macOS deployment floor (13.0–26.0+):** Zero strong links to symbols newer than macOS 13.0. Every SkyLight, `MultitouchSupport`, and remote-AX symbol resolves dynamically and degrades via `SkyLightHealth`.
- **Coordinate contract:** All persisted and wire rectangles use **global top-left coordinates** (origin at primary display top-left). Conversion from AppKit bottom-left happens exclusively at macOS FFI boundaries.
- **Localization:** All user-facing strings live in `crates/openlogi-ui/locales/*.toml` (all 25 locale files kept key-aligned per `.agents/rules/i18n.md`).

---

## 4. Crate Architecture & Single-Source-of-Truth Consolidations

### 4.1 Acyclic Native Workspace Dependency Graph

By placing the lightweight shared vocabulary (`WorkspaceSettings`, `WindowSizeDirection`, `DisplayDirection`, `WorkspaceHotkeySlot`, `Action` variants, `WorkflowStep` extensions, `Widget::Workspace`, `RowKind::Workspaces`) natively inside **`openlogi-core`** (mirroring `openlogi-core::clipboard` and `openlogi-core::switcher_layout`), **`openlogi-workspaces-core`** depends directly on **`openlogi-core`** — reusing `KeyCombo`, `WorkflowStep`, `ActionRingIcon`, and `WorkspaceSettings` with **zero duplicate types and zero cycles**:

```text
openlogi-core (native settings, KeyCombo, Action, WorkflowStep, Switcher Widget/RowKind)
     ▲
     ├──────────────────────────────────────────────────────┐
     │                                                      │
openlogi-workspaces-core (pure, host-free, wasm32-portable) │
     ▲                                                      │
     ├── openlogi-ipc ◄─────────┬── openlogi-desktop (IPC)  │
     │                          └── openlogi-overlay (IPC)  │
     │                                                      │
openlogi-inject (shared macOS AX/SLS + key/click synthesis) │
     ▲                                                      │
     │                                                      │
openlogi-workspaces (host runtime + macOS backend + stubs) ─┤
     ▲                                                      │
     ├── openlogi-agent-core ◄── openlogi-agent             │
     └── openlogi-cli (IPC default + direct diagnostics) ───┘
```

#### What lives in `crates/openlogi-core` (native shared vocabulary)
- `src/workspaces.rs`: `WorkspaceSettings` (mounted as `AppSettings.workspaces` in `config.toml`), `SnapSettings`, `SnapModifier`, `SpaceGuardSettings`, `VirtualWorkspacesSettings`, `StudioLayoutSettings`, `WorkspaceHotkeySlot`, `WindowSizeDirection`, `DisplayDirection`, `WorkspaceIcon` (maps to `ActionRingIcon` / Lucide icons).
- `src/binding/action.rs`:
  - Appended `Action` variants under `Category::Workspaces`: `RunWorkspaceProfile(Uuid)`, `CaptureWorkspace`, `SnapWindowToZone(u8)`, `CycleWindowSize(WindowSizeDirection)`, `MoveWindowToDisplay(DisplayDirection)`, `SwitchVirtualWorkspace(u8)`, `NextVirtualWorkspace`, `PrevVirtualWorkspace`.
  - Appended `WorkflowStep` variants (unifying recorded UI steps with OpenLogi Workflows!): `ClickElement(ElementStep)`, `WaitForElement(WaitElementStep)`, `TerminalCommand { app: Option<String>, command: String }`.
- `src/switcher_layout/` (`widget.rs`, `view.rs`, `switcher_layout.rs`):
  - Appended `Widget::Workspace` (live tile showing active virtual workspace or last restored profile; clickable to cycle/open) and `RowKind::Workspaces` + `WorkspaceRowData` (live row of saved profiles & virtual workspaces right inside the App Switcher / Dashboard card).
- `src/brand.rs`: `DeeplinkCommand` additions (`OpenWorkspaces`, `OpenSwitcher`, `OpenClipboard`, `RunWorkspace { profile, monitor, desktop, app }`, `CaptureWorkspace { name }`, `OpenWorkspaceProfile { id }`).

#### What lives in `crates/openlogi-workspaces-core` (`wasm32`-portable pure engines)
- `model.rs`: `Point`, `Size`, `Rect`, `DisplayIdentity`, `AppRef`, `SpaceKind`, `SpaceInfo`, `DisplaySpaces`, `SpacePlacement`, `CatalogWindow`.
- `profile.rs`: `WorkspaceProfile`, `SpaceSnapshot`, `SavedSpaceKind`, `WindowSnapshot`, `TitleMatch`, `WindowOrigin`, `SavedStage`, `WindowResizeLimits`, `OtherAppsPolicy`, `ProfileOptions`, `LaunchPlan`, `LaunchMode`, `LaunchWait`, `LaunchItem`, `ProfileWorkflow` (`id`, `name`, `phase: WorkflowPhase`, `enabled`, `steps: Vec<WorkflowStep>`), `WorkspaceProfileSummary`.
- `display_map.rs`: `monitor_set_key`, multi-tier monitor matching, relative frame remapping.
- `restore.rs`: `LiveWindow`, `WindowMatcher`, `RestoreScope`, `RestorePlan`, `RestorePhase`, `RestoreStep`, `RestorePlanner`, `RestoreReport`, `RunProgress`, `ContentPlan`, `ContentItem`, `SizeLimitLearning`.
- `layout.rs`: `NormalizedRect`, `Zone`, `SplitAxis`, `ZoneEdge`, `ZoneLayout`, `LayoutPreset`, `LayoutGeometry`, `SnapController`, `SnapGestureClock`, `ZoneSelection`, `WindowSizeCycle`, `DisplayMove`.
- `rules.rs`: `AutoProfileEvent`, `AutoProfileTriggers`, `AutoProfileSettings`, `AutoProfileDecider`, `WindowRule`, `WindowRuleAction`, `WindowRules`, `PinTarget`, `PinRule`, `PinHistory`, `PinDecision`, `PinMatcher`, `HotkeyIgnoreList`, `ShortcutConflict`.
- `spaces.rs`: `SkyLightHealth` (`evaluate`), `MoveMethod`, `MoveTargetRequest`, `MovePlan`, `MoveOutcome`, `SpaceOrderFile`, `SpaceOrderRepair`, `SpaceDrift`, `MissionControlPlan`, `SpaceBackupMeta`.
- `virtual_ws.rs`: `WorkspaceWindowRef`, `VirtualWorkspace`, `HideMethod`, `HiddenWindowRecord`, `VirtualWorkspaceModel`, `VirtualSwitchPlan`, `MixedMode`, `SwipeDirection`, `SwipeFrame`, `SwipeRecognizer`.
- `recording.rs`: `RecordedEvent`, `RecordingAnalyzer` (coalesces typing & terminal commands into native `openlogi_core::binding::WorkflowStep`s!), `StepSummary`, `TerminalApp`.
- `studio_map.rs`: Studio canvas engine (`CanvasViewport`, `DraftSession`, `EditHistory`, `GridSpec`, `MonitorGridSetting`, `MapSnapping`, `LinkedResize`, `ResizeHandles`, `TileStacking`, `AutoLayout`, `CaptureSelection`, `ProfileCompare`, `ProfileDraftCheck`, `ProfileMapText`, `compute_column_widths`).
- `legacy_import.rs`: Non-destructive Swift `Codable` JSON decoder for importing `~/Library/Application Support/WindowsManager/` (handles `CGRect` `[[x,y],[w,h]]`, Apple epoch `2001-01-01` dates, SF Symbol → native icon mapping, legacy `ProfileAction` → native `WorkflowStep` translation).
- `mcp.rs`: Unified OpenLogi MCP JSON-RPC 2.0 protocol engine (`2025-06-18`) + schema registry + mandatory `confirm: true` safety gate for window/system-mutating tools.
- `wire.rs`: Clean positional-bincode-safe DTOs (`WorkspaceSnapshot`, `SnapOverlayState`, `WorkspaceRunState`, `WorkspaceCompareReport`, `WorkspaceDoctorReport`, `WorkspaceError`).

#### What lives in `crates/openlogi-workspaces` (host runtime + OS backends)
- `platform.rs`: `WorkspacePlatform` & `RestoreEnvironment` traits (enabling full deterministic integration testing with fakes on macOS, Linux, and Windows).
- `store.rs`: Atomic JSON persistence under `<openlogi_data_dir>/workspaces/` (`profiles/`, `trash/`, `layouts.json`, `window-rules.json`, `pin-rules.json`, `auto-profile.json`, `virtual-workspaces.json`, `monitor-grids.json`, `drafts/`, `backups/`, `debug-run.json`) + legacy importer.
- `engine.rs` / `capture.rs` / `verify.rs` / `snap.rs` / `auto_profile.rs` / `space_guard.rs` / `pin_watcher.rs` / `virtual_ws.rs` / `recorder.rs` / `debug.rs` / `bug_report.rs` / `agent_installer.rs`.
- `macos/`: `displays.rs`, `display_watcher.rs`, `skylight.rs`, `skylight_image.rs`, `space_mover.rs`, `ax.rs`, `ax_observer.rs`, `mission_control.rs`, `stage_manager.rs`, `space_backup.rs`, `app_launcher.rs`, `content.rs`, `snap_monitor.rs`, `trackpad.rs`, `recorder_io.rs`.
- `stub.rs`: Clean `#[cfg(not(target_os = "macos"))]` stubs returning `WorkspaceError::UnsupportedPlatform`.

### 4.2 Single-Source-of-Truth Consolidations & Guards

1. **Shared macOS SkyLight & AX seam (`openlogi-inject::macos_platform`):** Promote [app_services.rs](file:///Users/ali/Works/openlogi/crates/openlogi-inject/src/inject/macos/app_services.rs), [ax.rs](file:///Users/ali/Works/openlogi/crates/openlogi-inject/src/inject/macos/ax.rs), and `_AXUIElementGetWindow` from `app_focus.rs` into one shared `#[cfg(target_os = "macos")] pub mod macos_platform` on `openlogi-inject`. Also unify `openlogi-inject`'s `WorkflowStep` executor so `ClickElement`, `WaitForElement`, and `TerminalCommand` execute through one engine whether triggered from a mouse button, Actions Ring, App Switcher, or Workspace Profile!
2. **Multi-slot live-reload Carbon Hotkey Registry (`openlogi-agent/src/hotkey_macos.rs`):** Generalize [hotkey_macos.rs](file:///Users/ali/Works/openlogi/crates/openlogi-agent/src/hotkey_macos.rs) into a keyed `HotkeyRegistry` (`ClipboardToggle`, `Workspace(WorkspaceHotkeySlot)`, `WorkspaceProfile(Uuid)`) consuming native `openlogi_core::binding::KeyCombo` directly, reconciling diffs on the main queue on every config/profile edit (instant live reload).
3. **AppKit initialization for `SpaceMover`:** `openlogi-agent` already hosts `NSApplication::run` on its main thread ([tray.rs](file:///Users/ali/Works/openlogi/crates/openlogi-agent/src/tray.rs)), satisfying WindowServer's AppKit requirement for `SLSBridgedMoveWindowsToManagedSpaceOperation` automatically.
4. **Shared Wake/Unlock & Desktop Schema hooks:** `AutoProfileController` consumes `openlogi-agent/src/activity_macos.rs` (`IOPMConnection` FullWake + `NSWorkspaceSessionDidBecomeActiveNotification`) and `DisplayWatcher`. `openlogi-overlay`'s existing `desktop_switch.rs` consumes live Space & Virtual Workspace state through the shared engine.
5. **`ast-grep` guards & FFI inventory:** Register every new macOS FFI file in [.agents/rules/objc-ffi.md](file:///Users/ali/Works/openlogi/.agents/rules/objc-ffi.md) and enforce:
   - `macos-single-skylight-ax.yml`: no duplicate SkyLight `dlopen` or `_AXUIElementGetWindow` outside `openlogi-inject`.
   - `workspaces-no-direct-os-in-ui.yml`: no `openlogi_workspaces::` imports in `openlogi-desktop` or `openlogi-overlay`.
   - `workspaces-no-cgwindow-name.yml`: no `kCGWindowName` reads (prevents accidental Screen Recording TCC prompts).

---

## 5. Native UX Across OpenLogi's Surfaces

### 5.1 Unified Main Window (`openlogi-desktop`)

`AppView` in [crates/openlogi-desktop/src/app.rs](file:///Users/ali/Works/openlogi/crates/openlogi-desktop/src/app.rs) gains top-level `MainSection::{Devices, Workspaces, Switcher, Clipboard}` navigation (`⌘1`–`⌘4`) in a unified header strip (global `Flow`, `Settings`, `Add Device` on the right; single OpenLogi `Attention` bar at the bottom for Accessibility / agent status):

- **`Devices`:** Existing Home device gallery + `Route::Device` detail panels (switching away tears down live `CameraPreview`).
- **`Workspaces`:** Inline **Workspace Studio** & **Zone Layout Editor** (`crates/openlogi-desktop/src/features/workspaces/`):
  - Collapsible Profile Sidebar (with live **Draft** row, search, New Profile menu `Blank` / `From current workspace` / `Copy…`, rename, soft-delete to trash with Undo toast).
  - Studio Toolbar (`View` / `Edit` / `Layouts` mode switch, `Compare` `⌘L` + `Refresh` `⌘R`, `Preview Restore`, split `Run` with Monitor/Desktop/App scope + live progress bar & Stop, Zoom/Fit, Grid toggle, Command Palette `⌘K`, `Save`/`Cancel`).
  - Interactive multi-monitor/Space GPUI Canvas (Space strip tabs with `+ Add Desktop`, Stage Manager lane, tile drag, 8-handle resize, zone/edge/grid/magnet snapping + Option bypass, linked resize, tile stacking, Compare status badges, `⌘Z`/`⇧⌘Z` undo/redo, draft autosave & recovery banner).
  - Collapsible Tabbed Inspector (`Selection`, `Apps` via `appcatalog`, `Options` via `ShortcutRecorder`, `Launch Order` with validation badges, `Workflows` with collapsible before/after recorded-step cards + live **Record Steps** panel & review sheet).
  - Inline **Zone Layout Editor** (presets, H/V splits, divider dragging, normalized bounds, gap preview).
  - Responsive column budgeting down to `960 × 640` (preferred `1240 × 780`), zero layout-feedback loops, every new reusable widget registered in `ui/gallery.rs`.
- **`Switcher`:** Embeds `SwitcherDesignerView` inline (where users can now also add `RowKind::Workspaces`, `Widget::Workspace`, and workspace/snap action tiles onto their overlay!).
- **`Clipboard`:** Embeds an inline Clipboard browser & quick controls view directly in the main window.

### 5.2 Overlay (`openlogi-overlay`)

- **Snap-on-Drag Zone HUD (`workspace_snap.rs`):** Driven by `observe_workspace_snap`; renders click-through (`ignoresMouseEvents = true`), non-activating per-display zone outlines with active hover highlight and gap preview during Option-drag.
- **App Switcher / Dashboard (`app_switcher.rs` & `openlogi-ui/src/switcher_card.rs`):** Renders `RowKind::Workspaces` (saved profiles + virtual workspaces with active indicator; clicking runs or switches via `Agent::switcher_workspace_action`) and `Widget::Workspace` live tile.
- **Desktop Switcher (`desktop_switch.rs`):** Displays both native macOS Spaces and Virtual Workspaces seamlessly when switching via mouse, gesture, hotkey, or trackpad swipe.

### 5.3 Settings Window & Single Tray

- **Settings (`openlogi-desktop/src/windows/settings.rs`):**
  - **Workspaces:** Snap-on-drag controls (enabled, modifier, drag distance, debounce, gap), global add-missing-desktops, opt-in browser tab capture, and **Import from Windows Manager…** (Maccy-style migration card).
  - **Workspace Hotkeys:** Native `ShortcutRecorder` rows for Snap Zones `1..9`, Size Cycle (`Left`/`Right`/`Top`/`Bottom`/`Center`), Move Display (`Next`/`Prev`), Virtual Workspaces (`Next`/`Prev`/`1..9`), and read-only profile shortcut summary with live conflict feedback.
  - **Auto-Profile & Rules:** Auto-profile triggers (Monitor Change, Wake, Unlock), delay/cooldown, monitor-set mappings, per-app `WindowRules` (`Ignore`/`Always Restore`/`Pin to Display`), and app-to-Space `PinRules`.
  - **Spaces & Virtual Workspaces:** Live `SkyLightHealth` status, Space Guard watch/auto-fix + repair, Space Backups create/restore, Virtual Workspaces opt-in + natural swipe + follow-app-switch + workspace list.
  - **AI Agent (`ai_agent.rs`, unified):** Adds **One-Click Connect OpenLogi MCP (`openlogi mcp`)** for **Claude Code** & **Claude Desktop** right alongside OpenLogi's CLI skill installer.
  - **Diagnostics (`diagnostics.rs`, unified):** Adds `SkyLightHealth`, **Export Diagnostics Bundle**, and debug-gated **Workspace Debug Scenarios** runner alongside existing event-tap conflict checks.
- **Tray (`openlogi-agent/src/tray.rs`):** Single OpenLogi menu-bar icon gains a **Workspaces** section: quick **Run Profile** (with Monitor/Desktop/App scope submenu + hotkey hints), active restore progress + **Stop**, **Capture Workspace…**, **Virtual Workspaces** switcher (when enabled), and **Open Workspaces**.

---

## 6. Runtime Safety, IPC & Unified CLI / MCP

### 6.1 Runtime Invariants

- **Single-flight restore (`RestoreEngine`):** `tokio::sync::Mutex` + `CancellationToken`; rejects concurrent runs with `WorkspaceError::RunAlreadyInProgress`; phases: Preflight (Accessibility + `SkyLightHealth` + Stage Manager parity) → Scan & Remap → Opt-in Add Missing Desktops (max 8/run) → `BeforeRestore` Workflows → Launch Missing Apps (`Sequential`/`Parallel` + rescan) → `OtherAppsPolicy` → 4-method `SpaceMover` + read-back verify → Unminimize/Move/Resize (`WindowMover` + `SizeLimitLearning`) → Fullscreen & Z-order → `ContentRestorer` → Electron 1.0s settle pass → `AfterRestore` Workflows → `RestoreReport`.
- **Virtual Workspace crash recovery:** Persists `HiddenWindowRecord` atomically to `virtual-workspaces.json` BEFORE hiding or corner-parking; `openlogi-agent` unconditionally restores any stranded records on startup.
- **Snap monitor latency bound:** 200ms AX messaging timeout on a serial worker queue + monotonic `SnapGestureClock` drops stale replies so hung apps never stall mouse drags.
- **Space mutation safety:** Pre-change `com.apple.spaces` + Mission Control shortcut backup before any `SpaceGuard` repair or backup restore; `--yes` / `confirm: true` gate on window-mutating or destructive CLI/MCP operations.

### 6.2 IPC Extensions (Append-Only, Joining v45)

- **Long-poll observers:** `observe_workspaces(since)` (`WorkspaceObservation`) and `observe_workspace_snap(since)` (`SnapOverlayObservation`).
- **Switcher integration:** `switcher_workspace_action(SwitcherWorkspaceAction)` (run profile, switch virtual workspace, snap frontmost window).
- **Workspace RPCs:** `workspace_status`, `workspace_doctor`, `workspace_spaces`, `workspace_windows_list`, `workspace_window_limits`, `workspace_live_compare`, `workspace_profiles_list`, `workspace_profile_get`, `workspace_profile_save`, `workspace_profile_delete`, `workspace_profile_restore_deleted`, `workspace_profile_capture`, `workspace_profile_plan`, `workspace_profile_run`, `workspace_profile_cancel_run`, `workspace_profile_verify`, `workspace_profile_export`, `workspace_profile_import`, `workspace_layouts_list`, `workspace_layout_save`, `workspace_layout_delete`, `workspace_snap_frontmost_zone`, `workspace_cycle_frontmost_size`, `workspace_move_frontmost_display`, `workspace_rules_get`, `workspace_window_rule_set`, `workspace_window_rule_remove`, `workspace_pin_rule_add`, `workspace_pin_rule_remove`, `workspace_auto_profile_set`, `workspace_space_guard_check`, `workspace_space_guard_repair`, `workspace_space_backup_list`, `workspace_space_backup_create`, `workspace_space_backup_restore`, `workspace_desktop_add`, `workspace_virtual_get`, `workspace_virtual_save`, `workspace_virtual_switch`, `workspace_virtual_step`, `workspace_record_start`, `workspace_record_stop`, `workspace_workflow_run`, `workspace_hotkeys_list`, `workspace_hotkey_set`, `workspace_hotkey_clear`, `workspace_drafts_list`, `workspace_draft_save`, `workspace_draft_discard`, `workspace_monitor_grids_get`, `workspace_monitor_grids_set`, `workspace_import_legacy`, `workspace_debug_list`, `workspace_debug_run`, `workspace_debug_results`, `workspace_bug_report`.

### 6.3 Unified CLI & MCP

- **`openlogi workspace [--json] [--via app|direct|auto] <cmd>`:** `status`, `doctor`, `spaces`, `windows list|limits`, `profile ...`, `capture`, `plan`, `run`, `verify`, `layouts ...`, `snap`, `size`, `move-display`, `rules ...`, `hotkeys ...`, `backup ...`, `virtual ...`, `debug list|run|results`, `report`, `import-legacy`, `schema`, `agent-guide`. Preserves semantic exit codes (`0` ok, `1` runtime, `2` usage, `3` not found, `4` permission, `5` agent not running, `6` partial) and JSON envelope / NDJSON progress streaming.
- **`openlogi mcp`:** Unified OpenLogi stdio JSON-RPC 2.0 (`2025-06-18`) MCP server exposing OpenLogi's **Devices**, **Workspaces**, **Clipboard**, and **Config** commands with `confirm: true` enforcement for window-moving or destructive tools.

---

## 7. Phased Milestone Roadmap (M0–M6)

| Milestone | Plan File | Deliverable |
|---|---|---|
| **M0** | `2026-11-28-workspaces-m0-foundation-and-shell.md` | Native `openlogi-core::workspaces` settings & `DeeplinkCommand`, `wasm32`-portable `openlogi-workspaces-core` + `openlogi-workspaces` (`WorkspaceStore` + Maccy-style legacy importer), shared `openlogi-inject::macos_platform` AX/SkyLight seam, multi-slot live-reload Carbon hotkey registry on `KeyCombo`, unified Main Window tabs (`Devices \| Workspaces \| Switcher \| Clipboard`) |
| **M1** | `2026-11-28-workspaces-m1-profiles-and-restore.md` | `DisplayMap`, macOS scanner/AX mover/remote AX/launcher/content restorer, `RestoreEngine`, `openlogi-ipc` v45 RPCs, tray Workspaces submenu, native `Action::RunWorkspaceProfile`/`CaptureWorkspace`, Switcher `RowKind::Workspaces` + `Widget::Workspace`, core `openlogi workspace` CLI |
| **M2** | `2026-11-28-workspaces-m2-layouts-snap-hotkeys-autoprofile.md` | Zone `ZoneLayout`s & presets, `SnapMonitor` (Option-drag) + click-through `openlogi-overlay` Snap HUD, `Action::SnapWindowToZone`/`CycleWindowSize`/`MoveWindowToDisplay` (bindable on mouse buttons, gestures, Actions Ring, Switcher), live global hotkeys, `AutoProfileController`, `WindowRules`, Settings pages |
| **M3** | `2026-11-28-workspaces-m3-workspace-studio-and-layout-editor.md` | Pure `studio_map` geometry/snapping/linked-resize/undo engine + inline GPUI **Workspace Studio** & **Zone Layout Editor** in the `Workspaces` tab (sidebar + Draft row, interactive canvas, App Library, tabbed Inspector, Compare, Restore Preview, Launch Order, draft recovery, gallery entries) |
| **M4** | `2026-11-28-workspaces-m4-spaces-guard-pins-backups.md` | 4-method `SpaceMover` (+ `SkyLightImage`), `MissionControlDriver` (Dock AX add/remove), `SpaceGuard` watch & auto-repair, `SpaceBindingsBackup`, `PinRules` + `PinWatcher`, unified Desktop Switcher integration, Settings Spaces & Pins page |
| **M5** | `2026-11-28-workspaces-m5-virtual-workspaces-gestures-workflows.md` | `VirtualWorkspaceController` (hide/corner-park/mixed + startup crash recovery), `MultitouchSupport` trackpad swipe recognizer, **unified `WorkflowStep` extensions** (`ClickElement`, `WaitForElement`, `TerminalCommand`) + `ActionRecorder` usable in BOTH Workspace Profiles and OpenLogi `Action::Workflow` bindings, Studio Workflows/Recording UI, `Action::*VirtualWorkspace` bindings |
| **M6** | `2026-11-28-workspaces-m6-cli-mcp-diagnostics-ci.md` | Complete `openlogi workspace` CLI, unified **`openlogi mcp`** server (Devices + Workspaces + Clipboard + Config) + Claude Code/Desktop connect in `Settings → AI Agent`, redacted diagnostics + `DebugTestRunner` in `Settings → Diagnostics`, 25-locale i18n parity, `ast-grep` guards & full workspace CI gate |
