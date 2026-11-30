# Native Workspaces & Window Management in OpenLogi — Master Roadmap (M0–M6)

> **For agentic workers:** Execute milestones in order **M0 → M6**. Each milestone plan is standalone and compatible with `superpowers:subagent-driven-development` (recommended) or `superpowers:executing-plans`. Every milestone leaves the full workspace compiling, formatted, linted, `wasm32`-clean, and tested before moving to the next milestone.

**Goal:** Build Workspaces & Window Management as a first-class, native OpenLogi feature (Rust + GPUI) with full functional parity to `/Users/ali/Works/windows_manager`, deeply integrated across OpenLogi's unified Main Window (`Devices | Workspaces | Switcher | Clipboard`), App Switcher / Dashboard, Desktop Switcher, Actions Ring, Mouse/Gesture/Keyboard bindings, unified Workflows, single tray, single Accessibility grant, `openlogi workspace` CLI, and unified `openlogi mcp` server.

**Spec:** [2026-11-28-native-workspaces-design.md](../specs/2026-11-28-native-workspaces-design.md)

## Execution Graph

```text
M0 (openlogi-core::workspaces, openlogi-workspaces-core + openlogi-workspaces,
    shared AX/SLS seam, KeyCombo multi-slot hotkey registry, Unified Main Window Tabs)
 │
 ▼
M1 (Workspace Profiles, Capture/Plan/Restore/Verify, IPC v45, Tray,
    Action bindings, Switcher RowKind::Workspaces + Widget::Workspace, Core CLI)
 │
 ├──────────────────────────────────────┐
 ▼                                      ▼
M2 (Zone Layouts, Snap-on-Drag HUD in   M4 (4-Method SpaceMover, MissionControl,
    openlogi-overlay, Snap/Size/Display     SpaceGuard, PinRules, SpaceBackups,
    Mouse/Gesture/Ring Actions,             Unified Desktop Switcher HUD)
    Auto-Profile, WindowRules)          │
 │                                      │
 ▼                                      │
M3 (Workspace Studio & Zone Layout      │
    Editor inline in Workspaces Tab)    │
 │                                      │
 └──────────────────┬───────────────────┘
                    ▼
M5 (Virtual Workspaces + Crash Recovery, Multitouch Trackpad Swipes,
    Unified OpenLogi WorkflowStep Recorder/Runner + Studio Workflows UI)
                    │
                    ▼
M6 (Full CLI, Unified `openlogi mcp` + Claude Connect in AI Agent Settings,
    Diagnostics & Debug Runner, 25-Locale i18n, ast-grep Guards & Full CI Gate)
```

## Milestone Plan Index

| # | Milestone | Plan Document | Key Exit Gate |
|---|---|---|---|
| **M0** | Foundation & Unified Main Window | [2026-11-28-workspaces-m0-foundation-and-shell.md](2026-11-28-workspaces-m0-foundation-and-shell.md) | `openlogi-core` & `openlogi-workspaces-core` compile for `wasm32-unknown-unknown`; shared `openlogi-inject::macos_platform` AX/SkyLight seam guarded by `ast-grep`; multi-slot `KeyCombo` Carbon hotkey registry live-reloads; Main Window switches `Devices \| Workspaces \| Switcher \| Clipboard` with camera teardown |
| **M1** | Profiles, Restore & Switcher Fusion | [2026-11-28-workspaces-m1-profiles-and-restore.md](2026-11-28-workspaces-m1-profiles-and-restore.md) | Scoped capture/plan/restore/verify passes fake-platform + macOS tests; v45 bincode wire goldens pass; tray Workspaces menu, `Action::RunWorkspaceProfile`, Switcher `RowKind::Workspaces` & `Widget::Workspace`, and core `openlogi workspace` CLI work end to end |
| **M2** | Layouts, Snap HUD, Gestures & Auto-Profile | [2026-11-28-workspaces-m2-layouts-snap-hotkeys-autoprofile.md](2026-11-28-workspaces-m2-layouts-snap-hotkeys-autoprofile.md) | Option-drag displays click-through Snap HUD in `openlogi-overlay`; zone/size-cycle/move-display work from hotkeys, mouse buttons, gestures, Actions Ring & Switcher; `AutoProfileController` coalesces bursts & honors cooldown; `WindowRules` enforced |
| **M3** | Workspace Studio & Layout Editor (GPUI) | [2026-11-28-workspaces-m3-workspace-studio-and-layout-editor.md](2026-11-28-workspaces-m3-workspace-studio-and-layout-editor.md) | Inline Workspace Studio & Zone Layout Editor functional inside `Workspaces` tab at `1240×780` and `960×640`; drag/resize/snapping/linked-resize/undo, App Library, Compare, Restore Preview, Launch Order, draft recovery, and `ui/gallery.rs` updated |
| **M4** | Spaces, Guard, Pins & Backups | [2026-11-28-workspaces-m4-spaces-guard-pins-backups.md](2026-11-28-workspaces-m4-spaces-guard-pins-backups.md) | 4-method `SpaceMover` + `SkyLightImage`; `MissionControlDriver` desktop add/remove (8/run cap); `SpaceGuard` watch & auto-repair; `SpaceBindingsBackup`; `PinRules` + `PinWatcher`; unified Desktop Switcher HUD; Settings Spaces & Pins page |
| **M5** | Virtual Workspaces, Swipes & Unified Workflows | [2026-11-28-workspaces-m5-virtual-workspaces-gestures-workflows.md](2026-11-28-workspaces-m5-virtual-workspaces-gestures-workflows.md) | `VirtualWorkspaceController` with unconditional startup crash recovery; `MultitouchSupport` swipe recognizer; unified `WorkflowStep::{ClickElement, WaitForElement, TerminalCommand}` + `ActionRecorder` working in BOTH Workspace Profiles and mouse/Ring/Switcher `Action::Workflow`; Studio Workflows/Recording UI |
| **M6** | Full CLI, Unified MCP, Diagnostics & CI Gate | [2026-11-28-workspaces-m6-cli-mcp-diagnostics-ci.md](2026-11-28-workspaces-m6-cli-mcp-diagnostics-ci.md) | Complete `openlogi workspace` CLI + unified `openlogi mcp` (Devices + Workspaces + Clipboard + Config) + Claude Code/Desktop connect in `Settings → AI Agent`; `SkyLightHealth` / Bug Report / Debug Runner in `Settings → Diagnostics`; 25-locale i18n parity; `ast-grep` guards & full workspace CI gate green |

## Standard Verification Gate (Run at End of Every Milestone)

```sh
# 1. wasm32 portability check
cargo check -p openlogi-core --no-default-features --target wasm32-unknown-unknown
cargo check -p openlogi-workspaces-core --target wasm32-unknown-unknown

# 2. Positional bincode wire golden check
cargo test -p openlogi-ipc --test wire_format

# 3. Formatting, lints, unit & integration tests
export RUSTFLAGS="-D warnings"
cargo fmt --all -- --check
cargo clippy -p openlogi-core -p openlogi-workspaces-core -p openlogi-workspaces -p openlogi-ipc -p openlogi-inject -p openlogi-agent-core -p openlogi-agent -p openlogi-desktop -p openlogi-overlay -p openlogi-cli --all-targets -- -D warnings
cargo test -p openlogi-core -p openlogi-workspaces-core -p openlogi-workspaces -p openlogi-ipc

# 4. Non-GUI rustdoc + ast-grep guards
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items --exclude openlogi-ui --exclude openlogi-desktop --exclude openlogi-overlay --exclude openlogi-agent
cargo xtask ci ast-grep
```
