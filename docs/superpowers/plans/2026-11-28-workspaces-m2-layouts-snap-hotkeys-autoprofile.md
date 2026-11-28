# M2: Zone Layouts, Snap-on-Drag Overlay HUD, Gesture/Hotkey Window Controls & Auto-Profile — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver native Zone Layouts, Option-drag Snap-on-Drag monitoring driving a click-through Snap Zone HUD in `openlogi-overlay`, window snap/size-cycle/move-to-display controls bindable on **mouse buttons, gesture swipes, Actions Ring, App Switcher tiles, keyboard F-keys, AND live-reload global hotkeys**, automatic profile switching on monitor/wake/unlock events, per-app `WindowRules`, and OpenLogi Settings pages.

**Architecture:** Pure geometry (`ZoneLayout`, `Zone`, `SnapController`, `SnapGestureClock`, `WindowSizeCycle`, `DisplayMove`, `AutoProfileDecider`, `WindowRules`) lives in `openlogi-workspaces-core`. `openlogi-workspaces` runs `SnapRuntime` / `SnapMonitor` (200ms AX timeout on a serial queue) and `AutoProfileController` (wired to `DisplayWatcher` + `activity_macos` FullWake/Unlock events). `openlogi-ipc` exposes `observe_workspace_snap` consumed by `openlogi-overlay/src/workspace_snap.rs`. Native `Action::SnapWindowToZone` / `CycleWindowSize` / `MoveWindowToDisplay` let users snap and size windows directly from mouse gestures (e.g., thumb button + Left/Right/Up/Down), Actions Ring, or global hotkeys.

**Tech Stack:** Rust edition 2024, `openlogi-core`, `openlogi-workspaces-core`, `openlogi-workspaces`, `openlogi-ipc`, `openlogi-overlay` (GPUI 0.3.4), `openlogi-agent`, `openlogi-desktop`.

**Spec:** [2026-11-28-native-workspaces-design.md](../specs/2026-11-28-native-workspaces-design.md)

## Global Constraints

- `openlogi-overlay` MUST NOT depend on `openlogi-desktop` or `openlogi-workspaces`.
- Snap HUD windows in `openlogi-overlay` MUST be non-activating and click-through (`ignoresMouseEvents = true`), never stealing focus or triggering click-away dismissal.
- `SnapMonitor` AX calls MUST enforce a 200ms messaging timeout on a serial worker queue tagged with monotonic gesture IDs (`SnapGestureClock`).
- Global hotkeys use `openlogi_core::binding::KeyCombo` natively and live-reload without restarting.
- Append all new `Action` variants and `Agent` RPCs last (joining v45); update `wire_format.rs` goldens.

## Review Focus

1. **Hung third-party app freezing mouse dragging during Option-drag snap:** Missing the 200ms AX timeout or blocking the main thread stalls drags system-wide — pinned by Task 2 (`SnapRuntime` gesture-drop + 200ms timeout tests).
2. **Snap HUD intercepting mouse-up and canceling the macOS drag:** Overlay must remain strictly click-through and non-key — pinned by Task 3 (`configure_click_through_panel` + HUD coordinate tests).
3. **Display reconfiguration burst triggering duplicate Auto-Profile runs:** Thunderbolt dock plug fires 3–5 callbacks in <1s; `AutoProfileController` MUST collapse bursts over `delay_seconds` and honor `cooldown_seconds` — pinned by Task 2's burst/cooldown tests.
4. **Hotkey conflict between Workspace hotkeys and OpenLogi Clipboard / macOS system shortcuts:** Conflicts must surface inline via `ShortcutConflict` without overwriting existing bindings — pinned by Task 5's conflict tests.
5. **Per-app `WindowRuleAction::Ignore` moved or hidden by `OtherAppsPolicy`:** `RestorePlanner` MUST exclude ignored bundle IDs from both placement and `OtherAppsPolicy::Hide/Quit` — pinned by Task 1's rule-enforcement tests.

---

## File Structure

