# M0: Native Workspaces Foundation & Unified Main Window Shell — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Establish OpenLogi's native `workspaces` config & deeplink vocabulary in `openlogi-core`, scaffold `openlogi-workspaces-core` (`wasm32`-portable) and `openlogi-workspaces` (host runtime + `WorkspaceStore` + Maccy-style legacy importer), consolidate the single macOS SkyLight/AX seam in `openlogi-inject`, generalize `openlogi-agent`'s Carbon hotkey host to multi-slot `KeyCombo` live reload, and upgrade `openlogi-desktop`'s Main Window to unified top-level tabs (`Devices | Workspaces | Switcher | Clipboard`).

**Architecture:** `openlogi-core::workspaces` owns `WorkspaceSettings` (using `openlogi_core::binding::KeyCombo` natively inside `AppSettings.workspaces`) and shared directional/icon enums. `openlogi-workspaces-core` depends on `openlogi-core` (zero cycles, zero duplicate shortcut/workflow/icon types) while staying `wasm32-unknown-unknown`-portable and strictly positional-bincode-safe for wire types. `openlogi-workspaces` owns atomic disk persistence under `<openlogi_data_dir>/workspaces/` and consumes `openlogi-inject::macos_platform` for all macOS AX/SkyLight primitives. `openlogi-desktop` upgrades `AppView` to a 4-section workspace shell.

**Tech Stack:** Rust edition 2024 (MSRV 1.99), `serde`/`serde_json`, `uuid` (`default-features = false, features = ["serde"]`), `atomic-write-file`, `objc2`, Carbon `RegisterEventHotKey`, GPUI 0.3.4 / `gpui-component` v0.6.1.

**Spec:** [2026-11-28-native-workspaces-design.md](../specs/2026-11-28-native-workspaces-design.md)

## Global Constraints

- Rust edition 2024, MSRV `1.99`, workspace lints (`unsafe_code = "deny"`, `clippy::pedantic`, `unwrap_used`, `expect_used`, `allow_attributes_without_reason`, `undocumented_unsafe_blocks`, zero `#![allow(...)]`).
- Both `openlogi-core` (`--no-default-features`) and `openlogi-workspaces-core` MUST compile for `wasm32-unknown-unknown`.
- Every wire-eligible type avoids `skip_serializing_if`, `untagged`, `flatten`, and internal tags (`#[serde(tag = ...)]`) so positional bincode IPC frames remain deterministic.
- `openlogi-desktop` and `openlogi-overlay` are pure IPC clients and MUST NEVER depend on `openlogi-workspaces`.
- Register every new/moved macOS FFI surface in `.agents/rules/objc-ffi.md` and pair every shared-owner consolidation with an `ast-grep` rule in `sgconfig.yml`.
- All new user-facing UI strings live in `crates/openlogi-ui/locales/*.toml` (all 25 locale files key-aligned).

## Review Focus

1. **`wasm32-unknown-unknown` breakage in `openlogi-core` or `openlogi-workspaces-core`:** Pulling `uuid/v4` or OS clock calls into either portable crate breaks CI's wasm portability job — pinned by Task 1's `wasm32` compile check.
2. **Positional bincode breakage on wire types:** Using `#[serde(tag = ...)]` or `skip_serializing_if` on `TitleMatch`, `SpacePlacement`, or `WorkspaceProfile` breaks tarpc bincode framing — pinned by Task 1's `bincode::DefaultOptions` round-trip test (legacy Swift tagged JSON parsing stays strictly in `legacy_import.rs`).
3. **Legacy `WindowsManager` JSON import fidelity (`[[x,y],[w,h]]` `CGRect`, Apple `2001-01-01` dates, SF Symbols → native `ActionRingIcon`):** Import must preserve UUIDs, translate SF Symbols and legacy shortcuts into native OpenLogi `ActionRingIcon` and `KeyCombo`, and never touch the source folder — pinned by Task 5's legacy-fixture tests.
4. **Carbon hotkey leaks or clipboard slot regression on live reload:** Updating workspace hotkeys must unregister only removed/changed `HotKeyRef`s on the main queue and never drop the Clipboard hotkey — pinned by Task 4's `plan_reconcile` unit tests.
5. **Camera LED left on when leaving `Devices` tab:** Switching `MainSection` from `Devices` (while on `DetailTab::Camera`) to `Workspaces`, `Switcher`, or `Clipboard` must call `camera_preview.set_target(None, cx)` — pinned by Task 6's GPUI tab-switch test.

