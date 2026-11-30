# M3: Workspace Studio & Zone Layout Editor (Inline GPUI in `Workspaces` Tab) — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build OpenLogi's native **Workspace Studio** and **Zone Layout Editor** inline inside the unified Main Window's `Workspaces` tab — delivering interactive multi-monitor/Space visual editing, tile drag/resize/snapping/linked-resize/undo, App Library (`appcatalog`), Live Compare, Restore Preview, Launch Order editing, draft autosave & crash recovery, and Zone Layout editing using OpenLogi's GPUI design system.

**Architecture:** All visual map math, viewport transforms, draft sessions, undo/redo (`EditHistory`), grid/edge/zone/magnet snapping, linked resize, tile stacking, auto-layout candidates, capture selection filtering, live-compare diffing, and launch-order validation live as pure `wasm32`-portable code in `openlogi-workspaces-core::studio_map`. `openlogi-desktop/src/features/workspaces/` renders the responsive 3-column Studio purely as an IPC client of `openlogi-agent`, reusing OpenLogi's `appcatalog`, `ProfileIconCache`, `ShortcutRecorder`, `ActionRingIcon`, `ui::theme`, and `gpui-component` primitives (zero duplicate accessibility banners or SF-symbol dependencies).

**Tech Stack:** Rust edition 2024, `openlogi-workspaces-core`, GPUI 0.3.4 (`canvas()`, interactive elements, key contexts), `gpui-component` v0.6.1, `appcatalog`, `openlogi-ipc`.

**Spec:** [2026-11-28-native-workspaces-design.md](../specs/2026-11-28-native-workspaces-design.md)

## Global Constraints

- Follow `.agents/rules/gui.md`, `gpui-kit`, and `gpui-kit-design-guides` (OpenLogi `Palette` & `ui::components`, `CONTROL_H`, zero direct HID/AX/SkyLight calls in `openlogi-desktop`).
- Adapt cleanly down to the `960 × 640` window floor without cropping sidebar, canvas, or inspector and without layout-feedback loops (explicit clamped pixel widths via `compute_column_widths`).
- Add every new reusable UI widget to `crates/openlogi-desktop/src/ui/gallery.rs` (`OPENLOGI_COMPONENT_GALLERY=1`) in the same commit.
- `openlogi-workspaces-core::studio_map` MUST stay `wasm32-unknown-unknown`-portable and positional-bincode-safe for all wire DTOs.

## Review Focus

1. **Narrow-window layout thrash or cropped sidebar/inspector at `960 × 640`:** Unconstrained min-widths in nested splits crop panes or loop layout — pinned by Task 1's `compute_column_widths` tests (guarantees `canvas_w >= 360.0` at `960px`).
2. **Unsaved Edit-mode draft silently lost on tab switch, profile switch, or app quit:** Dirty drafts must prompt `Save… / Discard / Keep Editing` and autosave to `<data_dir>/workspaces/drafts/` for crash recovery — pinned by Task 1 (`DraftSession` dirty tests) and Task 3 (unsaved guard + recovery banner GPUI tests).
3. **Linked resize inverting or creating zero-area tiles past neighbor limits:** Shared-edge dragging must clamp against both tiles' `WindowResizeLimits` and minimum tile floor (`120 × 80 pt`) — pinned by Task 1's `linked_resize` boundary tests.
4. **Compare mode accidentally moving live windows:** Toggling `Compare` (`⌘L`) or `Refresh` (`⌘R`) must call read-only `workspace_live_compare` only and NEVER invoke `workspace_profile_run` — pinned by Task 3's read-only compare test.
5. **Negative multi-monitor coordinates breaking canvas hit-testing:** Left/upper secondary displays carry negative global `x`/`y`; `CanvasViewport` transforms must round-trip negative origins cleanly — pinned by Task 1's negative-origin viewport tests.

---

## File Structure