| Action | Path | Responsibility |
|---|---|---|
| Create | `crates/openlogi-workspaces-core/src/{layout,rules}.rs` | `NormalizedRect`, `Zone`, `SplitAxis`, `ZoneEdge`, `ZoneLayout`, `LayoutPreset`, `LayoutGeometry`, `SnapController`, `SnapGestureClock`, `ZoneSelection`, `WindowSizeCycle`, `DisplayMove`, `AutoProfile*`, `WindowRules`, `HotkeyIgnoreList`, `ShortcutConflict` |
| Create | `crates/openlogi-workspaces/src/{snap,auto_profile}.rs`, `src/macos/{snap_monitor,display_watcher}.rs` | `SnapRuntime`, `AutoProfileController`, macOS `NSEvent` global drag/modifier monitor (200ms AX timeout), `CGDisplayRegisterReconfigurationCallback` watcher |
| Modify | `crates/openlogi-core/src/binding/action.rs`, `src/binding/action_ring/icon.rs`, `crates/openlogi-ui/action-icons/` | Append `Action::SnapWindowToZone(u8)`, `Action::CycleWindowSize(WindowSizeDirection)`, `Action::MoveWindowToDisplay(DisplayDirection)` + native SVGs |
| Modify | `crates/openlogi-ipc/src/{ipc,client}.rs`, `tests/wire_format.rs`, `crates/openlogi-agent-core/src/{observable,runtime/button}.rs`, `crates/openlogi-agent/src/{activity_macos,lifecycle,server}.rs`, `src/bin/mock_agent.rs` | Append `observe_workspace_snap` + layout/rules/hotkey/window-control RPCs (v45); dispatch mouse/gesture/Ring/hotkey actions; hook FullWake & Unlock into `AutoProfileController` |
| Create | `crates/openlogi-overlay/src/workspace_snap.rs` | Transparent click-through Snap Zone HUD rendered per display |
| Modify | `crates/openlogi-overlay/src/{main,ipc,platform}.rs` | Subscribe to `observe_workspace_snap`; configure `NSWindow::setIgnoresMouseEvents(true)` floating panel |
| Create | `crates/openlogi-desktop/src/windows/settings/{workspaces,workspace_hotkeys,workspace_rules}.rs` | Native OpenLogi Settings pages for Workspaces (Snap + Maccy-style Legacy Import), Workspace Hotkeys (`ShortcutRecorder` + live reload), and Auto-Profile & Window Rules |

---

### Task 1: Pure `ZoneLayout`, `SnapController`, `WindowSizeCycle`, `DisplayMove` & `AutoProfile`/`WindowRules` (`openlogi-workspaces-core`)

**Files:**
- Create: `crates/openlogi-workspaces-core/src/layout.rs`, `src/rules.rs`
- Modify: `crates/openlogi-workspaces-core/src/{restore,wire,lib}.rs`
- Test: `crates/openlogi-workspaces-core/src/layout/tests.rs`, `src/rules/tests.rs`

**Interfaces:**
- `ZoneLayout::from_preset(preset, display_uuid)`, `split_zone(zone_id, axis, ratio)`, `LayoutGeometry::zone_rect(zone, visible, gap)`.
- `SnapController` state machine (`mouse_down`, `mouse_dragged`, `modifiers_changed`, `mouse_up`, `cancel` → `SnapCommand`).
- `WindowSizeCycle::next_frame(current, visible, direction, tolerance)` (`steps = [1/2, 2/3, 1/3]`, tolerance `8.0`).
- `DisplayMove::target_frame(frame, source, target)`.
- `AutoProfileDecider::decide(...)` + `WindowRules` enforcement inside `RestorePlanner`.
- `ShortcutConflict::check(combo, existing, clipboard_hotkey, system_reserved) -> Option<ShortcutConflict>`.

- [ ] **Step 1: Write failing unit tests for `WindowSizeCycle`, `SnapController` debounce & gesture-ID drop, `AutoProfileDecider` cooldown & mapping precedence, `WindowRules::Ignore` under `OtherAppsPolicy::Quit`, and `ShortcutConflict`**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces-core layout rules`
Expected: FAIL.

- [ ] **Step 3: Implement `layout.rs`, `rules.rs`, and integrate `WindowRules` into `RestorePlanner`**

- [ ] **Step 4: Run native + `wasm32` checks**

Run: `cargo test -p openlogi-workspaces-core && cargo check -p openlogi-workspaces-core --target wasm32-unknown-unknown`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces-core
git commit -m "feat(workspaces-core): add zone layouts, snap controller, size cycle, display move, and auto-profile rules"
```