---

## File Structure

| Action | Path | Responsibility |
|---|---|---|
| Modify | `Cargo.toml` | Add workspace members `crates/openlogi-workspaces-core`, `crates/openlogi-workspaces`; add workspace deps `uuid = { version = "1", default-features = false, features = ["serde"] }`, `openlogi-workspaces-core`, `openlogi-workspaces` |
| Create | `crates/openlogi-core/src/workspaces.rs` | Native `WorkspaceSettings`, `SnapSettings`, `SnapModifier`, `SpaceGuardSettings`, `VirtualWorkspacesSettings`, `StudioLayoutSettings`, `WorkspaceHotkeySlot`, `WindowSizeDirection`, `DisplayDirection` (reusing `KeyCombo` directly) |
| Modify | `crates/openlogi-core/src/lib.rs`, `src/config/settings.rs`, `src/brand.rs` | Export `workspaces`; mount `AppSettings.workspaces: WorkspaceSettings`; extend `DeeplinkCommand` for `openlogi://workspaces/...`, `openlogi://switcher`, `openlogi://clipboard` |
| Create | `crates/openlogi-workspaces-core/Cargo.toml`, `src/lib.rs`, `src/model.rs`, `src/profile.rs`, `src/legacy_import.rs` | Pure, `wasm32`-portable & bincode-safe `Rect`/`DisplayIdentity`/`WorkspaceProfile`/`LaunchPlan` models + isolated legacy `WindowsManager` Swift `Codable` JSON translator |
| Create | `crates/openlogi-workspaces/Cargo.toml`, `src/lib.rs`, `src/platform.rs`, `src/store.rs`, `src/stub.rs` | Host runtime crate, `WorkspacePlatform` trait skeleton, atomic JSON `WorkspaceStore` under `<openlogi_data_dir>/workspaces/` + trash + Maccy-style legacy importer, non-macOS stub |
| Modify | `crates/openlogi-inject/src/lib.rs`, `src/inject/macos.rs`, `src/inject/macos/{app_services,ax,app_focus}.rs` | Export `#[cfg(target_os = "macos")] pub mod macos_platform` exposing single SkyLight symbol loader + AX attribute/window-id helpers |
| Create | `crates/openlogi-inject/.ast-grep/rules/macos-single-skylight-ax.yml` | Guard forbidding duplicate SkyLight `dlopen` or `_AXUIElementGetWindow` outside `openlogi-inject` |
| Modify | `crates/openlogi-agent/src/hotkey_macos.rs`, `src/clipboard.rs` | Generalize Carbon hotkey host into multi-slot live-reload `HotkeyRegistry` keyed by `HotkeyTarget` consuming native `KeyCombo` directly |
| Modify | `crates/openlogi-desktop/Cargo.toml`, `src/app.rs`, `src/app/{deeplink,home,menu}.rs`, `src/windows/switcher_designer.rs`, `src/windows/settings/clipboard.rs`, `src/features/mod.rs` | Upgrade `AppView` to unified `MainSection::{Devices, Workspaces, Switcher, Clipboard}` top navigation (`⌘1`–`⌘4`), inline Switcher & Clipboard tabs, initial `WorkspacesView` |
| Create | `crates/openlogi-desktop/src/features/workspaces/mod.rs` | `WorkspacesView` entity mounted inline in `MainSection::Workspaces` (filled into full Workspace Studio in M3) |
| Modify | `.agents/rules/objc-ffi.md`, `sgconfig.yml`, `crates/openlogi-ui/locales/*.toml` | Keep FFI inventory, ast-grep rule dirs, and 25 locale files in sync |

---

### Task 1: Native `openlogi-core::workspaces` Settings & `openlogi-workspaces-core` Portable Models

