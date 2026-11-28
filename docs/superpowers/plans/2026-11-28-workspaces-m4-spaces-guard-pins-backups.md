# M4: Spaces Management — 4-Method SpaceMover, Mission Control, Space Guard, Pin Rules, Backups & Desktop Switcher Fusion — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver complete native macOS Spaces management inside OpenLogi: 4-method `SpaceMover` (including `SLSBridgedMoveWindowsToManagedSpaceOperation` + Mach-O symbol-table scan / `-performWithWMBridgeDelegate`), `MissionControlDriver` (Dock AX desktop add/remove), `SpaceGuard` (drift watch & auto-repair), `SpaceBindingsBackup` (`com.apple.spaces` + Mission Control shortcuts), `PinRules` + `PinWatcher`, unified integration with OpenLogi's existing `desktop_switch.rs` overlay, and the Settings → Spaces & Pins page.

**Architecture:** Pure Space move planning, Space order drift/repair, Mission Control refusal/diffing, and Pin rule matching (with 10s manual-move quiet period) live in `openlogi-workspaces-core`. `openlogi-workspaces/src/macos/` implements the 4-method `SpaceMover` (leveraging `openlogi-agent`'s already-running AppKit loop!), `SkyLightImage`, `MissionControlDriver`, `SpaceBindingsBackup` (`plist = "1.10.0"`), and `AxObserverHub`. `RestoreEngine` uses `SpaceMover` + opt-in `MissionControlDesktopAdder` (capped at 8 Desktops/run), and OpenLogi's existing `desktop_switch.rs` overlay shares Space metadata cleanly.

**Tech Stack:** Rust edition 2024, `openlogi-workspaces-core`, `openlogi-workspaces`, `openlogi-inject::macos_platform`, `objc2` (`AnyClass::get`, `msg_send!`), `plist = "1.10.0"`, `mach2`, `openlogi-ipc`, `openlogi-desktop` GPUI.

**Spec:** [2026-11-28-native-workspaces-design.md](../specs/2026-11-28-native-workspaces-design.md)

## Global Constraints

- `SpaceMover` MUST verify every move by polling `SLSCopySpacesForWindows` read-back (up to 1s + late check) — never assume a private SkyLight call succeeded without read-back.
- On `arm64e` (or when Mach-O symbol scanning cannot resolve the unexported C++ symbol), `SpaceMover` MUST invoke `-[SLSAsynchronousBridgedWindowManagementOperation performWithWMBridgeDelegate]` without raw unauthenticated function pointers.
- `MissionControlDriver` desktop creation during restore is opt-in and hard-capped at **8 Desktops per run**.
- `SpaceBindingsBackup::restore` and `SpaceGuard` repair MUST write an automatic pre-change safety snapshot before modifying `com.apple.spaces`.
- Keep `.agents/rules/objc-ffi.md` and `openlogi-ipc` v45 wire goldens strictly in sync.

## Review Focus

1. **`SpaceMover` silently no-oping on macOS 14.5–26/27+:** Must try `BridgedExported` → `BridgedScanned` (Mach-O scan or `-performWithWMBridgeDelegate`) → `CompatId` → `Legacy` in exact order, record `app_kit_ready`, and verify via read-back — pinned by Task 2's fallback-order tests.
2. **`PinWatcher` fighting a user's manual window drag:** `PinMatcher` must enforce the 10-second `manual_quiet_period` and `already_moved` set so each window is pinned at most once — pinned by Task 1's `PinMatcher` tests.
3. **Mission Control AX removing a non-empty Desktop or full-screen Space:** `MissionControlPlan::refusal` must reject deleting the last Desktop, any full-screen Space, or a Desktop with blocking windows — pinned by Task 1's refusal tests.
4. **Space Guard false-positive drift when a full-screen app opens:** Full-screen Spaces (`SpaceKind::Fullscreen`) must be ignored when comparing Desktop order — pinned by Task 1's `SpaceOrderRepair` tests.
5. **Corrupt `com.apple.spaces` backup leaving Dock broken:** Backup restore validates plist structure BEFORE importing and writes an automatic safety backup first — pinned by Task 2's backup validation tests.

---

## File Structure

| Action | Path | Responsibility |
|---|---|---|
| Create | `crates/openlogi-workspaces-core/src/spaces.rs` | `SkyLightHealth::evaluate`, `MoveMethod`, `MoveTargetRequest`, `MovePlan`, `MovePlanError`, `MoveOutcome`, `MethodAttempt`, `SpaceOrderFile`, `SpaceOrderRepair`, `SpaceDrift`, `MissionControlPlan`, `SpaceBackupMeta` |
| Modify | `crates/openlogi-workspaces-core/src/rules.rs` | Add `PinTarget`, `PinRule`, `PinWindowInfo`, `PinHistory`, `PinDecision`, `PinMatcher` |
| Create | `crates/openlogi-workspaces/src/macos/{space_mover,skylight_image,mission_control,space_backup,ax_observer}.rs` | 4-method `SpaceMover`, Mach-O `SkyLightImage`, `MissionControlDriver` (Dock AX), `SpaceBindingsBackup` (`plist`), `AxObserverHub` |
| Create | `crates/openlogi-workspaces/src/{space_guard,pin_watcher}.rs` | `SpaceGuardController` & `PinWatcherController` runtime services |
| Modify | `crates/openlogi-workspaces/src/{engine,platform}.rs`, `.agents/rules/objc-ffi.md` | Wire `SpaceMover` + opt-in `MissionControlDesktopAdder` (max 8/run) into `RestoreEngine` |
| Modify | `crates/openlogi-ipc/src/ipc.rs`, `tests/wire_format.rs`, `crates/openlogi-agent-core/src/observable.rs`, `crates/openlogi-agent/src/server.rs`, `src/bin/mock_agent.rs` | Append `workspace_pin_rule_add`, `workspace_pin_rule_remove`, `workspace_space_guard_check`, `workspace_space_guard_repair`, `workspace_space_backup_list`, `workspace_space_backup_create`, `workspace_space_backup_restore`, `workspace_desktop_add` (v45) |
| Create | `crates/openlogi-desktop/src/windows/settings/workspace_spaces.rs` | OpenLogi Settings → **Spaces & Pins** page (`SkyLightHealth` status, Space Guard, Backups, Pin Rules) |

---

### Task 1: Pure `spaces`, `MissionControlPlan`, `SpaceOrderRepair` & `PinMatcher` (`openlogi-workspaces-core`)

**Files:**
- Create: `crates/openlogi-workspaces-core/src/spaces.rs`
- Modify: `crates/openlogi-workspaces-core/src/{rules,lib}.rs`
- Test: `crates/openlogi-workspaces-core/src/spaces/tests.rs`, `src/rules/tests.rs`

**Interfaces:**
- `SkyLightHealth::evaluate(...)`, `plan_space_move(...)`, `MissionControlPlan::{refusal, blocking_windows, diff_spaces, space_button_indices}`, `SpaceOrderRepair::detect_drift(...)` (ignores `SpaceKind::Fullscreen`).
- `PinMatcher::decide(window, rules, displays, history)` (10s `manual_quiet_period`, `already_moved`, diacritic/case-insensitive `title_contains`, ignores all-Desktops windows).

- [ ] **Step 1: Write failing unit tests for `plan_space_move`, `MissionControlPlan::refusal`, `SpaceOrderRepair::detect_drift`, and `PinMatcher::decide`**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces-core spaces rules`
Expected: FAIL.

- [ ] **Step 3: Implement `spaces.rs` and extend `rules.rs`**

- [ ] **Step 4: Run native + `wasm32` checks**

Run: `cargo test -p openlogi-workspaces-core && cargo check -p openlogi-workspaces-core --target wasm32-unknown-unknown`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces-core
git commit -m "feat(workspaces-core): add SpaceMover planner, SpaceGuard repair, MissionControl rules, and PinMatcher"
```

---

### Task 2: macOS 4-Method `SpaceMover`, `SkyLightImage`, `MissionControlDriver`, `SpaceBindingsBackup` & `AxObserverHub` (`openlogi-workspaces`)

**Files:**
- Create: `crates/openlogi-workspaces/src/macos/{space_mover,skylight_image,mission_control,space_backup,ax_observer}.rs`
- Modify: `crates/openlogi-workspaces/src/{engine,macos/mod}.rs`, `Cargo.toml`, `.agents/rules/objc-ffi.md`
- Test: `crates/openlogi-workspaces/src/macos/space_mover/tests.rs`

**Interfaces:**
- `space_mover::move_windows(window_ids, target_space, requested)` (`BridgedExported` → `BridgedScanned` / `-performWithWMBridgeDelegate` → `CompatId` → `Legacy`, verified by `spaces_for_windows` read-back).
- `mission_control::{add_desktop, remove_desktop}` over Dock AX tree + `SpaceReader` verify.
- `space_backup::{create_backup, list_backups, restore_backup}` via `plist` with schema validation and automatic pre-restore safety snapshot.
- `ax_observer::AxObserverHub` broadcasting `WindowCreated` / `WindowMoved` events.

- [ ] **Step 1: Write failing tests for `SpaceMover` fallback order, `RestoreEngine` 8-desktop cap, and `space_backup` plist validation + pre-restore safety snapshot**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces space_mover space_backup`
Expected: FAIL.

- [ ] **Step 3: Implement the 5 macOS modules, wire `SpaceMover` + opt-in `MissionControlDesktopAdder` into `RestoreEngine`, and update `.agents/rules/objc-ffi.md`**

- [ ] **Step 4: Run tests, clippy, and `ast-grep`**

Run: `cargo test -p openlogi-workspaces && cargo clippy -p openlogi-workspaces --all-targets -- -D warnings && cargo xtask ci ast-grep`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces .agents/rules/objc-ffi.md
git commit -m "feat(workspaces): implement 4-method SpaceMover, MissionControlDriver, AxObserverHub, and Space backups"
```

---

### Task 3: `SpaceGuardController` & `PinWatcherController` Runtime Services (`openlogi-workspaces`)

**Files:**
- Create: `crates/openlogi-workspaces/src/{space_guard,pin_watcher}.rs`
- Modify: `crates/openlogi-workspaces/src/{engine,lib}.rs`
- Test: `crates/openlogi-workspaces/src/space_guard/tests.rs`, `src/pin_watcher/tests.rs`

**Interfaces:**
- `SpaceGuardController`: `check_now()`, `repair()`, background watch reacting to Space/Display notifications when `watch_enabled`.
- `PinWatcherController`: subscribes to `AxObserverHub`, evaluates `PinMatcher::decide`, invokes `SpaceMover`, tracks `already_moved` and `manual_move_times`.

- [ ] **Step 1: Write failing fake-platform tests for `SpaceGuardController` (debounce confirmation, ignores full-screen Spaces, takes backup before repair) and `PinWatcherController` (pins once, honors 10s manual quiet period)**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces space_guard pin_watcher`
Expected: FAIL.

- [ ] **Step 3: Implement `space_guard.rs` and `pin_watcher.rs`, mounting both in `WorkspaceManager`**

- [ ] **Step 4: Run tests and clippy**

Run: `cargo test -p openlogi-workspaces && cargo clippy -p openlogi-workspaces --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces
git commit -m "feat(workspaces): add SpaceGuard drift watcher/repair and PinWatcher runtime controllers"
```

---

### Task 4: IPC Wiring & Settings → Spaces & Pins Page (`openlogi-ipc`, `openlogi-agent`, `openlogi-desktop`)

**Files:**
- Modify: `crates/openlogi-ipc/src/ipc.rs`, `tests/wire_format.rs`
- Modify: `crates/openlogi-agent-core/src/observable.rs`, `crates/openlogi-agent/src/server.rs`, `src/bin/mock_agent.rs`
- Create: `crates/openlogi-desktop/src/windows/settings/workspace_spaces.rs`
- Modify: `crates/openlogi-desktop/src/windows/settings.rs`, `src/services/ipc.rs`, `crates/openlogi-ui/locales/*.toml`
- Test: `crates/openlogi-ipc/tests/wire_format.rs`, `crates/openlogi-desktop/src/windows/tests.rs`

**Interfaces:**
- Appended to `Agent` (v45): `workspace_pin_rule_add`, `workspace_pin_rule_remove`, `workspace_space_guard_check`, `workspace_space_guard_repair`, `workspace_space_backup_list`, `workspace_space_backup_create`, `workspace_space_backup_restore`, `workspace_desktop_add`.
- Settings → **Spaces & Pins** (`workspace_spaces.rs`): live `SkyLightHealth` status card (`Ok`/`Degraded`/`Unavailable` + fallbacks), Space Guard switches + Repair button, Space Backups list + Create/Restore (with confirmation), and Pin Rules table.

- [ ] **Step 1: Add failing `wire_format` golden assertions and `SettingsPage::index` tests**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-ipc --test wire_format && cargo test -p openlogi-desktop windows::tests`
Expected: FAIL.

- [ ] **Step 3: Wire the 8 IPC RPCs in agent/mock/desktop, build `workspace_spaces.rs`, and update all 25 locale files**

- [ ] **Step 4: Run IPC, agent, and desktop tests + clippy**

Run: `cargo test -p openlogi-ipc -p openlogi-agent -p openlogi-desktop && cargo clippy -p openlogi-desktop -p openlogi-agent --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-ipc crates/openlogi-agent-core crates/openlogi-agent crates/openlogi-desktop crates/openlogi-ui/locales
git commit -m "feat(ipc,gui): wire Spaces Guard, Backups, and Pin Rules into IPC and Settings"
```