---

### Task 2: `SnapRuntime`, macOS `SnapMonitor`, `DisplayWatcher` & `AutoProfileController` (`openlogi-workspaces`)

**Files:**
- Create: `crates/openlogi-workspaces/src/{snap,auto_profile}.rs`, `src/macos/{snap_monitor,display_watcher}.rs`
- Modify: `crates/openlogi-workspaces/src/{engine,lib}.rs`, `src/macos/mod.rs`, `.agents/rules/objc-ffi.md`
- Test: `crates/openlogi-workspaces/src/snap/tests.rs`, `src/auto_profile/tests.rs`

**Interfaces:**
- `SnapRuntime` publishing `Option<SnapOverlayState>` via `watch::Sender`; frontmost methods `snap_frontmost_to_zone(u8)`, `cycle_frontmost_size(WindowSizeDirection)`, `move_frontmost_to_display(DisplayDirection)`.
- `AutoProfileController::on_event(AutoProfileEvent)` collapsing bursts across `delay_seconds` and honoring `cooldown_seconds`.

- [ ] **Step 1: Write failing tests for `SnapRuntime` (stale AX gesture drop, gap inset, frontmost ops) and `AutoProfileController` (5 display events in 500ms → 1 run after delay; repeat inside cooldown suppressed)**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces snap auto_profile`
Expected: FAIL.

- [ ] **Step 3: Implement `snap.rs`, `auto_profile.rs`, `macos/snap_monitor.rs` (200ms `AXUIElementSetMessagingTimeout` on serial queue), and `macos/display_watcher.rs`; update `.agents/rules/objc-ffi.md`**

- [ ] **Step 4: Run tests and clippy**

Run: `cargo test -p openlogi-workspaces && cargo clippy -p openlogi-workspaces --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces .agents/rules/objc-ffi.md
git commit -m "feat(workspaces): implement SnapMonitor, DisplayWatcher, frontmost window controls, and AutoProfileController"
```

---

### Task 3: Click-Through Snap-on-Drag Zone HUD in `openlogi-overlay` + `observe_workspace_snap`

**Files:**
- Modify: `crates/openlogi-ipc/src/{ipc,client}.rs`, `tests/wire_format.rs`
- Modify: `crates/openlogi-agent-core/src/observable.rs`, `crates/openlogi-agent/src/server.rs`, `src/bin/mock_agent.rs`
- Modify: `crates/openlogi-overlay/Cargo.toml`, `src/{main,ipc,platform}.rs`
- Create: `crates/openlogi-overlay/src/workspace_snap.rs`
- Test: `crates/openlogi-overlay/src/workspace_snap/tests.rs`

**Interfaces:**
- `SnapOverlayObservation { generation, overlay: Option<SnapOverlayState>, language }`, `Agent::observe_workspace_snap(since)`, `Observer::workspace_snap`.
- `platform::configure_click_through_panel(window)` (`ignoresMouseEvents = true`, non-activating, `CanJoinAllSpaces | Stationary | FullScreenAuxiliary`).
- `workspace_snap::present(cx, state)` rendering zone rectangles in display-local coordinates with highlighted target zone and closing immediately on `None`.

- [ ] **Step 1: Write failing tests for `wire_format` (`SnapOverlayObservation`) and `workspace_snap` coordinate projection**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-ipc --test wire_format && cargo test -p openlogi-overlay workspace_snap`
Expected: FAIL.

- [ ] **Step 3: Append `observe_workspace_snap` + layout/rules/hotkey/window RPCs (v45), wire `ObservableState`, and build `openlogi-overlay/src/workspace_snap.rs`**

- [ ] **Step 4: Run IPC, agent, and overlay tests + clippy**

Run: `cargo test -p openlogi-ipc -p openlogi-overlay && cargo clippy -p openlogi-overlay -p openlogi-agent --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-ipc crates/openlogi-agent-core crates/openlogi-agent crates/openlogi-overlay
git commit -m "feat(overlay,ipc): add click-through Snap-on-Drag Zone HUD via observe_workspace_snap"
```

---

### Task 4: Mouse/Gesture/Actions-Ring `Action` Bindings, Live Hotkeys & Wake/Unlock Wiring

