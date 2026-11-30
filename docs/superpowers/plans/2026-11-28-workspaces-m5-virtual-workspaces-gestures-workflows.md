# M5: Virtual Workspaces, Trackpad Swipes & Unified Recorded Workflows — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver native Virtual Workspaces (hide / corner-park / mixed mode, app-switch follower, startup crash recovery, `MultitouchSupport` trackpad swipe recognition, Desktop Switcher HUD & App Switcher fusion, tray/Settings UI, and `Action::*VirtualWorkspace` bindings) AND unify recorded UI automations directly into OpenLogi's native `WorkflowStep` / `Action::Workflow` engine so recorded macros run identically in Workspace Profiles (before/after restore) AND on mouse buttons, Actions Ring slots, or App Switcher tiles.

**Architecture:** `openlogi-core::binding::WorkflowStep` gains `ClickElement`, `WaitForElement`, and `TerminalCommand` (one workflow engine for the whole app — zero duplicate macro runner!). `openlogi-workspaces-core` owns pure `VirtualWorkspaceModel` / `MixedMode`, `SwipeRecognizer`, and `RecordingAnalyzer` (which emits native `WorkflowStep`s). `openlogi-inject` executes the extended `WorkflowStep`s (with `AXPress` → synthesized-click fallback), while `openlogi-workspaces` implements `VirtualWorkspaceController` (with atomic `HiddenWindowRecord` startup crash recovery), `TrackpadReader` (`dlopen` `MultitouchSupport.framework`), and `ActionRecorder`. `openlogi-desktop` completes the Workspace Studio **Workflows** tab + Recording Panel/Review Sheet and Settings → Virtual Workspaces.

**Tech Stack:** Rust edition 2024, `openlogi-core`, `openlogi-workspaces-core`, `openlogi-workspaces`, `openlogi-inject`, `MultitouchSupport.framework` (`dlopen`/`dlsym`), `openlogi-ipc`, `openlogi-overlay`, `openlogi-desktop`.

**Spec:** [2026-11-28-native-workspaces-design.md](../specs/2026-11-28-native-workspaces-design.md)

## Global Constraints

- Virtual Workspaces is opt-in (`virtual_workspaces.enabled == false` by default), EXCEPT **startup crash recovery**, which unconditionally restores any persisted `HiddenWindowRecord` on every `openlogi-agent` boot.
- `MultitouchSupport.framework` MUST resolve dynamically via `dlopen`/`dlsym` (never strongly linked); missing symbols degrade cleanly without crashing on macOS 13–26+.
- Recorded steps produce native `openlogi_core::binding::WorkflowStep` values executed by ONE unified runner (`openlogi-inject` + `ActionRunner` timeouts/cancellation), usable in both Workspace Profiles and `Action::Workflow`.
- Keep `.agents/rules/objc-ffi.md` and `openlogi-ipc` v45 wire goldens strictly in sync.

## Review Focus

1. **Windows permanently stranded off-screen after `openlogi-agent` crash or `kill -9`:** `VirtualWorkspaceController` must atomically flush `HiddenWindowRecord` (with original frame) BEFORE corner-parking/hiding and unconditionally restore leftover records on next agent startup — pinned by Task 2's crash-recovery test.
2. **Trackpad swipe firing during normal 2-finger scrolling or zooming:** `SwipeRecognizer` must enforce finger count (3+ fingers), horizontal displacement threshold, and reject vertical/diagonal scroll trajectories — pinned by Task 1's gesture tests.
3. **App-switch follower causing infinite workspace ping-pong:** `WorkspaceActivationObserver` must suppress follow-app-switch triggers during an active switch lease window — pinned by Task 2's suppression test.
4. **Recording terminal typing producing 40 noisy keystroke steps instead of one command:** `RecordingAnalyzer` must coalesce typing inside terminal apps (`Terminal`, `iTerm2`, `Ghostty`, `Warp`, `Alacritty`, `Kitty`, `WezTerm`) ending in Return into one `WorkflowStep::TerminalCommand` — pinned by Task 1's coalescing test.
5. **Non-pressable AX elements (Electron/SwiftUI divs) failing replay:** When `AXPress` returns `AXError::ActionUnsupported`, the unified `WorkflowStep::ClickElement` executor must resolve `AXPosition`+`AXSize` center and fall back to synthesized click — pinned by Task 3's click-fallback test.