| Action | Path | Responsibility |
|---|---|---|
| Create | `crates/openlogi-workspaces-core/src/studio_map.rs` + submodules (`viewport`, `draft`, `history`, `snapping`, `linked_resize`, `auto_layout`, `compare`, `validation`, `text_map`) | Pure Studio geometry, viewport transforms, `DraftSession`, `EditHistory`, `GridSnap`, `MapSnapping`, `ResizeHandles`, `LinkedResize`, `TileStacking`, `AutoLayout`, `CaptureSelection`, `ProfileCompare`, `ProfileDraftCheck`, `ProfileMapText`, `compute_column_widths` |
| Modify | `crates/openlogi-ipc/src/ipc.rs`, `tests/wire_format.rs`, `crates/openlogi-workspaces/src/{store,verify}.rs`, `crates/openlogi-agent/src/server.rs`, `src/bin/mock_agent.rs` | Append `workspace_live_compare`, `workspace_drafts_list`, `workspace_draft_save`, `workspace_draft_discard`, `workspace_monitor_grids_get`, `workspace_monitor_grids_set` (v45) |
| Create | `crates/openlogi-desktop/src/features/workspaces/{studio_state,sidebar,toolbar,canvas,inspector,sheets,layout_editor}.rs` | Full inline Workspace Studio (sidebar + Draft row, toolbar, interactive GPUI canvas, tabbed Inspector + `appcatalog` App Library + Launch Order, Capture/Preview/Save/CommandPalette sheets, Zone Layout Editor) |
| Modify | `crates/openlogi-desktop/src/features/workspaces/mod.rs`, `src/ui/gallery.rs`, `crates/openlogi-ui/locales/*.toml` | Mount Studio in `WorkspacesView`, register gallery entries, sync all 25 locale files |

---

### Task 1: Pure `studio_map` Viewport, Snapping, Linked Resize, Undo & Validation Engine (`openlogi-workspaces-core`)

**Files:**
- Create: `crates/openlogi-workspaces-core/src/studio_map.rs` + submodules
- Modify: `crates/openlogi-workspaces-core/src/lib.rs`
- Test: `crates/openlogi-workspaces-core/src/studio_map/tests.rs`

**Interfaces:**
- `CanvasViewport` (`fit_displays`, `world_to_canvas`, `canvas_to_world`, `zoom_at`).
- `EditHistory<WorkspaceProfile>` (`push`, `undo`, `redo`, max depth 100) + `DraftSession` (`apply(DraftEdit)`, dirty tracking).
- `MapSnapping::snap_rect(candidate, display, layout, grid, siblings, disable_snap) -> SnapOutcome`.
- `LinkedResize::apply(active_id, handle, delta, windows, display) -> Vec<(Uuid, Rect)>` respecting `WindowResizeLimits` and `120 × 80` floor.
- `AutoLayout::candidates(window_count, visible, gap)` + `ProfileDraftCheck::validate(&WorkspaceProfile) -> Vec<DraftProblem>`.
- `compute_column_widths(total_w, sidebar_shown, sidebar_pref, inspector_shown, inspector_pref) -> StudioColumnWidths`.

- [ ] **Step 1: Write failing unit tests covering negative-origin `CanvasViewport`, `MapSnapping` Option-bypass, `LinkedResize` floor clamping, `EditHistory` undo/redo, `compute_column_widths` at 960px, and `ProfileDraftCheck` regex/launch-order validation**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces-core studio_map`
Expected: FAIL.

- [ ] **Step 3: Implement `studio_map` modules cleanly and portably**

- [ ] **Step 4: Run native and `wasm32` checks**

Run: `cargo test -p openlogi-workspaces-core && cargo check -p openlogi-workspaces-core --target wasm32-unknown-unknown`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces-core
git commit -m "feat(workspaces-core): add pure studio_map viewport, snapping, linked resize, undo, and validation engine"
```

---

### Task 2: Studio Compare, Draft Autosave & Monitor Grids IPC (`openlogi-ipc`, `openlogi-workspaces`, `openlogi-agent`)