**Files:**
- Modify: `Cargo.toml`
- Create: `crates/openlogi-core/src/workspaces.rs`
- Modify: `crates/openlogi-core/src/lib.rs`, `src/config/settings.rs`
- Create: `crates/openlogi-workspaces-core/Cargo.toml`, `src/lib.rs`, `src/model.rs`, `src/profile.rs`
- Test: `crates/openlogi-workspaces-core/src/tests.rs`

**Interfaces:**
- Produces in `openlogi_core::workspaces`:
  - `WorkspaceSettings` (`snap: SnapSettings`, `space_guard: SpaceGuardSettings`, `virtual_workspaces: VirtualWorkspacesSettings`, `studio: StudioLayoutSettings`, `hotkeys: BTreeMap<WorkspaceHotkeySlot, KeyCombo>`, `add_missing_desktops: bool`, `capture_browser_tabs: bool`, `debug_mode: bool`, `debug_log_enabled: bool`)
  - `WindowSizeDirection::{Left, Right, Top, Bottom, Center}`, `DisplayDirection::{Next, Previous}`, `WorkspaceHotkeySlot::{SnapZone(u8), WindowSize(WindowSizeDirection), MoveDisplay(DisplayDirection), WorkspaceIndex(u8), WorkspaceNext, WorkspacePrev}`
- Produces in `openlogi_workspaces_core::{model, profile}` (all wire types strictly without `skip_serializing_if`/`tag`/`flatten`/`untagged`):
  - `Point`, `Size`, `Rect`, `DisplayIdentity`, `AppRef`, `SpaceKind`, `SpaceInfo`, `DisplaySpaces`, `SpacePlacement`, `CatalogWindow`
  - `WorkspaceProfile` (`schema_version`, `id: Uuid`, `name`, `icon: ActionRingIcon`, `created_at_ms: i64`, `updated_at_ms: i64`, `monitor_set_key`, `displays`, `spaces`, `windows`, `options`, `notes`, `stage_manager_on`, `launch_plan`, `workflows: Vec<ProfileWorkflow>`), `WindowSnapshot`, `TitleMatch`, `WindowOrigin`, `SavedStage`, `WindowResizeLimits`, `ProfileOptions` (`hotkey: Option<KeyCombo>`), `LaunchPlan`, `LaunchItem`, `WorkspaceProfileSummary`.

- [ ] **Step 1: Wire workspace Cargo manifests and write failing unit tests in `crates/openlogi-workspaces-core/src/tests.rs`**

```rust
#[test]
fn workspace_settings_defaults_and_toml_round_trip() {
    let cfg = openlogi_core::config::Config::default();
    let ws = &cfg.app_settings.workspaces;
    assert!(ws.snap.enabled);
    assert_eq!(ws.snap.modifier, SnapModifier::Option);
    assert_eq!(ws.snap.minimum_drag_distance, 8.0);
    assert!(!ws.virtual_workspaces.enabled);
    assert!(ws.virtual_workspaces.natural_swipe);
    let toml_str = toml::to_string(&cfg).unwrap();
    let parsed: openlogi_core::config::Config = toml::from_str(&toml_str).unwrap();
    assert_eq!(parsed.app_settings.workspaces, *ws);
}

#[test]
fn profile_and_placement_round_trip_through_default_bincode() {
    let profile = WorkspaceProfile::empty_for_test();
    let bytes = bincode::DefaultOptions::new().serialize(&profile).unwrap();
    let decoded: WorkspaceProfile = bincode::DefaultOptions::new().deserialize(&bytes).unwrap();
    assert_eq!(decoded, profile);
}

#[test]
fn launch_item_clamps_delay_and_timeout() {
    let item = LaunchItem::new(AppRef::new(Some("com.apple.Safari"), "Safari"))
        .with_delay_after(999.0)
        .with_timeout(Some(1.0));
    assert_eq!(item.delay_after_secs(), 60.0);
    assert_eq!(item.timeout_secs(), Some(5.0));
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces-core`
Expected: FAIL.

- [ ] **Step 3: Implement `openlogi-core/src/workspaces.rs`, mount `AppSettings.workspaces`, and implement `openlogi-workspaces-core/src/{model,profile}.rs`**

- [ ] **Step 4: Run native and `wasm32-unknown-unknown` checks**

