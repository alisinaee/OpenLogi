# M1: Workspace Profiles, Capture, Plan, Restore, Verify & App Switcher Fusion — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver native Workspace Profile capture, dry-run planning, scoped restore (launch sequencing, content restoration, Electron settle pass, Stage Manager awareness, live progress), live verification, `openlogi-ipc` v45 RPCs, tray Workspaces menu, `Action::RunWorkspaceProfile` / `CaptureWorkspace` hardware bindings, **native App Switcher / Dashboard `RowKind::Workspaces` & `Widget::Workspace` tiles**, and core `openlogi workspace` CLI commands.

**Architecture:** Pure display matching, window matching, restore planning, content planning, and resize-limit learning live in `openlogi-workspaces-core`. `openlogi-workspaces` implements `RestoreEngine`, `ProfileCapture`, and `ProfileVerifier` behind `RestoreEnvironment` (with a full macOS backend over `openlogi-inject::macos_platform` plus deterministic fakes for cross-platform tests). `openlogi-agent-core` hosts `WorkspaceManager` inside `ObservableState`, feeds live workspace summaries into `SwitcherSources` (so the App Switcher renders a native `Workspaces` row and live `Widget::Workspace` tile just like `Clipboard`!), and serves `openlogi-ipc` v45 RPCs.

**Tech Stack:** Rust edition 2024, `openlogi-core`, `openlogi-workspaces-core`, `openlogi-workspaces`, `openlogi-inject::macos_platform`, `openlogi-ipc` (tarpc/bincode v45), `openlogi-ui`, `openlogi-overlay`, `openlogi-agent`, `openlogi-cli`.

**Spec:** [2026-11-28-native-workspaces-design.md](../specs/2026-11-28-native-workspaces-design.md)

## Global Constraints

- Join unreleased `PROTOCOL_VERSION = 45` (append all new `Agent` methods, `Action` variants, `Widget` variants, `RowKind` variants, and struct fields last; extend `/// v45:` doc comment; regenerate `crates/openlogi-ipc/tests/wire_format.rs` goldens).
- Never read `kCGWindowName` via `CGWindowListCopyWindowInfo` (triggers Screen Recording TCC prompt); read window titles exclusively via `AXUIElement`.
- Single-flight restore lock with cooperative `CancellationToken`; concurrent runs return `WorkspaceError::RunAlreadyInProgress`.
- Record every new macOS FFI file under `crates/openlogi-workspaces/src/macos/` in `.agents/rules/objc-ffi.md` and use `Retained<T>` / `CFRetained<T>` with explicit `SAFETY` comments.

## Review Focus

1. **Unintentional Screen Recording TCC prompt during window scan:** Accessing `kCGWindowName` prompts macOS Screen Recording — pinned by Task 2 (`WindowCatalog` never touches `kCGWindowName`).
2. **Electron / Chrome self-resize drift after restore:** Apps like VS Code and Chrome clamp or reset frames ~500ms after AX resize — pinned by Task 3's Electron settle-pass test (re-checks frames after settle delay and retries once when drift > 2pt).
3. **Stage Manager mismatch scrambling strip windows:** Restoring with mismatched Stage Manager state emits a warning and marks unraisable strip windows `Skipped`, never `Failed` — pinned by Task 3's Stage Manager test.
4. **Concurrent profile runs racing over windows:** Triggering a workspace profile from mouse/Switcher while a tray/CLI restore runs returns `WorkspaceError::RunAlreadyInProgress` cleanly — pinned by Task 3's concurrency test.
5. **Positional bincode compatibility regression on v45:** Appending `Action::RunWorkspaceProfile`/`CaptureWorkspace`, `Widget::Workspace`, `RowKind::Workspaces`, and `Agent::workspace_*` must preserve every existing ordinal — pinned by Task 4's `wire_format` golden test.

---

## File Structure