---

## File Structure

| Action | Path | Responsibility |
|---|---|---|
| Modify | `crates/openlogi-core/src/binding/action.rs`, `src/binding/action_ring/icon.rs`, `crates/openlogi-ui/action-icons/workspace-virtual.svg` | Append `Action::SwitchVirtualWorkspace(u8)`, `NextVirtualWorkspace`, `PrevVirtualWorkspace`; append `WorkflowStep::{ClickElement(ElementStep), WaitForElement(WaitElementStep), TerminalCommand { app, command }}` + native SVG |
| Create | `crates/openlogi-workspaces-core/src/{virtual_ws,recording}.rs` | `VirtualWorkspace`, `HideMethod`, `HiddenWindowRecord`, `VirtualWorkspaceModel`, `MixedMode`, `SwipeDirection`, `SwipeRecognizer`, `RecordedEvent`, `RecordingAnalyzer` (emitting `WorkflowStep`s), `StepSummary`, `TerminalApp` |
| Modify | `crates/openlogi-inject/src/inject.rs`, `src/inject/macos/{ax,workflow}.rs` | Execute extended `WorkflowStep::{ClickElement, WaitForElement, TerminalCommand}` with AX structural-hop element search + `AXPress`→synthesized-click fallback + per-step timeout & cancellation |
| Create | `crates/openlogi-workspaces/src/{virtual_ws,recorder}.rs`, `src/macos/{trackpad,recorder_io}.rs` | `VirtualWorkspaceController` (crash recovery + switch + follower + suppression lease), `MultitouchSupport` `TrackpadReader` (96-byte `MTTouch` decoder), `ActionRecorderController`, `RecorderEventSource` |
| Modify | `crates/openlogi-workspaces/src/engine.rs`, `crates/openlogi-ipc/src/ipc.rs`, `tests/wire_format.rs`, `crates/openlogi-agent-core/src/{observable,switcher,runtime/button}.rs`, `crates/openlogi-agent/src/{server,tray,lifecycle}.rs`, `src/bin/mock_agent.rs`, `crates/openlogi-overlay/src/desktop_switch.rs` | Wire Before/After `ProfileWorkflow` phases into `RestoreEngine`; append `workspace_virtual_*` & `workspace_record_*`/`workspace_workflow_run` RPCs (v45); drive `desktop_switch.rs` HUD + Switcher `RowKind::Workspaces` + tray Virtual Workspaces menu; run crash recovery on boot |
| Create | `crates/openlogi-desktop/src/features/workspaces/{workflows_panel,recording_sheet}.rs`, `crates/openlogi-desktop/src/windows/settings/workspace_virtual.rs` | Studio **Workflows** tab (collapsible cards, step icons, reorder, inline test-run, Recording Panel & Review Sheet) + Settings → **Virtual Workspaces** page |

---

### Task 1: Unified `WorkflowStep` Extensions, `VirtualWorkspaceModel`, `SwipeRecognizer` & `RecordingAnalyzer` (`openlogi-core`, `openlogi-workspaces-core`)

**Files:**
- Modify: `crates/openlogi-core/src/binding/action.rs`
- Create: `crates/openlogi-workspaces-core/src/{virtual_ws,recording}.rs`
- Modify: `crates/openlogi-workspaces-core/src/{profile,lib}.rs`
- Test: `crates/openlogi-workspaces-core/src/virtual_ws/tests.rs`, `src/recording/tests.rs`

**Interfaces:**
- Appended to `openlogi_core::binding::WorkflowStep`: `ClickElement(ElementStep)`, `WaitForElement(WaitElementStep)`, `TerminalCommand { app: Option<String>, command: String }` (bincode-safe structs: `ElementLocator`, `ElementMatcher`, `StructuralHop`, `MatchPreference`, `ClickMode`, `ElementExpectation`).
- `VirtualWorkspaceModel::plan_switch(...) -> VirtualSwitchPlan` (`MixedMode`: hide whole app when all windows leave; corner-park individual windows otherwise).
- `SwipeRecognizer::ingest(SwipeFrame, natural: bool) -> Option<SwipeDirection>`.
- `RecordingAnalyzer::analyze(&[RecordedEvent]) -> Vec<WorkflowStep>`.