Run: `cargo test -p openlogi-core -p openlogi-workspaces-core && cargo check -p openlogi-core --no-default-features --target wasm32-unknown-unknown && cargo check -p openlogi-workspaces-core --target wasm32-unknown-unknown`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml crates/openlogi-core crates/openlogi-workspaces-core
git commit -m "feat(workspaces): add native workspace settings in core and wasm32-portable workspaces-core models"
```

---

### Task 2: Consolidate Shared macOS SkyLight & AX Seam in `openlogi-inject` + `ast-grep` Guard

**Files:**
- Modify: `crates/openlogi-inject/src/lib.rs`, `src/inject/macos.rs`, `src/inject/macos/{app_services,ax,app_focus}.rs`
- Create: `crates/openlogi-inject/.ast-grep/rules/macos-single-skylight-ax.yml`
- Modify: `.agents/rules/objc-ffi.md`

**Interfaces:**
- Produces in `openlogi_inject::macos_platform` (`#[cfg(target_os = "macos")]`):
  - `pub fn sky_light_symbol(symbol: &CStr) -> Option<*mut c_void>`
  - `pub fn sky_light_is_loaded() -> bool`
  - `pub fn sky_light_load_error() -> Option<&'static str>`
  - `pub fn app_services_symbol(symbol: &CStr) -> Option<*mut c_void>`
  - `pub fn ax_window_id(el: &AXUIElement) -> Option<u32>` (single `_AXUIElementGetWindow` resolver moved from `app_focus.rs`)
  - Re-exported `ax::{copy_attr, attr_string, attr_i64, attr_bool, children, elements}`

- [ ] **Step 1: Write failing macOS test verifying `openlogi_inject::macos_platform::sky_light_symbol(c"SLSMainConnectionID").is_some()` and `ax_window_id` export**

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test -p openlogi-inject macos_platform`
Expected: FAIL.

- [ ] **Step 3: Promote `app_services` and `ax` to `macos_platform`, add `sky_light_load_error`, deduplicate `_AXUIElementGetWindow`, add `.ast-grep/rules/macos-single-skylight-ax.yml`, and update `.agents/rules/objc-ffi.md`**

- [ ] **Step 4: Run tests, clippy, and `ast-grep`**

Run: `cargo test -p openlogi-inject && cargo clippy -p openlogi-inject --all-targets -- -D warnings && cargo xtask ci ast-grep`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-inject .agents/rules/objc-ffi.md
git commit -m "refactor(inject): export shared macos SkyLight and AX seam with ast-grep guard"
```

---

### Task 3: Extend `DeeplinkCommand` for `workspaces`, `switcher`, and `clipboard` Routes

**Files:**
- Modify: `crates/openlogi-core/src/brand.rs`, `crates/openlogi-desktop/src/app/deeplink.rs`, `crates/openlogi-agent/src/tray.rs`
- Test: `crates/openlogi-core/src/brand.rs` (`mod tests`)

**Interfaces:**
- Produces in `openlogi_core::brand::DeeplinkCommand` (`Clone` enum):
  - Existing: `Show`, `OpenSettings`, `OpenAbout`, `CheckForUpdates`, `Quit`
  - Added: `OpenWorkspaces`, `OpenSwitcher`, `OpenClipboard`, `RunWorkspace { profile: String, monitor: Option<String>, desktop: Option<u32>, app: Option<String> }`, `CaptureWorkspace { name: Option<String> }`, `OpenWorkspaceProfile { id: String }`.
  - Parses `openlogi://workspaces`, `openlogi://workspaces/run?profile=Work%20Setup&desktop=2`, `openlogi://workspaces/capture?name=Home`, `openlogi://workspaces/profile/<uuid>`, `openlogi://switcher`, `openlogi://clipboard`.

- [ ] **Step 1: Write failing URL parsing & round-trip tests in `crates/openlogi-core/src/brand.rs`**

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test -p openlogi-core brand::tests`
Expected: FAIL.

- [ ] **Step 3: Implement the new `DeeplinkCommand` variants, percent-decoding query parser, and update callers in `deeplink.rs` and `tray.rs`**

- [ ] **Step 4: Run tests and check consumers**

Run: `cargo test -p openlogi-core brand::tests && cargo check -p openlogi-desktop -p openlogi-agent`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-core/src/brand.rs crates/openlogi-desktop/src/app/deeplink.rs crates/openlogi-agent/src/tray.rs
git commit -m "feat(core): add native openlogi:// deeplinks for workspaces, switcher, and clipboard"
```