| Action | Path | Responsibility |
|---|---|---|
| Create | `crates/openlogi-workspaces-core/src/display_map.rs`, `src/restore.rs`, `src/wire.rs` | `monitor_set_key`, multi-tier display matching, `remap_frame`, `WindowMatcher`, `RestoreScope`, `RestorePlanner`, `RestoreReport`, `RunProgress`, `ContentPlan`, `SizeLimitLearning`, positional-bincode-safe wire DTOs |
| Create | `crates/openlogi-workspaces/src/macos/{mod,displays,skylight,ax,stage_manager,app_launcher,content}.rs` | macOS `DisplayMap::live`, `SpaceReader` + `SkyLightHealth::current` + `WindowCatalog`, `AXElement` writes + `_AXUIElementCreateWithRemoteToken` remote AX + `WindowMover` + resize-limit probing, Stage Manager detection, `NSWorkspace` launcher, `ContentRestorer` |
| Create | `crates/openlogi-workspaces/src/{engine,capture,verify}.rs` | `RestoreEnvironment` trait, `WorkspaceManager` + `RestoreEngine` (single-flight + cancellation + launch/rescan + settle pass), selective `ProfileCapture`, `ProfileVerifier` |
| Modify | `crates/openlogi-core/src/binding/{action,category}.rs`, `src/binding/action_ring/icon.rs`, `src/switcher_layout.rs`, `src/switcher_layout/{widget,view}.rs`, `crates/openlogi-ui/src/switcher_card.rs`, `crates/openlogi-ui/action-icons/` | Append `Action::RunWorkspaceProfile(Uuid)` & `CaptureWorkspace`, `Category::Workspaces`, `Widget::Workspace`, `RowKind::Workspaces` + `WorkspaceRowData`, SVGs, and Switcher card rendering |
| Modify | `crates/openlogi-ipc/src/{ipc,client}.rs`, `tests/wire_format.rs` | Append `observe_workspaces`, `switcher_workspace_action`, and core `workspace_*` profile/capture/plan/run/verify/import RPCs (v45) |
| Modify | `crates/openlogi-agent-core/src/{observable,switcher,orchestrator}.rs`, `src/runtime/button.rs`, `crates/openlogi-agent/src/{server,tray,lifecycle}.rs`, `src/bin/mock_agent.rs` | Host `WorkspaceManager` in agent, publish live workspace rows/readings to Switcher, dispatch `Action::RunWorkspaceProfile`/`CaptureWorkspace`, wire tray Workspaces submenu + progress/Stop row |
| Modify | `crates/openlogi-overlay/src/{app_switcher,ipc}.rs`, `crates/openlogi-desktop/src/services/ipc.rs`, `src/features/workspaces/mod.rs` | Click-mode Switcher workspace row/tile dispatch + initial profile list & Run/Capture UI in `Workspaces` tab |
| Create | `crates/openlogi-cli/src/cmd/workspace.rs`, `src/cmd/workspace/{envelope,profiles,inspect}.rs` | Core `openlogi workspace` CLI (`status`, `doctor`, `spaces`, `windows`, `profile`, `capture`, `plan`, `run`, `verify`, `import-legacy`) with `--json`, NDJSON streaming, `--via app|direct|auto`, exit codes `0..6` |

---

### Task 1: Pure `DisplayMap`, `WindowMatcher`, `RestorePlanner`, `ContentPlan` & `SizeLimitLearning` (`openlogi-workspaces-core`)

**Files:**
- Create: `crates/openlogi-workspaces-core/src/display_map.rs`, `src/restore.rs`, `src/wire.rs`
- Modify: `crates/openlogi-workspaces-core/src/lib.rs`
- Test: `crates/openlogi-workspaces-core/src/display_map/tests.rs`, `src/restore/tests.rs`

**Interfaces:**
- `display_map`: `monitor_set_key(&[DisplayIdentity]) -> String`, `match_displays(saved, live) -> DisplayMapping`, `remap_frame(&WindowSnapshot, &DisplayIdentity) -> Rect`.
- `restore`: `match_windows(&[WindowSnapshot], &[LiveWindow]) -> WindowMatchResult`, `build_restore_plan(...) -> RestorePlan`, `plan_content(...) -> ContentPlan`, `learn_size_limits(requested, observed, previous, existing) -> (WindowResizeLimits, Option<SizeClampNote>)`.
- `wire`: bincode-safe `WorkspaceSnapshot`, `WorkspaceRunState`, `WorkspaceCompareReport`, `WorkspaceDoctorReport`, `WorkspaceWindowFilter`, `WorkspaceError`, `CaptureSelector`.

- [ ] **Step 1: Write failing tests covering order-independent `monitor_set_key`, resolution-change `remap_frame`, multi-signal `match_windows` (`TitleMatch::Contains` + `document_path`), scoped `RestoreScope::Desktop` filtering, Stage Manager mismatch warning, and `bincode::DefaultOptions` wire DTO round-trip**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces-core`
Expected: FAIL.

- [ ] **Step 3: Implement `display_map.rs`, `restore.rs`, and `wire.rs`**

- [ ] **Step 4: Run native and `wasm32` checks**

Run: `cargo test -p openlogi-workspaces-core && cargo check -p openlogi-workspaces-core --target wasm32-unknown-unknown`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces-core
git commit -m "feat(workspaces-core): add display matching, window matching, restore planner, and wire DTOs"
```