**Files:**
- Modify: `crates/openlogi-ipc/src/ipc.rs`, `tests/wire_format.rs`
- Modify: `crates/openlogi-workspaces/src/{store,verify}.rs`
- Modify: `crates/openlogi-agent/src/server.rs`, `src/bin/mock_agent.rs`
- Modify: `crates/openlogi-desktop/src/services/ipc.rs`

**Interfaces:**
- Appended to `Agent` (v45): `workspace_live_compare(profile_id)`, `workspace_drafts_list()`, `workspace_draft_save(draft)`, `workspace_draft_discard(draft_id)`, `workspace_monitor_grids_get()`, `workspace_monitor_grids_set(display_uuid, setting)`.

- [ ] **Step 1: Add failing `wire_format` golden tests and `WorkspaceStore` draft round-trip tests**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-ipc --test wire_format && cargo test -p openlogi-workspaces store`
Expected: FAIL.

- [ ] **Step 3: Implement the 6 IPC RPCs, agent handlers, mock fixtures, and desktop client commands**

- [ ] **Step 4: Verify wire goldens and agent tests**

Run: `cargo test -p openlogi-ipc -p openlogi-workspaces -p openlogi-agent`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-ipc crates/openlogi-workspaces crates/openlogi-agent crates/openlogi-desktop/src/services/ipc.rs
git commit -m "feat(ipc,agent): add Workspace Studio live compare, draft recovery, and monitor grid RPCs"
```

---

### Task 3: Studio State, Collapsible Sidebar with Draft Row & Toolbar (`openlogi-desktop`)

**Files:**
- Create: `crates/openlogi-desktop/src/features/workspaces/{studio_state,sidebar,toolbar}.rs`
- Modify: `crates/openlogi-desktop/src/features/workspaces/mod.rs`
- Test: `crates/openlogi-desktop/src/features/workspaces/tests.rs`

**Interfaces:**
- `WorkspaceStudioState` entity: `profiles`, `selected_id`, `loaded_profile`, `mode: StudioMode::{View, Edit(DraftSession), Layouts}`, `compare: Option<WorkspaceCompareReport>`, `pending_guard: Option<UnsavedGuard>`, debounced 1.5s draft autosave + `RecoveryBanner`.
- `sidebar.rs`: searchable profile list with native `ActionRingIcon`, capture date, `KeyCombo` pill, live `Draft` row, `New Profile` dropdown (`Blank`, `Current workspace`, `Copy…`), rename, trash-delete + Undo toast.
- `toolbar.rs`: `View`/`Edit`/`Layouts` segmented switch, `Compare` (`⌘L`) + `Refresh` (`⌘R`), `Preview Restore`, split `Run` (scope menu + progress bar + Stop), Zoom/Fit, Grid toggle, Command Palette (`⌘K`), `Save`/`Cancel`.

- [ ] **Step 1: Write failing GPUI tests verifying Draft row creation in Edit mode, dirty-draft `UnsavedGuard` prompt on profile/tab switch, and read-only Compare (never invokes `workspace_profile_run`)**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-desktop features::workspaces::tests`
Expected: FAIL.

- [ ] **Step 3: Implement `studio_state.rs`, `sidebar.rs`, and `toolbar.rs` mounted in `WorkspacesView`**

- [ ] **Step 4: Run desktop tests and clippy**

Run: `cargo test -p openlogi-desktop features::workspaces::tests && cargo clippy -p openlogi-desktop --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-desktop/src/features/workspaces
git commit -m "feat(gui): implement Workspace Studio state, sidebar with Draft row, and toolbar"
```

---

### Task 4: Interactive Multi-Monitor Studio Canvas (`openlogi-desktop`)

**Files:**
- Create: `crates/openlogi-desktop/src/features/workspaces/canvas.rs`
- Modify: `crates/openlogi-desktop/src/features/workspaces/mod.rs`, `crates/openlogi-desktop/src/ui/gallery.rs`
- Test: `crates/openlogi-desktop/src/features/workspaces/canvas/tests.rs`

**Interfaces:**
- `WorkspaceMapCanvas`: renders spatial displays via `CanvasViewport` (pan/zoom/fit), per-display Space strip tabs (`+ Add Desktop`), Stage Manager lane, monitor grid & Layout zone overlays, snap guide lines, interactive `WindowTile` + `TileStack` (using `ProfileIconCache`), Compare status badges, Edit-mode drag/8-handle resize + Option snap bypass + `LinkedResize`, context menus (`Make Full Screen`, `Snap to Zone`, `Fit to Grid`, `Auto-Layout…`, `Toggle Restore`, `Remove`), and `⌘Z`/`⇧⌘Z` undo/redo.

- [ ] **Step 1: Write failing tests for tile drag/resize interactions, Option snap bypass, and Compare badge mapping**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-desktop features::workspaces::canvas`
Expected: FAIL.