- [ ] **Step 1: Write failing tests for `MixedMode`, `SwipeRecognizer` (3-finger horizontal triggers; 2-finger / vertical ignored; `natural` flips direction), `RecordingAnalyzer` terminal-command coalescing into `WorkflowStep::TerminalCommand`, and `bincode::DefaultOptions` round-trip**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-core binding && cargo test -p openlogi-workspaces-core virtual_ws recording`
Expected: FAIL.

- [ ] **Step 3: Implement `WorkflowStep` additions in `openlogi-core` and `virtual_ws.rs` + `recording.rs` in `openlogi-workspaces-core`**

- [ ] **Step 4: Run native + `wasm32` checks**

Run: `cargo test -p openlogi-core -p openlogi-workspaces-core && cargo check -p openlogi-core --no-default-features --target wasm32-unknown-unknown && cargo check -p openlogi-workspaces-core --target wasm32-unknown-unknown`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-core crates/openlogi-workspaces-core
git commit -m "feat(core,workspaces-core): unify WorkflowStep with AX/terminal recording and add Virtual Workspaces + SwipeRecognizer"
```

---

### Task 2: `VirtualWorkspaceController` (with Startup Crash Recovery) & `MultitouchSupport` `TrackpadReader` (`openlogi-workspaces`)

**Files:**
- Create: `crates/openlogi-workspaces/src/virtual_ws.rs`, `src/macos/trackpad.rs`
- Modify: `crates/openlogi-workspaces/src/{engine,macos/mod}.rs`, `.agents/rules/objc-ffi.md`
- Test: `crates/openlogi-workspaces/src/virtual_ws/tests.rs`

**Interfaces:**
- `VirtualWorkspaceController`: `recover_stranded_on_startup()`, `switch_to(index)`, `step(delta)`, `on_app_activated(bundle_id, pid)` (atomic journal flush BEFORE hide/park; suppression lease prevents ping-pong).
- `macos::trackpad::TrackpadReader` (`dlopen` `MultitouchSupport.framework`, decodes 96-byte `MTTouch` array, feeds `SwipeRecognizer`).

- [ ] **Step 1: Write failing fake-platform tests for startup crash recovery (stranded corner-parked window restored to original frame), atomic pre-park journal write, and activation suppression during switch**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces virtual_ws`
Expected: FAIL.

- [ ] **Step 3: Implement `virtual_ws.rs` and `macos/trackpad.rs`; update `.agents/rules/objc-ffi.md`**

- [ ] **Step 4: Run tests and clippy**

Run: `cargo test -p openlogi-workspaces && cargo clippy -p openlogi-workspaces --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces .agents/rules/objc-ffi.md
git commit -m "feat(workspaces): implement VirtualWorkspaceController with crash recovery and MultitouchSupport trackpad swipes"
```

---

### Task 3: Unified `WorkflowStep` Executor (`openlogi-inject`), `ActionRecorder` & `RestoreEngine` Hooks (`openlogi-workspaces`)

**Files:**
- Create: `crates/openlogi-inject/src/inject/macos/workflow.rs`
- Modify: `crates/openlogi-inject/src/inject.rs`, `src/inject/macos.rs`
- Create: `crates/openlogi-workspaces/src/recorder.rs`, `src/macos/recorder_io.rs`
- Modify: `crates/openlogi-workspaces/src/{engine,macos/mod}.rs`, `.agents/rules/objc-ffi.md`
- Test: `crates/openlogi-inject/src/inject/tests.rs`, `crates/openlogi-workspaces/src/recorder/tests.rs`

**Interfaces:**
- `openlogi_inject::execute_workflow_with_cancel(steps: &[WorkflowStep], cancel: &CancellationToken)` handles all existing steps PLUS `ClickElement` (AX search + `AXPress` → synthesized-click fallback), `WaitForElement` (bounded poll), and `TerminalCommand` (runs inside target terminal or shell).
- `ActionRecorderController` (`start(profile_id)`, `stop() -> Vec<WorkflowStep>`).
- `RestoreEngine::run_profile` runs `WorkflowPhase::BeforeRestore` before app launch and `WorkflowPhase::AfterRestore` after the Electron settle pass using the exact same executor.

- [ ] **Step 1: Write failing tests verifying `AXPress` unsupported → synthesized click fallback, step timeout, cooperative cancellation between steps, and `RestoreEngine` Before/After workflow ordering**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-inject workflow && cargo test -p openlogi-workspaces recorder`
Expected: FAIL.