---

### Task 2: macOS Display, SkyLight Reader, AX WindowMover, Remote AX, Stage Manager & Launcher (`openlogi-workspaces`)

**Files:**
- Create: `crates/openlogi-workspaces/src/macos/{mod,displays,skylight,ax,stage_manager,app_launcher,content}.rs`
- Modify: `crates/openlogi-workspaces/src/lib.rs`, `Cargo.toml`, `.agents/rules/objc-ffi.md`
- Test: `crates/openlogi-workspaces/src/macos/tests.rs`

**Interfaces:**
- `MacOsWorkspacePlatform` implementing `WorkspacePlatform` + `RestoreEnvironment` over `openlogi_inject::macos_platform`:
  - `displays::live_displays() -> Vec<DisplayIdentity>` (bottom-left → global top-left conversion)
  - `skylight::{probe_health, read_display_spaces, spaces_for_windows, window_catalog}` (explicitly never reads `kCGWindowName`)
  - `ax::{scan_app_windows, remote_window_element, move_and_resize, probe_resize_limits}` (size → position → size double-pass)
  - `stage_manager::{is_enabled, classify_windows}`
  - `app_launcher::launch_app(req, cancel)` & `content::{open_content_item, capture_browser_tabs_opt_in}`

- [ ] **Step 1: Write failing tests for coordinate conversion, `SkyLightHealth::evaluate`, and `WindowMover` double-pass verification logic**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces`
Expected: FAIL.

- [ ] **Step 3: Implement the macOS modules using `openlogi_inject::macos_platform` and update `.agents/rules/objc-ffi.md`**

- [ ] **Step 4: Run tests, clippy, and `ast-grep`**

Run: `cargo test -p openlogi-workspaces && cargo clippy -p openlogi-workspaces --all-targets -- -D warnings && cargo xtask ci ast-grep`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces .agents/rules/objc-ffi.md
git commit -m "feat(workspaces): implement macOS display, SkyLight, AX mover, remote AX, and launcher backend"
```

---

### Task 3: `RestoreEngine`, Selective `ProfileCapture` & `ProfileVerifier` (`openlogi-workspaces`)

**Files:**
- Create: `crates/openlogi-workspaces/src/{engine,capture,verify}.rs`
- Modify: `crates/openlogi-workspaces/src/{platform,lib}.rs`
- Test: `crates/openlogi-workspaces/src/engine/tests.rs`

**Interfaces:**
- `WorkspaceManager`: single-flight `run_lock`, `CancellationToken`, `capture_profile(name, selectors, now_ms)`, `plan_restore(id, scope)`, `run_profile(id, scope, dry_run, on_progress)`, `cancel_run()`, `verify_profile(id)`.

- [ ] **Step 1: Write failing fake-environment tests in `crates/openlogi-workspaces/src/engine/tests.rs`**