**Files:**
- Modify: `crates/openlogi-core/src/binding/action.rs`, `src/binding/action_ring/icon.rs`
- Create: `crates/openlogi-ui/action-icons/workspace-snap.svg`, `workspace-size.svg`, `workspace-display.svg`
- Modify: `crates/openlogi-agent-core/src/runtime/button.rs`, `crates/openlogi-agent/src/{activity_macos,lifecycle,server}.rs`
- Test: `crates/openlogi-core/src/binding/tests.rs`, `crates/openlogi-ipc/tests/wire_format.rs`

**Interfaces:**
- Appended to `Action`: `SnapWindowToZone(u8)`, `CycleWindowSize(WindowSizeDirection)`, `MoveWindowToDisplay(DisplayDirection)` — pickable in mouse button bindings, gesture directions (e.g., thumb button + Left/Right/Up/Down), keyboard F-keys, Actions Ring, and App Switcher tiles!
- `activity_macos` forwards FullWake and Unlock notifications to `AutoProfileController::on_event`.
- `hotkey_macos::sync_workspace_hotkeys` live-syncs all `WorkspaceSettings.hotkeys` and profile `KeyCombo`s on startup and on every edit.

- [ ] **Step 1: Write failing tests for new `Action` variants, catalog grouping under `Category::Workspaces`, and `wire_format` goldens**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-core binding::tests && cargo test -p openlogi-ipc --test wire_format`
Expected: FAIL.

- [ ] **Step 3: Implement `Action` variants + SVG icons, dispatch through `WorkspaceManager`, wire live hotkey sync and wake/unlock hooks**

- [ ] **Step 4: Run tests and clippy**

Run: `cargo test -p openlogi-core -p openlogi-ipc -p openlogi-agent-core -p openlogi-agent && cargo clippy -p openlogi-agent --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-core crates/openlogi-ui crates/openlogi-ipc crates/openlogi-agent-core crates/openlogi-agent
git commit -m "feat(agent): wire mouse/gesture/Ring window snap/size/display actions and live hotkeys"
```

---

### Task 5: Native Settings Pages (Workspaces, Hotkeys, Auto-Profile & Rules) in `openlogi-desktop`

**Files:**
- Create: `crates/openlogi-desktop/src/windows/settings/{workspaces,workspace_hotkeys,workspace_rules}.rs`
- Modify: `crates/openlogi-desktop/src/windows/settings.rs`, `src/services/ipc.rs`, `src/state/settings.rs`, `crates/openlogi-ui/locales/*.toml`
- Test: `crates/openlogi-desktop/src/windows/tests.rs`

**Interfaces:**
- Native OpenLogi Settings pages (updating `SettingsPage::index` cleanly):
  - **Workspaces** (`workspaces.rs`): Snap-on-drag enable, modifier select, drag distance/debounce/gap sliders, global add-missing-desktops, opt-in browser tab capture, and **Import from Windows Manager…** (Maccy-style card showing legacy presence & import summary).
  - **Workspace Hotkeys** (`workspace_hotkeys.rs`): Native `ShortcutRecorder` rows for Snap Zones `1..9`, Size Cycle, Move Display, live conflict warning (checking Clipboard & system shortcuts), instant apply via `workspace_hotkey_set`/`clear`.
  - **Auto-Profile & Rules** (`workspace_rules.rs`): Auto-profile toggle, Monitor Change / Wake / Unlock toggles, delay/cooldown controls, monitor-set mappings, per-app `WindowRules` editor.

- [ ] **Step 1: Write failing tests in `crates/openlogi-desktop/src/windows/tests.rs` covering `SettingsPage::index`, `ShortcutConflict` feedback, and `WorkspaceSettings` commits via `AppState`**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-desktop windows::tests`
Expected: FAIL.

- [ ] **Step 3: Implement the 3 Settings pages using `gpui-component` `SettingPage`/`SettingGroup`/`SettingItem` and `ShortcutRecorder`, plus localized strings across all 25 locale files**

- [ ] **Step 4: Run desktop tests and clippy**

Run: `cargo test -p openlogi-desktop && cargo clippy -p openlogi-desktop --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-desktop crates/openlogi-ui/locales
git commit -m "feat(gui): add native Workspaces, Workspace Hotkeys, and Auto-Profile Settings pages"
```