- [ ] **Step 3: Implement unified `WorkflowStep` executor in `openlogi-inject`, `recorder.rs` / `recorder_io.rs` in `openlogi-workspaces`, wire `RestoreEngine`, and update `.agents/rules/objc-ffi.md`**

- [ ] **Step 4: Run tests and clippy**

Run: `cargo test -p openlogi-inject -p openlogi-workspaces && cargo clippy -p openlogi-inject -p openlogi-workspaces --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-inject crates/openlogi-workspaces .agents/rules/objc-ffi.md
git commit -m "feat(inject,workspaces): unify AX/terminal WorkflowStep execution with ActionRecorder and RestoreEngine"
```

---

### Task 4: Virtual Workspace Bindings, Desktop Switcher & App Switcher Fusion, Studio Workflows UI & Settings

**Files:**
- Modify: `crates/openlogi-core/src/binding/action.rs`, `src/binding/action_ring/icon.rs`, `crates/openlogi-ui/action-icons/workspace-virtual.svg`
- Modify: `crates/openlogi-ipc/src/ipc.rs`, `tests/wire_format.rs`
- Modify: `crates/openlogi-agent-core/src/{observable,switcher,runtime/button}.rs`, `crates/openlogi-agent/src/{server,tray,lifecycle}.rs`, `src/bin/mock_agent.rs`
- Modify: `crates/openlogi-overlay/src/desktop_switch.rs`
- Create: `crates/openlogi-desktop/src/features/workspaces/{workflows_panel,recording_sheet}.rs`, `crates/openlogi-desktop/src/windows/settings/workspace_virtual.rs`
- Modify: `crates/openlogi-desktop/src/features/workspaces/inspector.rs`, `crates/openlogi-desktop/src/windows/settings.rs`, `crates/openlogi-ui/locales/*.toml`
- Test: `crates/openlogi-ipc/tests/wire_format.rs`, `crates/openlogi-desktop/src/features/workspaces/tests.rs`

**Interfaces:**
- Appended to `Action`: `SwitchVirtualWorkspace(u8)`, `NextVirtualWorkspace`, `PrevVirtualWorkspace`.
- Appended to `Agent` (v45): `workspace_virtual_get`, `workspace_virtual_save`, `workspace_virtual_switch`, `workspace_virtual_step`, `workspace_record_start`, `workspace_record_stop`, `workspace_workflow_run`.
- `openlogi-agent/src/lifecycle.rs` unconditionally runs `recover_stranded_on_startup()` on boot and feeds Virtual Workspace switch notices into `desktop_switch.rs` HUD and `RowKind::Workspaces` in the App Switcher + tray Virtual Workspaces menu.
- Studio **Workflows** tab (`workflows_panel.rs`) & `RecordingSheet` (`recording_sheet.rs`) support collapsible workflow cards, step icons, reorder, inline test-run results, and live recording review (also reusable from OpenLogi's binding Workflow editor!).
- Settings → **Virtual Workspaces** (`workspace_virtual.rs`) provides opt-in toggle, natural swipe, follow-app-switch, workspace list editor, and `workspace.*` `ShortcutRecorder`s.

- [ ] **Step 1: Add failing `wire_format` golden tests, `Action::*VirtualWorkspace` tests, and Studio `workflows_panel` reorder/test-result tests**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-ipc --test wire_format && cargo test -p openlogi-desktop features::workspaces`
Expected: FAIL.

- [ ] **Step 3: Wire bindings, IPC v45, agent boot recovery, Desktop Switcher / App Switcher / tray fusion, Studio Workflows & Recording panels, Settings page, and all 25 locale files**

- [ ] **Step 4: Run tests and clippy across affected crates**

Run: `cargo test -p openlogi-core -p openlogi-ipc -p openlogi-agent -p openlogi-overlay -p openlogi-desktop && cargo clippy -p openlogi-agent -p openlogi-overlay -p openlogi-desktop --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-core crates/openlogi-ui crates/openlogi-ipc crates/openlogi-agent-core crates/openlogi-agent crates/openlogi-overlay crates/openlogi-desktop
git commit -m "feat(workspaces,overlay,gui): wire virtual workspaces, Desktop/App Switcher fusion, and Studio Workflows UI"
```