Assert:
- Full restore launches closed apps (`Sequential` with delay and `Parallel`), re-scans, moves windows, and reports `succeeded`.
- Electron drift settle pass detects 20pt post-move drift and re-applies frame once.
- Stage Manager strip windows finish `Skipped`, not `Failed`.
- `cancel_run()` aborts between steps and returns partial report (`cancelled: true`).
- Concurrent `run_profile` returns `Err(WorkspaceError::RunAlreadyInProgress)`.
- Selective capture (`App` + `Desktop`) captures the exact union of matching windows.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces engine::tests`
Expected: FAIL.

- [ ] **Step 3: Implement `engine.rs`, `capture.rs`, and `verify.rs`**

- [ ] **Step 4: Run tests and clippy**

Run: `cargo test -p openlogi-workspaces && cargo clippy -p openlogi-workspaces --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces
git commit -m "feat(workspaces): implement RestoreEngine, selective capture, and live verifier"
```

---

### Task 4: Native `Action` Bindings, App Switcher `RowKind::Workspaces` / `Widget::Workspace`, IPC v45 & Tray

**Files:**
- Modify: `crates/openlogi-core/src/binding/{action,category}.rs`, `src/binding/action_ring/icon.rs`, `src/switcher_layout.rs`, `src/switcher_layout/{widget,view}.rs`
- Create: `crates/openlogi-ui/action-icons/workspace-profile.svg`, `workspace-capture.svg`
- Modify: `crates/openlogi-ui/src/switcher_card.rs`, `crates/openlogi-overlay/src/{app_switcher,ipc}.rs`
- Modify: `crates/openlogi-ipc/src/{ipc,client}.rs`, `tests/wire_format.rs`
- Modify: `crates/openlogi-agent-core/src/{observable,switcher,orchestrator}.rs`, `src/runtime/button.rs`
- Modify: `crates/openlogi-agent/src/{server,tray,lifecycle}.rs`, `src/bin/mock_agent.rs`
- Modify: `crates/openlogi-desktop/src/services/ipc.rs`, `src/features/workspaces/mod.rs`

**Interfaces:**
- Appended to `Action`: `RunWorkspaceProfile(Uuid)`, `CaptureWorkspace`.
- Appended to `Widget`: `Widget::Workspace` (`is_clickable() == true`).
- Appended to `RowKind`: `RowKind::Workspaces`, with `WorkspaceRowData` rendered natively in `openlogi-ui/src/switcher_card.rs` and clickable in `openlogi-overlay/src/app_switcher.rs` via `Agent::switcher_workspace_action`.
- Appended to `Agent` (v45): `observe_workspaces`, `switcher_workspace_action`, `workspace_status`, `workspace_doctor`, `workspace_spaces`, `workspace_windows_list`, `workspace_window_limits`, `workspace_profiles_list`, `workspace_profile_get`, `workspace_profile_save`, `workspace_profile_delete`, `workspace_profile_restore_deleted`, `workspace_profile_capture`, `workspace_profile_plan`, `workspace_profile_run`, `workspace_profile_cancel_run`, `workspace_profile_verify`, `workspace_profile_export`, `workspace_profile_import`, `workspace_import_legacy`.
- Tray adds native **Workspaces** section (Run Profile + scoped submenu + active progress/Stop + Capture Workspace + Open Workspaces) and syncs profile `KeyCombo`s into `hotkey_macos::sync_workspace_hotkeys`.

- [ ] **Step 1: Add failing `wire_format` golden tests, `switcher_layout` tests for `RowKind::Workspaces` / `Widget::Workspace`, and `Action::RunWorkspaceProfile` catalog tests**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-core switcher_layout binding && cargo test -p openlogi-ipc --test wire_format`
Expected: FAIL.

- [ ] **Step 3: Implement the `Action`, Switcher row/widget, IPC v45, agent, tray, overlay, and initial desktop `WorkspacesView` wiring; extend `/// v45:` doc comment without bumping `PROTOCOL_VERSION`**

- [ ] **Step 4: Verify wire goldens and workspace crate builds/tests**

Run: `cargo test -p openlogi-core -p openlogi-ipc -p openlogi-agent-core -p openlogi-agent -p openlogi-overlay && cargo check -p openlogi-desktop`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-core crates/openlogi-ui crates/openlogi-ipc crates/openlogi-agent-core crates/openlogi-agent crates/openlogi-overlay crates/openlogi-desktop
git commit -m "feat(ipc,switcher,agent): integrate native Workspace profiles into bindings, App Switcher, and tray"
```

---

### Task 5: Core `openlogi workspace` CLI

**Files:**
- Modify: `crates/openlogi-cli/Cargo.toml`, `src/cmd.rs`
- Create: `crates/openlogi-cli/src/cmd/workspace.rs`, `src/cmd/workspace/{envelope,profiles,inspect}.rs`
- Test: `crates/openlogi-cli/src/cmd/workspace/tests.rs`

**Interfaces:**
- Produces `openlogi workspace [--json] [--via app|direct|auto] <subcommand>`:
  - Exit codes: `0` ok, `1` runtime, `2` usage, `3` not found, `4` permission, `5` agent not running, `6` partial / verify mismatch.
  - JSON envelope + NDJSON `progress` stream on `run --json`.
  - Subcommands: `status`, `doctor`, `spaces`, `windows list|limits`, `profile list|show|create|copy|rename|delete|icon|shortcut|options|export|import|map`, `capture`, `plan`, `run`, `verify`, `import-legacy`.

- [ ] **Step 1: Write failing CLI unit tests for exit code mapping, JSON/NDJSON framing, scope validation, and `--yes` enforcement on `profile delete` / `run`**

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test -p openlogi-cli workspace::tests`
Expected: FAIL.

- [ ] **Step 3: Implement `openlogi-cli/src/cmd/workspace/` and register `Command::Workspace` in `cmd.rs`**

- [ ] **Step 4: Run CLI tests and clippy**

Run: `cargo test -p openlogi-cli workspace::tests && cargo clippy -p openlogi-cli --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-cli
git commit -m "feat(cli): add core openlogi workspace subcommands with JSON/NDJSON output and exit codes"
```