- [ ] **Step 3: Implement `canvas.rs` and add `WindowTile` / `CompareBadge` entries to `crates/openlogi-desktop/src/ui/gallery.rs`**

- [ ] **Step 4: Run desktop tests and clippy**

Run: `cargo test -p openlogi-desktop && cargo clippy -p openlogi-desktop --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-desktop/src/features/workspaces crates/openlogi-desktop/src/ui/gallery.rs
git commit -m "feat(gui): implement interactive Workspace Studio map canvas with drag, resize, snapping, and compare"
```

---

### Task 5: Tabbed Inspector, `appcatalog` App Library, Sheets & Inline Zone Layout Editor (`openlogi-desktop`)

**Files:**
- Create: `crates/openlogi-desktop/src/features/workspaces/{inspector,sheets,layout_editor}.rs`
- Modify: `crates/openlogi-desktop/src/features/workspaces/mod.rs`, `crates/openlogi-ui/locales/*.toml`
- Test: `crates/openlogi-desktop/src/features/workspaces/tests.rs`

**Interfaces:**
- `StudioInspector`: collapsible right panel with tabs:
  - `Selection`: title, `TitleMatch` (with inline regex validation), frame & relative frame editors, resize-limit badge + "Probe limits", Space selector, full-screen/minimized/restore toggles.
  - `Apps` (Edit mode): App Library grouped into `Running`, `Installed` (reusing OpenLogi's `appcatalog`), `Added to profile`, search, add to active Desktop, `Add app from disk…`, `Launch only (no window)`.
  - `Options`: `ProfileOptions` toggles, `otherApps` select, native `ShortcutRecorder`, `ActionRingIcon` picker, notes.
  - `Launch Order`: `Sequential`/`Parallel`, reorderable `LaunchItem` rows, validation problem badges (`ProfileDraftCheck`).
  - `Workflows`: before/after profile workflow list stub (populated with unified recorder/runner UI in M5).
- `sheets.rs`: `CaptureSelectionSheet`, `RestorePreviewSheet`, `SaveProfileSheet` (surfaces validation problems), `RecoveryBanner`, `CommandPalette` (`⌘K`).
- `layout_editor.rs`: Inline `ZoneLayoutEditor` in `StudioMode::Layouts` (presets, H/V splits, divider dragging, normalized bounds, zone naming, gap preview, save via `workspace_layout_save`).

- [ ] **Step 1: Write failing tests covering `SaveProfileSheet` problem reporting, `LaunchOrder` reorder/clamp, `ZoneLayoutEditor` split/save, and `RecoveryBanner` restore/discard**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-desktop features::workspaces`
Expected: FAIL.

- [ ] **Step 3: Implement `inspector.rs`, `sheets.rs`, `layout_editor.rs`, and add all Studio/Layout strings across all 25 `crates/openlogi-ui/locales/*.toml` files**

- [ ] **Step 4: Run desktop tests and clippy**

Run: `cargo test -p openlogi-desktop && cargo clippy -p openlogi-desktop --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-desktop crates/openlogi-ui/locales
git commit -m "feat(gui): complete Workspace Studio inspector, App Library, sheets, and Zone Layout Editor"
```