---

### Task 4: Generalize Carbon Hotkey Registry in `openlogi-agent` for Multi-Slot `KeyCombo` Live Reload

**Files:**
- Modify: `crates/openlogi-agent/src/hotkey_macos.rs`, `src/clipboard.rs`
- Test: `crates/openlogi-agent/src/hotkey_macos.rs`

**Interfaces:**
- Produces in `openlogi_agent::hotkey_macos`:
  - `pub enum HotkeyTarget { ClipboardToggle, Workspace(WorkspaceHotkeySlot), WorkspaceProfile(Uuid) }`
  - `pub fn set_clipboard(observable: Arc<ObservableState>, combo: Option<KeyCombo>)`
  - `pub fn sync_workspace_hotkeys(entries: BTreeMap<HotkeyTarget, KeyCombo>, on_fire: Arc<dyn Fn(HotkeyTarget) + Send + Sync>, on_errors: impl FnOnce(BTreeMap<HotkeyTarget, String>) + Send + 'static)`
  - Pure diff planner `pub(crate) fn plan_reconcile(current: &BTreeMap<HotkeyTarget, (u32, KeyCombo)>, desired: &BTreeMap<HotkeyTarget, KeyCombo>) -> ReconcilePlan` preserving unchanged slots and isolating Clipboard from Workspace reconciles.

- [ ] **Step 1: Write failing tests for `plan_reconcile` (updating Clipboard keeps Workspace slots intact; updating one Workspace profile unregisters only its previous slot; clearing Workspace hotkeys keeps Clipboard intact)**

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test -p openlogi-agent hotkey_macos`
Expected: FAIL.

- [ ] **Step 3: Implement multi-slot Carbon `GetEventParameter` (`kEventParamDirectObject` / `typeEventHotKeyID`) dispatch, `plan_reconcile`, and `sync_workspace_hotkeys`**

- [ ] **Step 4: Run agent tests and clippy**

Run: `cargo test -p openlogi-agent hotkey_macos && cargo clippy -p openlogi-agent --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-agent/src/hotkey_macos.rs crates/openlogi-agent/src/clipboard.rs
git commit -m "refactor(agent): generalize macOS Carbon hotkey host into multi-slot KeyCombo live registry"
```

---

### Task 5: Scaffold `openlogi-workspaces` (`WorkspaceStore`, `WorkspacePlatform`, Maccy-Style Legacy Importer)

**Files:**
- Create: `crates/openlogi-workspaces/Cargo.toml`, `src/lib.rs`, `src/platform.rs`, `src/store.rs`, `src/stub.rs`
- Create: `crates/openlogi-workspaces-core/src/legacy_import.rs`
- Test: `crates/openlogi-workspaces-core/src/legacy_import/tests.rs`, `crates/openlogi-workspaces/src/store/tests.rs`

**Interfaces:**
- Produces in `openlogi_workspaces_core::legacy_import`:
  - `parse_legacy_profile_json(&[u8]) -> Result<WorkspaceProfile, LegacyImportError>` (decodes Swift `[[x,y],[w,h]]` `CGRect`, Apple `2001-01-01` epoch or ISO-8601 dates, maps SF Symbols to native `ActionRingIcon`, parses legacy hotkey string into native `KeyCombo`, translates legacy `ProfileAction` steps to native `WorkflowStep`s)
  - `parse_legacy_layouts_json`, `parse_legacy_window_rules_json`, `parse_legacy_pin_rules_json`, `parse_legacy_auto_profile_json`, `parse_legacy_workspaces_json`
- Produces in `openlogi_workspaces::store`:
  - `WorkspaceStore::default_for_openlogi()` resolving `<openlogi_core::fs::data_dir()>/workspaces/` (honoring dev/prod profile isolation)
  - Atomic JSON load/save + soft-delete `trash/` + `restore_deleted_profile`
  - `import_legacy_dir(source: &Path, existing_hotkeys: &BTreeSet<KeyCombo>) -> Result<LegacyImportReport, StoreError>` (read-only on source, idempotent by UUID, clears conflicting hotkeys with report).

- [ ] **Step 1: Write failing tests with a real Swift-encoded `Profile` fixture (`[[x,y],[w,h]]` `CGRect`, Apple epoch date, `TitleMatch`, SF Symbol) plus `WorkspaceStore` atomic save/trash/undo/idempotent import and dev-dir isolation tests**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces-core legacy_import && cargo test -p openlogi-workspaces store`
Expected: FAIL.

- [ ] **Step 3: Implement `legacy_import.rs` in `openlogi-workspaces-core` and `store.rs`/`platform.rs`/`stub.rs` in `openlogi-workspaces`**

- [ ] **Step 4: Run native + `wasm32` tests and clippy**

Run: `cargo test -p openlogi-workspaces-core -p openlogi-workspaces && cargo check -p openlogi-workspaces-core --target wasm32-unknown-unknown && cargo clippy -p openlogi-workspaces-core -p openlogi-workspaces --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces-core crates/openlogi-workspaces
git commit -m "feat(workspaces): add atomic WorkspaceStore and non-destructive Windows Manager legacy importer"
```

---

### Task 6: Unified Main Window Tabs (`Devices | Workspaces | Switcher | Clipboard`) in `openlogi-desktop`

**Files:**
- Modify: `crates/openlogi-desktop/Cargo.toml` (add `openlogi-workspaces-core = { workspace = true }`)
- Modify: `crates/openlogi-desktop/src/app.rs`, `src/app/{deeplink,home,menu}.rs`
- Modify: `crates/openlogi-desktop/src/windows/switcher_designer.rs` (expose `SwitcherDesignerView::new_embedded(window, cx)`)
- Modify: `crates/openlogi-desktop/src/windows/settings/clipboard.rs` (expose inline view builder for Main Window `Clipboard` tab)
- Create: `crates/openlogi-desktop/src/features/workspaces/mod.rs`
- Modify: `crates/openlogi-desktop/src/features/mod.rs`, `crates/openlogi-ui/locales/*.toml`
- Test: `crates/openlogi-desktop/src/app/tests.rs`

**Interfaces:**
- Produces in `openlogi_desktop::app`:
  - `pub(crate) enum MainSection { Devices, Workspaces, Switcher, Clipboard }`
  - `AppView::select_section(&mut self, section: MainSection, window: &mut Window, cx: &mut Context<Self>)`
  - Unified top navigation bar (`Devices | Workspaces | Switcher | Clipboard`, `⌘1`–`⌘4`) with global `Flow`, `Settings`, `Add Device` on the right and OpenLogi's single `Attention` footer below.
  - Leaving `MainSection::Devices` calls `self.camera_preview.update(cx, |p, cx| p.set_target(None, cx))`.
  - Lazy-initializes `SwitcherDesignerView` and inline `Clipboard` view on first visit; routes `OpenWorkspaces`/`OpenSwitcher`/`OpenClipboard` deeplinks directly to their tabs.

- [ ] **Step 1: Write failing GPUI tests in `crates/openlogi-desktop/src/app/tests.rs` verifying `MainSection` transitions, deeplink routing, and `camera_preview` teardown when switching from `Devices` to `Workspaces`**

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test -p openlogi-desktop app::tests`
Expected: FAIL.

- [ ] **Step 3: Implement unified top navigation bar in `AppView`, mount `WorkspacesView`, inline `SwitcherDesignerView`, and inline `Clipboard` view, wire `⌘1`–`⌘4` and deeplinks, and add `[nav]` keys across all 25 `crates/openlogi-ui/locales/*.toml` files**

- [ ] **Step 4: Run desktop tests, clippy, and `ast-grep`**

Run: `cargo test -p openlogi-desktop app::tests && cargo clippy -p openlogi-desktop --all-targets -- -D warnings && cargo xtask ci ast-grep`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-desktop crates/openlogi-ui/locales
git commit -m "feat(gui): unify main window into Devices, Workspaces, Switcher, and Clipboard tabs"
```
