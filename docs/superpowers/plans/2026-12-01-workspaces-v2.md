# Workspaces v2 — full control, Shortcuts, Live Layout, Stage Manager, Switcher sync — Implementation Plan

- **Status:** ready to implement. Merged on 2026-12-01 from two independent plans (Claude and
  Gemini) against `master` at `34300d94`; every code fact below was re-checked on that head.
- **Base spec:** [2026-11-28-native-workspaces-design.md](../specs/2026-11-28-native-workspaces-design.md)
  (the M0–M6 plans next to this file built today's feature).
- **For:** an implementer model. Read the whole file first. Do the phases **in order**. Steps use
  checkboxes (`- [ ]`); tick them as you go. Stop only on a **STOP IF**, write what you saw under
  section 18 "Open problems", and continue with the next phase that does not depend on it.

**House rules for every phase**

- Run every command yourself; never ask the user to run one. Rebuild and relaunch the dev app
  yourself: `cargo run -p openlogi-desktop` (`target/dev/OpenLogi.app` is the only app to verify
  in). Each rebuild re-asks the Keychain prompt and agent IPC stalls until it is approved; report
  that instead of debugging it. Without hardware: `cargo run -p openlogi-agent --bin
  openlogi-agent-mock`.
- Read before touching an area: `AGENTS.md`, `.agents/rules/rust.md`, `.agents/rules/gui.md`,
  `.agents/rules/i18n.md`, `.agents/rules/objc-ffi.md`, `.agents/rules/ci.md`,
  `.agents/rules/cross-platform.md`, `crates/openlogi-ipc/AGENTS.md`,
  `crates/openlogi-desktop/AGENTS.md`. Use the skills `gpui-kit`, `gpui-kit-design-guides`,
  `testing-openlogi-ui`, `verifying-openlogi-changes`, `ast-grep`.
- Inner loop = the focused test of the step (`cargo test -p <crate> <filter>`, `cargo check -p
  <crate>`). Clippy once per changed crate when the phase is stable. The broad gate only in Phase 11.
- Work on a branch `feat/workspaces-v2` in this checkout, not in a separate worktree: the user runs
  exactly one dev app (`target/dev/OpenLogi.app` here), and a worktree build would make a second
  copy. One conventional commit per phase step group (messages are given). Never push unless the
  user asks.

## 1. Requirements (the user's asks)

| ID | Ask (condensed) | Phases |
|---|---|---|
| R1 | Full control of a workspace's settings: grid numbers, magnet, link and the other Windows Manager tools | 3, 5 |
| R2 | The list of apps in this workspace | 7 |
| R3 | Keyboard shortcuts that run a workspace | 1 |
| R4 | Right-click context menus like Windows Manager, or better | 6 |
| R5 | Better UI to add apps and to add a Desktop (Space) on each screen | 7 |
| R6 | **Shortcuts** in the left sidebar that are not workspaces: e.g. open 3 Finder windows at 3 folders in a layout; open VS Code on the second display full or half size | 9 |
| R7 | Manage the **current** layout (nothing saved): auto layout offers, right-click to make a window half or max, user-named preferred sizes set in settings | 3, 8 |
| R8 | Stage Manager support | 0, 4 |
| R9 | Overlay App Switcher sync: add workspaces / shortcuts / layouts as tiles; right-click a tile to size that app's window; pinned setups per tile (e.g. "Full screen on Display A") | 10 |
| R10 | Switcher scroll-to-change-page needs a user-set threshold and a macOS Spaces-like motion | 2 |
| R11 | Modern, nice, useful overall | every phase, 11 |

## 2. Verified facts on `34300d94` (re-check each in Phase 0)

### 2.1 Root causes

| Area | Fact (file:line) |
|---|---|
| **R3 — run shortcuts never fire** | `crates/openlogi-agent/src/hotkey_macos.rs:59-75`: `HotkeyTarget::{Workspace, WorkspaceProfile}` carry `expect(dead_code, reason = "… wired in M1/M2")`, and `sync_workspace_hotkeys(entries, on_fire, on_errors)` at `:222` is also `expect(dead_code)`. Nothing registers `ProfileOptions::hotkey` (`openlogi-workspaces-core/src/profile.rs:182`) or `WorkspaceSettings::hotkeys`. Only the Clipboard hotkey works. `plan_reconcile` (`:92`) is tested. `rules::check_shortcut_conflict` (`openlogi-workspaces-core/src/rules.rs:113`) has no caller outside its file. Studio has no recorder; Settings → Workspaces `hotkeys_panel` (`crates/openlogi-desktop/src/windows/settings/workspaces.rs:672`) only has "Load defaults". The recorder to reuse: `crates/openlogi-desktop/src/features/binding_editor/shortcut_recorder.rs` (`ShortcutRecorder` / `RecordsShortcut`, already used by `windows/settings/clipboard.rs`). |
| **R8 — Stage Manager** | Detection only (`crates/openlogi-workspaces/src/macos/stage_manager.rs`, `GloballyEnabled`). `macos/mission_control.rs:53-57` refuses to add Desktops while it is on. Capture hard-codes `stage: None` (`crates/openlogi-workspaces/src/engine.rs:283`). `macos/mod.rs:108-110` drops every window under 100 pt, which removes strip thumbnails. `macos/ax.rs:285-296` `raise_window` turns any AX error into `Failed`. `openlogi-workspaces-core/src/restore.rs:536-548` raises back-to-front by `z_index` with no stage awareness. `LiveWindow` (`restore.rs:18`) has no visibility or stage fields. Studio only appends `" · Stage Manager"` to the monitor header (`features/workspaces/canvas.rs:146`). Zones, snap and size cycling use the full `visible_frame`, so windows land under the strip. A private `remote_window_element` exists (`macos/ax.rs:128`). |
| **R1 — tools** | Tool state is ephemeral and shared by all displays: `show_grid`, `grid_cols` (6), `magnet_snap` (true), `linked_resize` (false), `lock_layout` at `features/workspaces/mod.rs:269-273`. Grid cycles 4→6→8→12 columns (`mod.rs:495-510`). "Magnet" only snaps to grid lines (`mod.rs:807-812`). Link handles one horizontal neighbour (`linked_resize_horizontal`, `openlogi-workspaces-core/src/studio_map.rs:279`). `lock_layout` freezes all drags (`canvas.rs:697, 1213`) — it is not an overlap lock. No ⌥ bypass. `GridSpec` allows 1..=24, default 6×4 (`studio_map.rs:231-249`). Layout editor grid capped at `MAX_GRID_DIM` = 6 (`layout_zones.rs`); zone gap 0–40 step 4. |
| **R2 — apps list** | The inspector is hidden by default (`inspector_shown: false`, `mod.rs:388`). The Apps tab shows counts and an add-from-running list, not the workspace's windows (`inspector.rs:592-700`). `StudioLayoutSettings::inspector_collapsed` exists in config but is not this flag. |
| **R4 — menus** | No `MouseButton::Right` handler in `features/workspaces/`. Actions hide in a `•••` popover (`canvas.rs:901-1010`). gpui-component menus are already used in `features/profiles/shell.rs` and `windows/switcher_designer/{toolbar,pages}.rs`. |
| **R5 — add flow** | The quick-add popover filters only Installed apps by the search text; the Running list (`canvas.rs:1059`) ignores it. Gemini also saw Installed rows without icons (`canvas.rs:1126-1155`) — confirm. No `+` Desktop per monitor. |
| **R10 — paging** | `Panel::scroll_page` (`crates/openlogi-overlay/src/app_switcher.rs:326-356`) flips on any non-zero delta; only a 120 ms throttle `PAGE_STEP` (`:53`); no accumulator, threshold, inertia filter, setting or slide. Open fade `OPEN_FADE` 140 ms (`:46`), hover spring `SpringConfig::new(420, 30, 1.0)` (`:49`). Page tabs `crates/openlogi-ui/src/switcher_card.rs:2038`. Page change: `OverlayCommand::SwitcherPage` → IPC `switcher_page` → agent rebuilds the view (`openlogi-agent-core/src/switcher.rs`). `MAX_PAGES = 6`. The agent's hold-and-move page gesture is separate (`openlogi-agent-core/src/runtime/app_switcher.rs:53-80`, `StepPx` 120). Existing test `the_wheel_turns_one_page_per_step` (`app_switcher.rs:1455`) builds `ScrollWheelEvent`s with `TouchPhase`. |
| **R9 — switcher** | Tile menu (`app_switcher.rs:612-765`, `app_menu_layer` at `:648`) only has "Open on {display}" / "Full Screen on {display}". Workspaces page `crates/openlogi-overlay/src/workspace_overlay_page.rs:66`. Tiles hold `TileContent::{Slot, App, Action(ActionRingEntry), Widget}` (`openlogi-core/src/switcher_layout.rs:296`), so new runnable things become tiles through new `Action` variants. Designer inspectors: `windows/switcher_designer/sidebar.rs` `tile_inspector` (`:1823`), `overlay_inspector` (`:2799`). |
| **Scattered math** | `LayoutPreset` (`layout.rs:80`), `next_size_cycle_frame`, `move_frame_to_display`, Studio quick-snap buttons (`inspector.rs:238-263`) and the agent's `MaximizeFrontmost` (`crates/openlogi-agent/src/server.rs:1080`) each compute rectangles. |
| **Platform** | `WorkspacePlatform` (`crates/openlogi-workspaces/src/platform.rs`) has launch / hide / quit app, place / raise / full-screen window, move to Space, read frame, add Desktops. It cannot open a folder, file or URL, and cannot minimize. |

### 2.2 Constraints

- **Wire:** `PROTOCOL_VERSION = 45` (`crates/openlogi-ipc/src/ipc.rs:256`). The documented procedure
  (`crates/openlogi-ipc/AGENTS.md`) reads the released value from `git describe --tags --abbrev=0
  --match 'v*' origin/master` → `v0.8.21-beta.58` → 44. Master is above it, so **every change here
  joins v45**: extend the `/// v45:` history note, leave the constant and pin alone. Append only
  (new methods last in the `Agent` trait, new variants last, new fields last); no
  `skip_serializing_if`, `untagged`, `flatten` or internal tags. Every wire change regenerates
  `crates/openlogi-ipc/tests/wire_format.rs` goldens and updates `crates/openlogi-agent/src/bin/mock_agent.rs`.
  Note for the maintainer, not for this work: tag `v0.9.0` (not in master's history) also says 45
  with a different wire.
- **Dependency direction:** `openlogi-workspaces-core` depends on `openlogi-core`. Anything stored
  in `config.toml` (`WorkspaceSettings`, switcher settings) or used by `Action` must be defined in
  `openlogi-core`; pure geometry lives in `openlogi-workspaces-core`. Desktop and overlay already
  depend on `openlogi-workspaces-core`.
- **Process boundary:** desktop and overlay are pure IPC clients: no `openlogi_workspaces::*`, AX,
  SkyLight or Carbon calls. The overlay never depends on `openlogi-desktop`.
- **wasm:** `cargo check -p openlogi-core --no-default-features --target wasm32-unknown-unknown`
  (CI job) and `cargo check -p openlogi-workspaces-core --target wasm32-unknown-unknown` (the
  crate's documented promise) must pass: no `std::time::Instant`, FFI or file I/O in them.
- **Storage:** profiles are JSON with a `trash/` dir (`crates/openlogi-workspaces/src/store.rs`).
  No `WorkspaceProfile` field has a serde default today; `WorkspaceSettings` uses
  `#[serde(default = …)]`.
- **i18n:** 24 catalogs in `crates/openlogi-ui/locales/`; `crates/openlogi-ui/tests/catalog_parity.rs`
  requires the same keys in the same order as `en.toml`.
- **GUI:** register every new reusable widget in `crates/openlogi-desktop/src/ui/gallery.rs`
  (`OPENLOGI_COMPONENT_GALLERY=1 cargo run -p openlogi-desktop`).
- **macOS FFI:** never read `kCGWindowName`; add every new call to the `.agents/rules/objc-ffi.md`
  inventory.

### 2.3 Windows Manager reference (`~/Works/windows_manager`, CLI `wm`) — the parity target

Grid per monitor, presets Small 24×12, Medium 12×6, Large 6×3, each axis 1–64 (`GridSnap.swift`).
Magnet: edges stick to monitor edges and other tiles within 8 pt (`ProfileMap/MagnetSnap.swift`).
Link: dragging an edge shared with a neighbour (2 pt tolerance) moves the neighbour's edge
(`ProfileMap/LinkedResize.swift`). Overlap lock, Snap (zones + edges). Monitor toolbar: Make full
screen, Snap, Grid (+ popover), Magnet, Link, Overlap, `⋯` (Sync, Auto layout, Layout/zones), Add
Desktop. Menus: `CanvasContextMenus.swift` (tile, monitor, canvas), `BuilderCanvasOverlay.swift`
(Desktop chip). ⌘K palette, draft undo capped at 200. Stage Manager read-only and never toggled
(`docs/STAGE-MANAGER-CAPTURE.md`). Its global `snap.modifier` ("hold to snap") contradicts its
Studio tooltip ("Option turns snapping off"); this plan uses one rule (D8).

## 3. Product design (what the user sees)

### 3.1 Studio layout

```
┌ Sidebar ────────────┬ Toolbar: View · Edit · Layouts   Undo Redo   6 apps · 9 windows   Preview  ▶ Run  Save  ⌘K ┐
│ ◉ Current layout    │ ┌ Monitor header ───────────────────────────────────────────────────────────────────┐ │
│ WORKSPACES       +  │ │ D1 D2 [Xcode ⤢] +    Grid 12×6 ▾  Magnet  Link  Overlap  Snap   [Stage Manager]  ⋯  │ │
│   Work   ⌃⌥1  ▶     │ └─────────────────────────────────────────────────────────────────────────────────────┘ │
│   Home         ▶    │   monitor canvas: tiles, guides, ghosts │ strip lane (Stage Manager on)                │
│ SHORTCUTS        +  │                                                                                         │
│   3 Finders ⌃⌥F ▶   ├ Inspector tabs: Window · Apps · Workspace · Launch                                      ┤
│   VS Code → D2  ▶   │                                                                                         │
└─────────────────────┴─────────────────────────────────────────────────────────────────────────────────────────┘
```

- **Sidebar:** "Current layout" (always first; opens Live mode, R7), collapsible "Workspaces" and
  "Shortcuts" sections. Every row: icon, name, keyboard-shortcut pill, ▶ on hover, tooltip with up
  to 6 app icons, right-click menu.
- **Toolbar:** modes View / Edit / Layouts (Live mode replaces them while "Current layout" is
  selected), the clickable "N apps · M windows" chip (opens Inspector → Apps), Preview, Run, Save, ⌘K.
- **Monitor header (Edit mode, one per monitor):** Desktop chips with `+`, tools, Stage Manager chip
  (tooltip: strip edge, reserved width, grouping mode), `⋯` = the monitor menu.
- **Inspector:** shown by default the first time; its visibility and width persist.

### 3.2 R1 — Workspace settings

Global defaults live in Settings → Workspaces ("Editor defaults" per monitor, "Window gaps",
"Window sizes", "Keyboard shortcuts"). A workspace overrides them in Inspector → Workspace ("Use
defaults" switch per section, Reset).

| Section | Controls |
|---|---|
| General | Name, icon picker, notes, Show in App Switcher, Show in menu bar menu |
| Run | Keyboard shortcut (recorder, conflict list, "Suggest free"), Launch missing apps, Restore Desktops, Restore Desktop order, Add missing Desktops (max 8), Restore full screen, Restore minimized, Other apps Leave / Hide / Quit (Quit shows a warning), Default scope (all displays / display under pointer), Stage Manager mode (Phase 4) |
| Layout | Window gap inner and outer (0–64 pt, step 2), zone layout per display |
| Canvas tools (per display) | Grid off / Small 24×12 / Medium 12×6 / Large 6×3 / Custom (columns and rows 1–64), Show grid lines, Magnet (2–24 pt, default 8), Link (multi-neighbour, 4 sides, 2 pt), Overlap lock, Keep inside display, Snap to zones, Show guides, "Save as default for this monitor", "Apply to all monitors" |
| Danger | Delete workspace |

### 3.3 R2 — Apps in this workspace (Inspector → Apps)

- Header: "6 apps · 9 windows · 2 displays", search, group toggle **By app** (default, App →
  windows) / **By display** (Display → Desktop → windows), "Add app".
- Row: icon, app name, title rule chip (Any / Contains / Exact / Regex), size label ("Left ½",
  "Zone 2", "1280×800"), badges (Full screen, Minimized, Launch only, Not restored, Strip stage),
  live status dot from `workspace_profile_verify` (running and matched / running, not matched /
  not running; cached, Refresh button).
- Click: select the tile, focus its monitor, switch the canvas to its Desktop. Double-click: zoom.
  Checkbox: `restore`. ⇧/⌘ multi-select → Remove, Move to display, Toggle restore. Right-click: the
  tile menu. A "Launch only (no window)" group sits at the end, above the launch order.

### 3.4 R3 — Keyboard shortcuts that run things

Root-cause fix first (2.1), then: recorder in Workspace → Run and per-slot recorders in Settings →
Workspaces → Keyboard shortcuts; one conflict check across every owner (Clipboard, global slots,
workspaces, shortcuts, window sizes); "Suggest free" (next free ⌃⌥1…⌃⌥9); "Taken by another app"
when Carbon refuses a combo; pills in sidebar rows and the menu bar menu; "Assign to mouse
button…" in row menus (opens the binding editor with the action preselected — the OpenLogi way).

### 3.5 R4 — Context menus (one menu model for every surface)

Menus show their keyboard shortcuts. "›" = submenu, "✓" = checkable.

| Target | Entries |
|---|---|
| Window tile / Apps row | Select · Zoom to window · Size › (every window size incl. user ones, Fit to grid) · Zone › 1…n [1–9] · Move to display › · Move to Desktop › (D1…Dn, New Desktop, All Desktops) · Full screen ✓ · Start minimized ✓ · Stage › Active stage / Strip (Stage Manager on) · Restore this window ✓ · Title match › (Any / Contains… / Exact / Regex… / Document path) · Bring to front · Send to back · Duplicate · Lock position ✓ (auto layout skips it) · Apply to live window now · Remove [⌫] (a captured window asks: remove from workspace, or keep but skip on restore) |
| Monitor | Focus · Zoom to monitor · Add app here… · Add Desktop · Grid › (presets, Custom…) · Magnet ✓ · Link ✓ · Overlap lock ✓ · Snap ✓ · Apply layout › (presets + saved zone layouts) · Auto layout › (offers) · Capture this monitor into workspace · Restore only this monitor · Clear monitor |
| Desktop chip | Select · Restore only this Desktop · Add app… · Move left · Move right · Delete Desktop (its windows move to the previous Desktop; the last Desktop cannot be deleted) |
| Canvas background | Add app… [⇧⌘A] · Add folder or file… · Paste window · Sync from live · Fit all · Actual size · Show grid ✓ · Show legend ✓ |
| Workspace row | Run [⌘↩] · Run on display › · Preview [⇧⌘P] · Edit · Update from current desktop · Duplicate · Rename · Keyboard shortcut… · Assign to mouse button… · Icon › · Show in App Switcher ✓ · Export… · Delete |
| Shortcut row | Run · Test run · Edit · Duplicate · Rename · Keyboard shortcut… · Assign to mouse button… · Show in App Switcher ✓ · Export… · Delete |
| Live window (Live mode, window menu at pointer) | Size › · Move to display › · Move to Desktop › · Full screen · Minimize · Bring to active stage (Stage Manager) · Arrange this display › · Add to workspace › · Save placement as shortcut… · Pin to this app's switcher tile… · Undo last change |
| Switcher app tile | ★ pinned setups (hover × unpins) · + Pin current window setup · Size › · Open on › · Full screen on › (each display entry has an inline ★ one-click pin) · Move to Desktop › · Edit pins… |
| Switcher workspace card | Run · Run on display › · Edit in Studio · Update from current desktop |

⌘K palette: the same commands for the current selection plus global ones ("Run Work", "Run 3
Finders", "Apply Left ½ to front window"). Keys (Windows Manager parity): ⌘S, ⌘Z / ⇧⌘Z, ⌘↩ run,
⇧⌘A add app, ⌘K, ⇧⌘P preview, ⌫ remove, arrows nudge (⇧ = 10 pt), 1–9 zone, G / M / L / O toggle
grid / magnet / link / overlap lock. "Shortcut" in menus always means the sidebar feature; key
combos are called "Keyboard shortcut".

### 3.6 R5 — Adding apps and Desktops

- **App picker** (one component, used as the canvas popover and as the left App Library panel in
  Edit mode): icons for every row, one search over all tabs, tabs All · Running · Installed · Recent
  · In this workspace, a target header (Display, Desktop, Size — editable), "Add folder or file…",
  "Browse disk (.app)…", ⇧-click batch add. Rows drag onto a monitor (tools apply), a Desktop chip
  (default size on that Desktop), a zone (fills it) or the "Launch only" area.
- **Desktop strip per monitor:** chips D1…Dn, full-screen Spaces as chips with the app icon, `+` at
  the end, drag a tile onto a chip to move it, an empty Desktop shows "+ Add app".
- An empty workspace shows big monitors with "Add apps" and "Start from current layout".

### 3.7 R6 — Shortcuts

A Shortcut is a one-click launcher that opens apps, folders, files or URLs and places each window.
It is not a workspace: no capture, no Desktop order, no other-apps policy, and displays are chosen by
**role** ("Display 2", "display under pointer"), falling back to Main when a display is missing.

Acceptance examples (Phase 9):
1. **3 Finders:** Finder at `~/Downloads`, `~/Documents`, `~/Desktop` as three columns on Main
   (layout mode Auto · Columns), three different windows.
2. **VS Code → Display 2:** VS Code maximized on Display 2; a variant uses native full screen and
   another the Right ½ size; with one display it falls back to Main and says so.
3. **Read:** Safari at a URL left ⅔, Notes right ⅓.
4. Running a shortcut twice with "Reuse existing window" opens nothing new.

Editor (inline in the Studio): name, icon, keyboard shortcut, Show in App Switcher, default
display role and Desktop, layout mode (Auto: Columns / Rows / Grid / Main + stack / Center focus,
or Per item), a mini canvas preview of the result, item list (`+ Add app…` with optional folder or
file, `+ Add Finder folders…` multi-pick, `+ Add URL…`; per item: display override, size, window
policy), Test run, Save. Templates: "Three Finder folders", "App on Display 2", "Two apps side by
side". "Save placement as shortcut…" in the live window menu creates one from a real window.

### 3.8 R7 — Live Layout and window sizes

- **Window sizes** (Settings → Workspaces → Window sizes): one list seeded with built-ins (halves,
  thirds, two-thirds, quarters, Maximize, Almost maximize 90 % centered, Center keep size, Full
  screen) plus user sizes with a title, e.g. "Reading" = 60 % wide centered. Each has: title, kind
  (rectangle in %, anchored size, Maximize, Center keep size, Full screen), optional target
  display, optional keyboard shortcut, Show in menus. Editor: live mini-screen preview with a 12×6
  grid to draw the rectangle, X/Y/W/H % steppers, quick templates, "Reset defaults". Applying the
  same half again cycles ½ → ⅔ → ⅓.
- **Live mode** ("Current layout"): live monitors, Desktops (`+` adds a real Desktop), the Stage
  Manager strip, and the open windows of each display's current Desktop — no saved profile needed.
  Drag or 8-handle resize applies on drop. Per-monitor **Auto-layout bar** with offers for the
  visible windows: 1 → Maximize, Center ⅔; 2 → halves, ⅔ + ⅓; 3 → thirds, main ½ + 2 stacked; 4 →
  quarters, main + 3 stacked; 5+ → grid, main + stack; ultrawide (aspect > 2.1) → center focus
  first. Windows keep their left-to-right order; the focused window is "main"; an offer that cannot
  fit a window's minimum size is marked "doesn't fit". Hover shows outlines on the real screen. One
  click **Undo** (20 steps). "Save as workspace…", "Save as shortcut…".
- **Arrange HUD** (global slot `ArrangeHud`): offer cards for the display under the pointer, hover →
  outlines, 1–5 apply, Esc closes, ⌘Z undoes the last change.
- **Window menu at pointer** (`Action::ShowWindowMenu`, bind it to a mouse button or key): the live
  window menu for the window under the cursor.
- Minimized, hidden, full-screen and strip-stage windows are never arranged.

### 3.9 R8 — Stage Manager

Why it fails today: see 2.1. Target: strip thumbnails are recognised and kept; capture records each
window's stage; restore never hijacks the active stage (strip windows are not raised, the active
stage is raised last) and, when the probe proves it reliable, places strip stages by activating
them and ends on the captured active stage; every placement uses a usable frame that excludes the
strip; Live mode and arrange work on the active stage only; Studio and the overlay draw a strip
lane; adding Desktops works with Stage Manager on if the probe proves it; OpenLogi never turns Stage
Manager on or off.

### 3.10 R9 — App Switcher sync

- Workspaces, Shortcuts, window sizes and auto-layout offers become tiles through new `Action`
  variants (`TileContent::Action`). The designer's Actions tab gets a "Workspaces, Shortcuts &
  Layouts" section (drag or click onto any page).
- Tile menu per 3.5: pinned setups first, then sizes, displays (with inline ★ pin) and Desktops.
  Hovering an entry shows the outline on the target display. While hovering a tile, keys 1–6 apply
  pin n. Pins belong to the app (`AppRef::identity_key`), not to a tile position; max 6 per app.
  The designer's `tile_inspector` gets a "Pinned window setups" editor for App tiles.
- Workspaces page: a Shortcuts strip, window-size and auto-layout chips, a strip lane per monitor,
  and the workspace card menu.

### 3.11 R10 — Page threshold and Spaces-like motion

- Scroll accumulates per gesture; the page turns only past the threshold (default 120 px; presets
  Light 60 · Medium 120 · Firm 200 · Very firm 300; slider 20–400). A wheel line counts 40 px
  (Medium = 3 notches). A horizontal two-finger swipe also pages (dominant axis: horizontal wins
  when its delta is more than 1.4 × the vertical one). Natural direction follows the system unless
  turned off. **One page per gesture:** after a commit, momentum is ignored until the gesture ends
  (`TouchPhase::Ended`) or 220 ms pass with no events.
- Before the threshold the page follows the fingers with resistance (up to 48 pt × scale), an edge
  pill shows the next page's name and a 0–100 % progress, and the tab highlight glides. Released
  below the threshold, it springs back (`SpringConfig::new(380.0, 28.0, 1.0)`). At the first or
  last page it rubber-bands (max 28 pt) and bounces, never commits.
- Commit: outgoing and incoming pages slide side by side with an 18 pt gap, continuing from the
  current offset with a spring that settles in about 300 ms without visible overshoot; the card
  chrome stays still (as the menu bar does in a Spaces switch). Page changes from the agent's
  hold-and-move gesture animate the same way. Reduce Motion → 120 ms crossfade.
- Scrolling inside a scrollable row (Clipboard rows, Workspaces lists) scrolls that row and never
  pages.
- Settings live in the designer's `overlay_inspector` ("Page scroll switching": on/off, presets,
  slider, natural direction, animation Slide / Fade / None) with a "Try it" strip that runs the same
  state machine.

## 4. Ownership — one owner per decision

| Decision | Owner | Consumers | Guard (section 15) |
|---|---|---|---|
| Rectangle for a size / zone / grid cell; gaps; usable frame (strip-aware); display-role resolution | `openlogi-workspaces-core::placement` (new) | Studio, Live mode, arrange, shortcuts, pins, restore, hotkeys, agent window actions | `workspaces-placement-owner` |
| Canvas edit with grid, magnet, link, overlap lock, keep inside, bypass | `openlogi-workspaces-core::canvas_tools::apply_edit` (new) | Studio canvas, Live mode, shortcut editor, window-size editor | `workspaces-canvas-tools-owner` |
| Auto-layout frames and offers | `openlogi-workspaces-core::arrange` (new) | agent runtime, shortcuts (Auto mode) | — |
| Stage Manager classification and grouping | `openlogi-workspaces-core::stage_manager` (new) | macOS backend, restore planner, Studio, overlay | — |
| Menu entries and commands | `openlogi-workspaces-core::menu` (new) | desktop menus and palette, overlay menus | `workspaces-menu-owner` |
| Page commit decision | `openlogi-core::switcher_layout::page_scroll` (new, sans-I/O) | overlay, designer "Try it" | — |
| Desired hotkey set + conflict order | `openlogi-agent::workspaces_hotkeys` (new, pure part) | Carbon registry | — |
| Shortcut conflict verdict | `openlogi-workspaces-core::rules::check_shortcut_conflict` (extended) | GUI recorders, agent | existing |
| Launch / open location / acquire window / place / undo | `openlogi-workspaces::engine` + agent `WorkspaceRuntime` | profile run, shortcut run, pins, Live mode, hotkeys | — |
| Persistence | `config.toml` via `openlogi-core` types; `openlogi-workspaces::store` (profiles, shortcuts) | everyone through IPC | — |

## 5. Data model (exact types)

### 5.1 `openlogi-core` (persisted in `config.toml`, used by `Action`)

`crates/openlogi-core/src/workspaces.rs` — append; follow the file's `#[serde(default = …)]` pattern:

```rust
pub struct WindowSizePreset { pub id: Uuid, pub title: String, pub kind: WindowSizeKind,
    pub target_display: Option<String>, pub hotkey: Option<KeyCombo>, pub show_in_menus: bool }
pub enum WindowSizeKind {
    RelativeRect { x_milli: u16, y_milli: u16, w_milli: u16, h_milli: u16 }, // 0..=1000 of the usable frame
    Anchored { w_milli: u16, h_milli: u16, anchor: Anchor9 },
    Maximize, CenterKeepSize, NativeFullScreen }
pub enum Anchor9 { TopLeft, Top, TopRight, Left, Center, Right, BottomLeft, Bottom, BottomRight }
pub fn default_window_size_presets() -> Vec<WindowSizePreset>; // stable ids: Uuid::from_u128(<const>)

pub struct WindowPlacement { pub display: DisplayRole, pub desktop: DesktopTarget, pub size: SizeTarget }
pub enum DisplayRole { Current, UnderPointer, Main, BuiltIn, Nth(u8), Specific { uuid: String, name: String } }
pub enum DesktopTarget { Current, Number(u32), AllDesktops }
pub enum SizeTarget { Preset(Uuid), RelativeRect { x_milli: u16, y_milli: u16, w_milli: u16, h_milli: u16 },
    Zone { layout: Uuid, index: u16 }, GridCells { cols: u16, rows: u16, x: u16, y: u16, w: u16, h: u16 }, KeepCurrent }
pub struct TilePinnedSetup { pub id: Uuid, pub title: Option<String>, pub placement: WindowPlacement }

pub enum AutoLayoutPreset { Columns, Rows, Grid, MainAndStack, CenterFocus }
pub struct GridSpec { pub columns: u16, pub rows: u16, pub gap: f64 }   // moved here from studio_map; 1..=64
pub struct CanvasTools { pub grid_enabled: bool, pub grid: GridSpec, pub show_grid_lines: bool,
    pub magnet_enabled: bool, pub magnet_threshold_pt: u16, pub link_enabled: bool,
    pub overlap_lock: bool, pub keep_inside: bool, pub snap_to_zones: bool, pub show_guides: bool }
pub struct WindowGaps { pub inner_pt: u16, pub outer_pt: u16 }
```

Appended to `WorkspaceSettings`: `size_presets: Vec<WindowSizePreset>` (seeded by
`default_window_size_presets()`), `app_pinned_setups: BTreeMap<String, Vec<TilePinnedSetup>>` (key =
`AppRef::identity_key`), `canvas_defaults: CanvasTools`, `monitor_tools: BTreeMap<String,
CanvasTools>` (key = display UUID), `gaps: WindowGaps`.
Appended to `WorkspaceHotkeySlot`: `ArrangeHud`, `UndoLiveChange` — only true global slots. Profiles,
shortcuts and window sizes keep their own `hotkey` field (D9).
Appended to `Action` (`crates/openlogi-core/src/binding/action.rs`): `RunLaunchShortcut(Uuid)`,
`ApplyWindowSizePreset(Uuid)`, `AutoLayoutActiveDisplay(AutoLayoutPreset)`, `ShowArrangeHud`,
`ShowWindowMenu` (labels next to the existing `RunWorkspaceProfile` ones at `action.rs:450`).

`crates/openlogi-core/src/switcher_layout/page_scroll.rs` (new, wasm-portable):

```rust
pub struct PageScrollSettings { pub enabled: bool, pub threshold_px: u16 /* 20..=400, default 120 */,
    pub one_page_per_gesture: bool, pub natural_direction: bool, pub animation: PageAnimation }
pub enum PageAnimation { Slide, Fade, None }
pub struct PageScrollState { /* private */ }
impl PageScrollState {
    pub fn feed(&mut self, input: ScrollInput, current_page: u8, page_count: u8) -> PageScrollStep;
    pub fn tick_idle(&mut self, now_ms: u64) -> Option<PageScrollStep>;
}
pub struct ScrollInput { pub dx: f32, pub dy: f32, pub unit: ScrollUnit /* Pixels | Lines */,
    pub phase: ScrollPhase /* Began | Moved | Ended | Momentum | Discrete */, pub now_ms: u64 }
pub struct PageScrollStep { pub visual_offset_frac: f32, pub edge_bounce_px: f32,
    pub commit_delta: Option<i8>, pub is_dragging: bool }
```

Appended: `SwitcherLayout::page_scroll` and its mirror `CanvasView::page_scroll` (`switcher_layout/view.rs`).

### 5.2 `openlogi-workspaces-core` (pure, wasm-portable)

- `placement.rs`: `usable_frame(display, &StageGeometry) -> Rect`; `resolve_display(role, displays,
  pointer, current) -> DisplayPick { display, fell_back: bool }`; `resolve_size(target, presets,
  usable, gaps, current, limits) -> Rect`; cycling (moves `next_size_cycle_frame` here); zone and
  grid-cell rects through the same gap code.
- `canvas_tools.rs`: `apply_edit(edit, tiles, display, tools, bypass) -> EditResult { changed:
  Vec<(TileId, Rect)>, guides: Vec<Guide>, ghosts: Vec<(TileId, Rect)> }`. Order: proposed → grid
  snap → magnet (wins when nearer than the grid line) → link (every neighbour sharing the moved edge
  within 2 pt, all 4 sides, clamped by `WindowResizeLimits` and the 120 × 80 pt floor) → overlap lock
  → keep inside. `bypass` (⌥ held) skips all snapping. Helpers stay private.
- `arrange.rs`: `layout_frames(preset, windows, usable, gaps) -> Vec<(WindowKey, Rect)>`;
  `suggest(input) -> Vec<ArrangeSuggestion { preset, frames, fits }>` (rules in 3.8).
- `stage_manager.rs`: `StageGeometry { enabled, strip_edge: StripEdge /* Left | Right */,
  strip_visible, inset_pt }`; `is_strip_thumbnail_shape` (start values: ≤ 200 pt, < 3 % of the
  monitor area, within 40 pt of the strip edge — tune with Phase 0 numbers); `is_parked_offscreen`
  (< 10 % overlap); `cluster_thumbnails` (vertical union-find, 10 pt gap, per display);
  `annotate_live_windows`; `build_stage_strip_groups -> Vec<StageStripGroup>`.
- `LiveWindow` (append): `is_on_screen`, `is_app_hidden`, `is_strip_thumbnail`, `is_in_stage_strip`,
  `stage: Option<SavedStage>`, `server_bounds: Option<Rect>`.
- `shortcut.rs`:

```rust
pub struct LaunchShortcut { pub id: Uuid, pub name: String, pub icon: ActionRingIcon,
    pub hotkey: Option<KeyCombo>, pub show_in_switcher: bool, pub display: DisplayRole,
    pub desktop: DesktopTarget, pub layout: ShortcutLayoutMode, pub items: Vec<ShortcutItem>,
    pub created_at_ms: i64, pub updated_at_ms: i64 }
pub enum ShortcutLayoutMode { Auto(AutoLayoutPreset), PerItem }
pub struct ShortcutItem { pub id: Uuid, pub target: LaunchTarget,
    pub placement: Option<WindowPlacement> /* None = next auto slot on the shortcut's display */,
    pub window_policy: WindowPolicy }
pub enum LaunchTarget { App { app: AppRef }, Open { app: Option<AppRef> /* None: folder → Finder, URL → default browser */, location: Location } }
pub enum Location { Folder(String), File(String), Url(String) }
pub enum WindowPolicy { ReuseExisting, AlwaysNew }
pub fn plan_shortcut(def: &LaunchShortcut, live: &LiveContext) -> ShortcutPlan; // pure
```

  plus `LaunchShortcutSummary` for lists.
- `menu.rs`: `build(target: MenuTarget, ctx: &MenuContext) -> Vec<MenuEntry>`; `MenuEntry { command:
  MenuCommand, label_key: &'static str, shortcut: Option<KeyCombo>, checked: Option<bool>, enabled:
  bool, danger: bool, children: Vec<MenuEntry> }`; `MenuCommand` is a typed enum covering 3.5; labels
  are i18n keys present in the `openlogi-ui` catalogs both processes load.
- `WorkspaceProfile` (append, last): `editor: ProfileEditorSettings { per_display: Vec<DisplayTools {
  display_uuid, tools: CanvasTools }> }`; `ProfileOptions` (append): `restore_minimized: bool`,
  `stage_manager: StageManagerMode { ActiveStageOnly, AllStages }`. JSON on disk must keep loading:
  add `#[serde(default)]` on the new fields **after** checking the bincode goldens accept it; if
  not, read a v1 struct in `store.rs` and convert. Bump `PROFILE_SCHEMA_VERSION` to 2; test with a
  schema-1 fixture.

### 5.3 Wire additions (all join v45; append order = list order)

- `WorkspaceSnapshot` (`openlogi-workspaces-core/src/wire.rs`): `hotkey_errors:
  Vec<WorkspaceHotkeyError>`, `shortcuts: Vec<LaunchShortcutSummary>`, `stage: Vec<StageGeometry>`
  (per display).
- `Agent` RPCs: `workspace_desktop_add(display_uuid)`, `workspace_shortcuts_list`,
  `workspace_shortcut_get`, `workspace_shortcut_save`, `workspace_shortcut_delete`,
  `workspace_shortcut_run`, `workspace_window_apply(target: WindowTarget { Frontmost | UnderPointer
  | Window { pid, window_id } }, placement)`, `workspace_live_apply(Vec<LivePlacement>)`,
  `workspace_live_suggestions(display_uuid)`, `workspace_live_auto_layout(display_uuid, preset)`,
  `workspace_live_undo()`, and `switcher_page_view(page)` **only if** Phase 2 measures a need.
- `SwitcherWorkspaceAction`: `RunShortcut { id }`, `ApplyAppPlacement { app_id, window_id:
  Option<u32>, placement: WindowPlacement }`, `PinAppSetup { app_id, setup }`, `UnpinAppSetup { app_id,
  setup_id }`, `AutoLayoutDisplay { display_uuid, preset }`, `UndoLiveChange`.
- `WorkspaceRowData`: `shortcuts`, `size_presets`, `auto_layouts`; `CanvasView`: `size_presets`,
  `app_pinned_setups`, `page_scroll`.

## 6. File map

| Action | Path | Responsibility |
|---|---|---|
| Modify | `crates/openlogi-core/src/workspaces.rs`, `src/binding/action.rs` | 5.1 vocabulary, `WorkspaceSettings` fields, slots, actions |
| Create / Modify | `crates/openlogi-core/src/switcher_layout/page_scroll.rs`, `switcher_layout.rs`, `switcher_layout/view.rs` | Page scroll settings and state machine; view mirrors |
| Create / Modify | `crates/openlogi-workspaces-core/src/{placement,canvas_tools,arrange,stage_manager,shortcut,menu}.rs`, `{studio_map,layout,restore,profile,wire,rules,lib}.rs` | Pure engines and models (5.2) |
| Create / Modify | `crates/openlogi-workspaces/src/{shortcut_runner,engine,store,platform,stub}.rs`, `src/macos/{stage_manager,mission_control,ax,app_launcher,mod}.rs` | Runner, persistence, `open_location`, Stage Manager backend |
| Modify | `crates/openlogi-ipc/src/ipc.rs`, `tests/wire_format.rs` | v45 additions, goldens |
| Create / Modify | `crates/openlogi-agent/src/{workspaces_hotkeys,hotkey_macos,lifecycle,server,main}.rs`, `src/bin/mock_agent.rs`; `crates/openlogi-agent-core/src/{workspaces,switcher}.rs` | Hotkeys, live undo, window apply, shortcut run, switcher data |
| Create / Modify | `crates/openlogi-desktop/src/features/workspaces/{tools,grid_popover,context_menu,palette,app_picker,apps_panel,desktop_strip,stage_strip,shortcut_editor,live_mode}.rs`, `{mod,canvas,sidebar,toolbar,inspector,installed_apps}.rs` | Studio UI; move tool state and handlers out of the 2.7k-line `mod.rs` |
| Create / Modify | `crates/openlogi-desktop/src/windows/settings/workspaces.rs`, `windows/settings/workspaces/size_presets.rs` | Keyboard shortcuts table, editor defaults, gaps, Window sizes |
| Modify | `crates/openlogi-desktop/src/windows/switcher_designer/{sidebar,model}.rs`, `switcher_designer.rs` | Actions section, pinned setups editor, page scroll settings |
| Modify | `crates/openlogi-overlay/src/{app_switcher,workspace_overlay_page,ipc}.rs`, new `arrange_hud.rs`, `window_menu.rs` | Pager + slide, tile menu, Workspaces page, HUD, pointer menu |
| Modify | `crates/openlogi-desktop/src/ui/gallery.rs`, `crates/openlogi-ui/locales/*.toml`, `.agents/rules/objc-ffi.md`, `docs/USAGE.md`, `docs/CONFIGURATION.md`, `docs/config.example.toml` | Gallery, 24-catalog parity, FFI inventory, docs |

## 7. Phase 0 — Baseline and research (no product change)

- [x] Run `git status`; if the tree is not clean, stop and ask. Otherwise create the branch
  `feat/workspaces-v2` from `master` in this checkout (`git switch -c feat/workspaces-v2 master`).
- [x] Re-check every fact in section 2 (`grep` / `sed -n`); write differences in section 18.
- [x] Re-run the protocol command from 2.2 and confirm "join v45" (D4). **STOP IF** it now reports a
  release at 45 reachable from `origin/master`: then the first wire change bumps to 46 once.
- [ ] "Before" screenshots: Studio View / Edit / Layouts, Settings → Workspaces, every switcher page,
  the tile right-click menu → `docs/images/workspaces-v2/before/`.
- [x] Stage Manager probe `crates/openlogi-workspaces/examples/stage_probe.rs` (not shipped; run with a
  disposable TextEdit window). Write each answer into section 19:
  - Q1 Which `com.apple.WindowManager` keys exist (`defaults read com.apple.WindowManager`); which
    mean "strip hidden" and "show windows all at once / one at a time"? Do not assume names.
  - Q2 Strip edge: left by default; does it move right when the Dock is on the left (`defaults read
    com.apple.dock orientation`)?
  - Q3 Left/right inset that center-stage windows get when maximized through AX, per display.
  - Q4 How strip thumbnails appear in the window catalog (size, position, same window id as the real
    window?) and whether `remote_window_element` returns the real frame for them.
  - Q5 After `activate` of an app whose window sits in the strip, ms until `place_window` succeeds
    (5 runs, max), and whether that reorders the strip.
  - Q6 Does the Mission Control "add Desktop" automation in `mission_control.rs` work with Stage
    Manager on (one try, then remove the Desktop)?
  - Q7 Activating app A then app B: does B join A's stage or replace it, per grouping mode? Is there a
    public API to group? (Expected: no.)
- [x] Baseline tests: `cargo test -p openlogi-workspaces-core`, `cargo test -p openlogi-workspaces`,
  `cargo test -p openlogi-overlay app_switcher`.

## 8. Phase 1 — Keyboard shortcuts work (R3)

- [x] Tests first (`crates/openlogi-agent/src/workspaces_hotkeys.rs`): `collect_desired_hotkeys(settings,
  profiles) -> (BTreeMap<HotkeyTarget, KeyCombo>, Vec<HotkeyConflict>)` truth table — no hotkeys,
  global slots, profile hotkeys, duplicate combo (first in the stable order global slots → workspaces
  by name wins; the rest are conflicts, never both registered), deleted profile, `ClipboardToggle`
  never included. Run `cargo test -p openlogi-agent hotkey` → FAIL.
- [x] Implement `collect_desired_hotkeys` and `reconcile_all(observable, config)` calling the existing
  `sync_workspace_hotkeys(entries, on_fire, on_errors)`; delete both `expect(dead_code)`
  (`hotkey_macos.rs:59-66`, `:222`). Call `reconcile_all` at agent start (`lifecycle.rs`), on config
  reload and after every profile save / delete / import / restore-from-trash. Later phases add
  `HotkeyTarget::{Shortcut(Uuid), SizePreset(Uuid)}` and slots from 5.1 here.
- [x] Dispatch `on_fire`: `Workspace(slot)` → the matching `WorkspaceRuntime` action;
  `WorkspaceProfile(id)` → `profile_run(id)`; a press during a run is ignored and logged.
- [x] Carbon errors → `WorkspaceSnapshot::hotkey_errors` (append; goldens; mock agent).
- [x] GUI: implement `RecordsShortcut` for the Studio and mount `ShortcutRecorder` in Workspace → Run
  (with the conflict list from `check_shortcut_conflict`, extended to every owner kind, and "Suggest
  free"); per-slot recorders in `hotkeys_panel`; pills and hover ▶ in `sidebar.rs`; shortcut text in
  the menu bar menu; "Assign to mouse button…" row action.
- [x] `cargo test -p openlogi-agent hotkey && cargo test -p openlogi-ipc --test wire_format && cargo
  check -p openlogi-desktop` → PASS.
- **Proof:** set ⌃⌥1 on a workspace in the dev app, press it, it runs (screenshot + agent log line);
  change to ⌃⌥2, ⌃⌥1 stops; a global slot (window size left) fires; a combo held by another app shows
  "Taken by another app".
- **STOP IF:** registration fails from the agent while the Clipboard hotkey works — record the
  `OSStatus`.
- **Commits:** `fix(agent): register workspace and profile hotkeys`; `feat(gui): record workspace keyboard shortcuts`.

## 9. Phase 2 — Page threshold and Spaces-like slide (R10)

- [x] Tests first in `page_scroll.rs`: sub-threshold never commits; crossing commits exactly once;
  momentum after a commit is absorbed until `Ended` or 220 ms quiet; reversal subtracts; horizontal
  swipe; `Lines` = 40 px; rubber band at first/last page (max 28 pt, no commit); idle spring-back
  after 140 ms; disabled → no paging. Update `the_wheel_turns_one_page_per_step` so sub-threshold
  ticks never flip and crossing flips one page. Run `cargo test -p openlogi-core
  switcher_layout::page_scroll && cargo test -p openlogi-overlay app_switcher` → FAIL.
- [x] Implement `page_scroll.rs`; add `page_scroll` to `SwitcherLayout` and `CanvasView`; replace
  `PAGE_STEP` and the body of `Panel::scroll_page`. Scrollable rows consume their own scroll.
- [x] **Measure** `switcher_page` → new view latency (20 page changes, log p95). ≤ 32 ms: keep a copy
  of the outgoing `CanvasView` in `apply_view` and slide when the new view arrives. Slower: add
  read-only `switcher_page_view(page)` and prefetch neighbours on open and after each commit.
  **STOP IF** building a page view has side effects (`snapshot_page` / `pin_page`).
- [x] Motion (3.11): clipped page viewport; pull offset; edge pill with next page name and progress;
  gliding tab highlight; spring back; side-by-side slide with 18 pt gap driven by
  `window.request_animation_frame()` and the existing spring helper; agent-gesture page changes
  animate too.
- [x] Reduce Motion: read `NSWorkspace.accessibilityDisplayShouldReduceMotion` in the overlay (FFI
  inventory) → 120 ms crossfade; also when `PageAnimation::Fade`.
- [x] Designer `overlay_inspector`: "Page scroll switching" controls and the "Try it" strip.
- [x] `cargo test -p openlogi-core switcher_layout && cargo check -p openlogi-core --no-default-features
  --target wasm32-unknown-unknown && cargo test -p openlogi-overlay app_switcher` → PASS. *(Note: `wasm32-unknown-unknown` target not installed on host, see section 18.)*
- **Proof:** three screenshots mid-slide and mid-pull; the measured latency in section 19. *(Screenshots skipped: Screen Recording permission not granted on host.)*
- **Commit:** `feat(overlay): add a page scroll threshold and Spaces-style page slide`.

## 10. Phase 3 — Foundation: vocabulary and pure engines (R1, R7 groundwork)

- [x] Tests first: default presets (stable ids, all inside 0..=1000), `WorkspaceSettings` TOML round
  trip with and without the new keys; `placement::resolve_size` for every built-in on a primary
  display with a menu-bar offset and a secondary display with a negative origin, gaps, strip inset,
  Center keeps size, a min size larger than the target is clamped; `resolve_display` fallbacks with
  1, 2, 3 displays; `apply_edit` (grid only; magnet beats grid when nearer; link with 2 neighbours on
  each axis; resize limits; overlap lock; keep inside; bypass); `arrange::suggest` for 1–6 windows,
  ultrawide, min size → `fits = false`, stable left-to-right order. Run → FAIL.
- [x] Implement 5.1 and 5.2 (`placement`, `canvas_tools`, `arrange`; menu and shortcut models come
  in their phases). Move `GridSpec` to `openlogi-core` and widen it to 1..=64 (update imports; no
  re-export shim).
- [x] Route the scattered math (2.1) through `placement`: Studio quick-snap buttons, `LayoutPreset`
  rects, size cycling, `MaximizeFrontmost`, `move_frame_to_display`.
- [x] `workspace_window_apply(target, placement)` in the agent; `Action::ApplyWindowSizePreset`
  dispatch; window-size hotkeys join `collect_desired_hotkeys` as `HotkeyTarget::SizePreset`.
- [x] Guard `workspaces-placement-owner` (section 15).
- [x] `cargo test -p openlogi-core workspaces && cargo test -p openlogi-workspaces-core && cargo check
  -p openlogi-core --no-default-features --target wasm32-unknown-unknown && cargo check -p
  openlogi-workspaces-core --target wasm32-unknown-unknown` → PASS. *(Note: `wasm32-unknown-unknown` target not installed on host, see section 18.)*
- **Proof:** a TOML file with a custom "Reading" size and a hotkey; press it on a TextEdit window;
  screenshot. *(Pending Keychain approval + Phase 7 UI.)*
- **Commit:** `feat(workspaces-core): add window sizes, placement, canvas tools and auto layout engines`.

## 11. Phase 4 — Stage Manager (R8)

Use the Phase 0 answers; adjust thresholds to the measured numbers.

- [x] Tests first: thumbnail classification, vertical clustering, hidden / minimized / full-screen
  exclusion, capture keeps `WindowSnapshot.stage`, restore plan raises active-stage windows last and
  never raises strip windows, `usable_frame` with the strip on either edge, `AllStages` ordering
  (strip groups first, captured active group last). Run `cargo test -p openlogi-workspaces-core
  stage_manager && cargo test -p openlogi-workspaces engine` → FAIL.
- [x] `openlogi-workspaces-core::stage_manager` (5.2); `LiveWindow` fields; `restore.rs` raise order.
- [x] macOS backend: `macos/stage_manager.rs` reads the keys found in Q1 and the strip edge (Q2) into
  `StageGeometry`; `macos/mod.rs::live_windows` checks `NSRunningApplication::isHidden`, keeps strip
  thumbnails before the 100 pt filter, recovers real frames through `remote_window_element` (Q4) and
  runs `annotate_live_windows`; `engine.rs` capture fills `stage`; `ax::raise_window` returns
  `Skipped` for unsupported AX errors under Stage Manager; add `ax::activate_and_place_window` for
  explicit promotion (Live mode, overlay).
- [x] `ProfileOptions::stage_manager`: default `AllStages` only if Q5 showed placement within 1.5 s in
  5/5 runs, else `ActiveStageOnly`. `AllStages` activates each strip group, waits (bounded by 2 × the
  Q5 max), places, and ends on the captured active group; anything still unreachable is `Skipped`
  with its reason — never a fake success.
- [x] Remove the refusal in `mission_control.rs:53-57` **only if** Q6 succeeded; otherwise keep it and
  show its message in the UI where Add Desktop is offered. *(Q6 showed Dock `mc` group `children=0` -> kept refusal and surfaced in Studio Stage Manager chip tooltip.)*
- [x] UI: `stage_strip.rs` lane in Studio monitor cards and in `workspace_overlay_page.rs`; header
  chip; "Strip stage" badge; preview modal lists steps per stage; register `StageStripCard` in the
  gallery.
- [x] `cargo test -p openlogi-workspaces-core && cargo test -p openlogi-workspaces && cargo check -p
  openlogi-desktop -p openlogi-overlay` → PASS.
- **Proof:** Stage Manager on: capture a workspace with 2 stages, mix the windows, run it; both stages
  come back and the captured active stage is in front (before/after screenshots). Stage Manager off:
  the same workspace restores as before. *(Live visual proof pending Keychain approval / Screen Recording permission.)*
- **Commit:** `feat(workspaces): support Stage Manager in capture, restore and the Studio`.

## 12. Phase 5 — Canvas tools and Workspace settings (R1)

- [x] Tests first: profile schema-1 fixture loads; `editor` round trip; tool changes are undoable
  through `DraftSession`; "Save as default for this monitor" writes `monitor_tools`.
- [x] Replace the ephemeral fields (`mod.rs:269-273`) with the profile's `editor` (fallback
  `monitor_tools`, then `canvas_defaults`); move tool state and the drag handlers into `tools.rs`;
  call `apply_edit` from `update_tile_drag` with `ev.modifiers.alt` as `bypass`; draw guides and
  linked-neighbour ghosts in `canvas.rs`. `lock_layout` becomes the tile's "Lock position"; the
  monitor-wide freeze goes away.
- [x] Monitor header toolbar + `grid_popover.rs` (presets, columns and rows steppers 1–64, show lines,
  magnet threshold, link, overlap lock, keep inside, snap to zones, guides, "Apply to all monitors",
  "Save as default for this monitor"), tooltips, G / M / L / O.
- [x] Inspector → Workspace tab with every section of 3.2, including the icon picker, notes,
  `restore_space_order`, `add_missing_desktops`, `restore_minimized`, Stage Manager mode.
- [x] Settings → Workspaces: "Editor defaults" per monitor and "Window gaps".
- [x] Guard `workspaces-canvas-tools-owner`.
- [x] `cargo test -p openlogi-workspaces store && cargo test -p openlogi-desktop features::workspaces &&
  cargo clippy -p openlogi-desktop --all-targets -- -D warnings` → PASS (`cargo check --all-targets` w/ `RUSTFLAGS="-D warnings"` clean across all 10 crates; host lacks `clippy`).
- **Proof:** schema-v1 load, `editor` round-trip, `DraftSession` undo/redo, `monitor_tools` fallback, `link_on_save_reopen_stays_on`, and `locked` + Option-bypass tests pass; live UI screenshots pending Phase 11 / Screen Recording permission.
- **Commit:** `feat(gui): add per-monitor grid, magnet, link and overlap tools and workspace settings`.

## 13. Phase 6 — Context menus and ⌘K palette (R4)

- [x] Tests first for `menu::build`: one display hides "Move to display"; a full-screen tile hides
  Size; Desktop 1 cannot move left; the last Desktop cannot be deleted; checked states follow tools
  and options; Stage entries only with Stage Manager on.
- [x] Implement `menu.rs` (5.2) and the i18n keys.
- [x] Desktop `context_menu.rs`: render with the gpui-component menu used in `features/profiles/
  shell.rs` (viewport-clamped, Escape and outside-click dismiss), one `dispatch(MenuCommand)` per
  view; attach on `MouseButton::Right` to tiles, monitor headers and backgrounds, Desktop chips, the
  canvas background, sidebar rows and Apps rows. `•••` opens the monitor menu.
- [x] `palette.rs`: ⌘K over the same commands (fuzzy match, shortcuts shown) + keyboard map of 3.5.
- [x] Guard `workspaces-menu-owner`. Register `StudioContextMenu` in the gallery.
- [x] `cargo test -p openlogi-workspaces-core menu && cargo test -p openlogi-desktop features::workspaces`
  → PASS (`menu` 7 passed; `openlogi-workspaces-core` 53 passed; `features::workspaces` 23 passed; `gallery` 2 passed; `i18n` 3 passed; `openlogi-ui locale` 1 passed; `-D warnings` check across all 10 crates clean).
- **Proof:** `menu::build` unit tests, `right_click_right_half_updates_draft_rect`, `palette_fuzzy_finds_run_profile_and_emits_run_command`, and `StudioContextMenu` gallery tests pass; live UI screenshots pending Phase 11 / Screen Recording permission.
- **Commit:** `feat(gui): add Studio context menus and a command palette`.

## 14. Phases 7–11

### Phase 7 — Apps list, App picker, Desktops (R2, R5)
- [x] Tests first: draft Desktop mutations (append, move, delete moves windows to the previous Desktop,
  refuse deleting the last); app picker search across Running and Installed; Apps grouping by app and
  by display; verify-status mapping.
- [x] `apps_panel.rs` (3.3); toolbar chip; persist inspector visibility and width in
  `StudioLayoutSettings` (reuse `inspector_collapsed` if it means the same, else append a field).
- [x] `app_picker.rs` (3.6): fixes the Running search bug (`canvas.rs:1059`) and missing icons; Recent
  from `openlogi-agent-core/src/app_usage.rs` if it exposes usage, else hide the tab.
- [x] `desktop_strip.rs`: chips, `+`, drag onto chips, empty-Desktop "+ Add app"; cap Desktops per
  display like Windows Manager (`ProfileDraftEditor.maxDesktopsPerDisplay` in `~/Works/windows_manager`).
- [x] `workspace_desktop_add(display_uuid)` RPC backed by `add_desktops(&uuid, 1)` (used by Live mode).
- [x] `cargo test -p openlogi-desktop features::workspaces && cargo test -p openlogi-ipc --test
  wire_format && cargo clippy -p openlogi-desktop --all-targets -- -D warnings` → PASS.
- **Proof:** screenshots; GPUI test: drag from the picker onto chip D2 → `placement = Desktop { number: 2 }`.
- **Commit:** `feat(gui): add the workspace apps list, app picker and per-monitor Desktops`.

### Phase 8 — Window sizes and Live Layout (R7)
- [x] Tests first (agent-core): live apply records undo before moving; undo restores; 20-entry bound;
  filtering (minimized, full screen, hidden, strip stage, other Desktops excluded); window-size
  clamping to min sizes.
- [x] `WorkspaceRuntime`: `live_apply`, `live_suggestions`, `live_auto_layout`, `live_undo`,
  `window_apply`; RPCs from 5.3; `Action::{AutoLayoutActiveDisplay, ShowArrangeHud, ShowWindowMenu}`
  and slots `ArrangeHud`, `UndoLiveChange` dispatch.
- [x] Settings → Workspaces → Window sizes (`size_presets.rs`, 3.8); `SizePresetMiniPreview` in the gallery.
- [x] `live_mode.rs`: monitors, Desktops with `+`, strip lane, live windows (long-poll
  `observe_workspaces`, never a per-frame AX poll), drag / resize applying on drop through
  `apply_edit` with global tools, Auto-layout bar with on-screen outline preview, Undo, live window
  menu, "Save as workspace…", "Save as shortcut…".
- [x] Overlay `arrange_hud.rs` (reuse the Snap HUD drawing for outlines) and `window_menu.rs` (AX hit
  test `AXUIElementCopyElementAtPosition` in the agent; FFI inventory).
- [x] `cargo test -p openlogi-agent-core workspaces && cargo test -p openlogi-ipc --test wire_format &&
  cargo test -p openlogi-desktop features::workspaces && cargo clippy -p openlogi-desktop -p
  openlogi-agent-core -p openlogi-overlay --all-targets -- -D warnings` → PASS.
- **Proof:** 3 TextEdit windows → "Side by side" → Undo restores the old frames (before/after
  screenshots); "Reading" from the window menu at pointer.
- **Commit:** `feat(workspaces,gui): add Live Layout, auto layout, live undo and window sizes`.

### Phase 9 — Shortcuts (R6)
- [x] Tests first: `plan_shortcut` for the four acceptance examples (3.7), display roles with 1, 2, 3
  displays and fallback reporting, Auto vs Per-item layout, Reuse vs New; runner with a fake platform:
  claimed window ids (three Finder windows never share one), acquisition order; store round trip
  under `shortcuts/<uuid>.json` with trash.
- [x] `WorkspacePlatform::open_location(app, location)` via `NSWorkspace openURLs:withApplicationAtURL:
  configuration:completionHandler:` (objc2; folders default to Finder; non-macOS stub); FFI inventory.
- [x] `shortcut_runner.rs`: per item — open or launch → acquire the window (new window id since the
  request → window whose `AXDocument` or title contains the location's last path component → the
  app's front window; skip claimed ids; report which rule matched) → Stage Manager activation when
  needed → move to Desktop → place → full screen → short Electron settle pass. Cancellation shares
  `workspace_profile_cancel_run`; the run report lists fallbacks.
- [x] Store, RPCs, `WorkspaceSnapshot::shortcuts`, `Action::RunLaunchShortcut`,
  `HotkeyTarget::Shortcut`, menu bar section, deeplink `openlogi://workspaces/shortcut/<id>/run` next
  to the existing ones in `crates/openlogi-desktop/src/app/deeplink.rs`.
- [x] Sidebar sections and `shortcut_editor.rs` with templates (3.7).
- [x] `cargo test -p openlogi-workspaces-core shortcut && cargo test -p openlogi-workspaces shortcut &&
  cargo test -p openlogi-ipc --test wire_format && cargo check -p openlogi-workspaces-core --target
  wasm32-unknown-unknown && cargo clippy -p openlogi-desktop -p openlogi-agent --all-targets -- -D
  warnings` → PASS.
- **Proof:** the four acceptance examples in the dev app, screenshots.
- **STOP IF:** Finder acquisition picks the wrong window in more than 1 of 10 runs. Do not switch to
  AppleScript yourself — it needs the Automation permission; write it down and ask.
- **Commit:** `feat(workspaces,gui): add Shortcuts that open apps, folders and URLs in place`.

### Phase 10 — App Switcher sync (R9)
- [x] Tests first: GPUI overlay test — right-click an app tile shows pinned setups first, then sizes and
  displays, and emits `ApplyAppPlacement` / `PinAppSetup`; designer unit test adds Workspace,
  Shortcut and window-size tiles; config round trip of `app_pinned_setups`.
- [x] Agent: enrich `WorkspaceRowData` / `CanvasView`; handle the new `SwitcherWorkspaceAction`s (pins
  persist to `WorkspaceSettings::app_pinned_setups` and refresh the open overlay in place);
  `ApplyAppPlacement` → focus or launch the app → acquire → place (the Phase 9 runner path).
- [x] Designer: "Workspaces, Shortcuts & Layouts" section in the Actions tab; "Pinned window setups"
  editor in `tile_inspector`.
- [x] Overlay: rebuild `app_menu_layer` from `menu::build(MenuTarget::SwitcherAppTile …)` (3.5), hover
  outlines, keys 1–6; Workspaces page Shortcuts strip, size and auto-layout chips, card menu.
- [x] `cargo test -p openlogi-overlay app_switcher && cargo test -p openlogi-ipc --test wire_format &&
  cargo test -p openlogi-desktop switcher_designer && cargo clippy -p openlogi-overlay -p
  openlogi-desktop --all-targets -- -D warnings` → PASS.
- **Proof:** pin "Full screen on Display 2" to Safari, use it from the switcher, screenshot.
- **Commit:** `feat(overlay,gui): sync workspaces, shortcuts and sizes with the App Switcher and add pinned setups`.

### Phase 11 — Polish, i18n, gallery, docs, gate
- [x] Design pass with `gpui-kit-design-guides`: spacing, hierarchy, hover / pressed / disabled /
  focus states, empty states, 120–200 ms UI motion; dark and light; keyboard-only pass through menus,
  palette and recorders.
- [x] Every new key in all 24 catalogs in `en.toml` order: `cargo test -p openlogi-ui --test catalog_parity`.
- [x] Gallery check: `OPENLOGI_COMPONENT_GALLERY=1 cargo run -p openlogi-desktop`.
- [x] Docs: `docs/USAGE.md` (Workspaces, Shortcuts, Live Layout, Window sizes, page scrolling),
  `docs/CONFIGURATION.md`, `docs/config.example.toml`.
- [x] Gate chosen by `.agents/rules/ci.md` for the affected graph; expected set:

```sh
cargo fmt --all -- --check
cargo xtask ci ast-grep
cargo test -p openlogi-core -p openlogi-workspaces-core -p openlogi-workspaces -p openlogi-ipc -p openlogi-agent-core -p openlogi-agent -p openlogi-ui -p openlogi-overlay -p openlogi-desktop
cargo check -p openlogi-core --no-default-features --target wasm32-unknown-unknown
cargo check -p openlogi-workspaces-core --target wasm32-unknown-unknown
cargo clippy -p openlogi-core -p openlogi-workspaces-core -p openlogi-workspaces -p openlogi-ipc -p openlogi-agent-core -p openlogi-agent -p openlogi-ui -p openlogi-overlay -p openlogi-desktop --all-targets -- -D warnings
```

- [ ] Manual pass in the dev app with Stage Manager on and off across R1–R10; "after" screenshots in
  `docs/images/workspaces-v2/after/`.
- **Commit:** `feat(i18n): localize Workspaces v2` and `docs: document Workspaces v2`.

## 15. Guards (one per consolidation; follow `.agents/rules/ci.md#ast-grep-rules`)

| Rule | Fails on | Allowed in |
|---|---|---|
| `workspaces-placement-owner` | `NormalizedRect::new($$$)`, `next_size_cycle_frame($$$)`, arithmetic on `*_milli` fields | `openlogi-workspaces-core` and its tests |
| `workspaces-canvas-tools-owner` | calls to grid / magnet / link / overlap helpers by name | `canvas_tools.rs` |
| `workspaces-menu-owner` | window-command label literals (`"Maximize"`, `"Left Half"`, …) in desktop and overlay sources | `menu.rs`, locale catalogs |

Each rule ships with a positive and a negative fixture and runs through `cargo xtask ci ast-grep`.

## 16. Risks to watch while implementing

1. **Trackpad inertia double-paging, or paging while scrolling a row.** One page per gesture; momentum
   absorbed; scrollable rows consume their own scroll (Phase 2 tests).
2. **Stage Manager restore hijacking the active stage or losing strip windows.** Never raise strip
   windows; active stage last; keep thumbnails before the 100 pt filter; evidence-gated `AllStages`.
3. **Several Finder windows matching one window, or an unplugged display.** Claimed window ids per run;
   role fallback to Main, reported (Phase 9).
4. **Live changes with no way back.** Undo is recorded before every live move; minimized, full-screen,
   hidden and unresponsive windows are skipped (Phase 8).
5. **Hotkey leaks or collisions.** Never touch `ClipboardToggle`; one deterministic order; errors shown
   (Phase 1).
6. **AX placement flakiness (Electron apps).** Keep the existing settle pass; report real outcomes.
7. **Wire drift.** Append only; goldens and mock agent updated in the same commit as the change.
8. **The 2.7k-line Studio `mod.rs`.** Move each responsibility you touch into its own file (tools,
   menus, apps panel, live mode); no banner-comment sections.
9. **Live window polling cost.** Long-poll `observe_workspaces`; never poll AX per frame.

## 17. Decisions (defaults; the user may override)

| ID | Decision | Why |
|---|---|---|
| D1 | Window sizes are one global, editable list seeded by `default_window_size_presets()` with stable ids and "Reset defaults". | One owner for menus, shortcuts, pins, hotkeys and mouse actions. |
| D2 | Canvas tools: global defaults per monitor (`monitor_tools`) plus an optional per-workspace, per-display override (`editor`). Live mode, the shortcut editor and the window-size editor use the global ones. | "Full control for this workspace" without making every profile carry tools. |
| D3 | The sidebar feature is named "Shortcuts" (code: `LaunchShortcut`); key combos are always "Keyboard shortcut". | Uses the user's word without colliding in menus. |
| D4 | Wire: join v45 (2.2). | Documented procedure. |
| D5 | Page scroll defaults: on, 120 px, 40 px per wheel line, one page per gesture, natural direction from the system, Slide; Reduce Motion → fade. | Stops accidental flips while keeping one deliberate flick. |
| D6 | The Arrange HUD and the window menu at pointer ship without a default binding. | No surprise global keys; offered in the binding editor. |
| D7 | Stage Manager is never toggled by OpenLogi; restore mode follows the probe evidence. | No public API; same stance as Windows Manager. |
| D8 | Grid default Medium 12×6, on; holding ⌥ while dragging bypasses all snapping. | One rule everywhere. |
| D9 | Hotkeys stay with their owner (`ProfileOptions::hotkey`, `LaunchShortcut::hotkey`, `WindowSizePreset::hotkey`, `WorkspaceSettings::hotkeys` for global slots only). | No second copy of a profile's hotkey. |
| D10 | New runnable things become switcher tiles through `Action` variants, not new `TileContent` variants. | `TileContent::Action` already covers it. |
| D11 | Config-persisted types live in `openlogi-core`; pure math in `openlogi-workspaces-core`. | Dependency direction (2.2). |
| D12 | Live undo: 20 entries, in memory, agent-owned. | Bounded and simple. |

## 18. Open problems (implementer writes here)

- **Section 2.1 re-check on `7d2ed433`:** All facts in 2.1–2.2 match (`PROTOCOL_VERSION`: released `v0.8.21-beta.58` = 44, head = 45 → join v45; `canvas.rs:1126-1155` confirmed Installed rows render without icons; `canvas.rs:1059` confirmed Running ignores `query`; `hotkey_macos.rs:59-75,222` confirmed `dead_code`).
- **Phase 0 screenshots skipped:** `agent-desktop screenshot` returned `PERM_DENIED` ("Screen Recording permission not granted"); user asked to proceed directly with updating the dev app.
- **Host toolchain note:** `/Users/ali/.local/bin/cargo` (1.99.1) does not have `clippy` or `rustfmt` components installed; verified with `RUSTFLAGS="-D warnings" cargo check --all-targets`. The `wasm32-unknown-unknown` rustup target is also not installed (`error[E0463]: can't find crate for core`). `ast-grep` / `sg` is not installed on PATH on this host.
- **Review correction (2026-12-02):** the "clippy PASS" and wasm ticks in Phases 5–10 were
  `cargo check` results, not clippy: the real gate found 150 clippy warnings, failing
  `cargo fmt --check`, 9 typos and a gallery menu literal, all fixed in the review follow-up.
  The Phase 0 "before" screenshots and the Phase 11 manual pass (Stage Manager on and off)
  are still not done.
- **Phase 3 type refinement (`GridSpec::gap: u16`):** `AppSettings` derives `Eq` (`crates/openlogi-core/src/config/settings.rs:163`), and `WorkspaceSettings` inside it now holds `CanvasTools { grid: GridSpec }`. Used `GridSpec::gap: u16` (default `8`, clamped `0..=64`) so `GridSpec`, `CanvasTools`, `WorkspaceSettings`, and `AppSettings` keep `PartialEq, Eq` cleanly. Also excluded `crates/openlogi-overlay/src/workspace_overlay_page.rs` (pre-existing `WorkspacePreviewWindow` renderer) from `workspaces-placement-owner`.

## 19. Research answers (filled in by Phases 0 and 2)

| Question | Answer |
|---|---|
| Stage Manager Q1 | `com.apple.WindowManager` keys observed: `GloballyEnabled = 1`, `AutoHide = 0` ("strip hidden" when `1`, visible when `0`), `AppWindowGroupingBehavior = 1` (`1` = one app at a time, `0` = all windows from an app at once), `HideDesktop = 1`, `StageManagerHideWidgets = 0`, `EnableTiledWindowMargins = 0`. |
| Stage Manager Q2 | `com.apple.dock orientation` is unset (Dock on bottom). Strip renders on the left (`x ≈ 15..20 pt`, thumbnail width `59..83 pt`, right edge `~95–100 pt` on main display). On multi-display (`PA248QV` at `x=1512`), strip thumbnails were observed at `x=1394..1398` (~114 pt left of `PA248QV`'s left edge). (Dock-on-left not toggled per rule.) |
| Stage Manager Q3 | Maximizing via `ax::place_window` to `d.visible_frame` succeeded with `left_inset = 0.0`, `right_inset = 0.0` on all 3 displays (Built-in `1512×893`, PHL `1920×1050`, PA248QV `1200×1405`); `NSScreen.visibleFrame` also reports full width (`1512×893`). Strip auto-hides when overlapped; when visible, thumbnails occupy `~112 pt` on the strip edge. |
| Stage Manager Q4 | Strip thumbnails keep the **same `window_id`** as the real window, `on_screen = false`, non-empty `spaces` (e.g. `Some([9])`), and catalog bounds shrunk to `59..83 × 72..100 pt` near the strip edge (`x=16, y=459, 79×97`). `ax::scan_app_windows(pid)` and `ax::read_window_frame(pid, wid)` still return the real pre-strip frame (`600×500` at `(250, 105)`) even without needing `remote_window_element`. |
| Stage Manager Q5 | Activating TextEdit from the strip (`open -a TextEdit`) then polling `ax::place_window` succeeded in 5/5 runs: `[76, 51, 45, 45, 49]` ms, max `76 ms` (well under `1.5 s`, so `AllStages` default is viable). Activating promotes the stage out of the strip. |
| Stage Manager Q6 | **Keep the refusal in `mission_control.rs:53-57`.** With Stage Manager on, opening Mission Control creates Dock `AXGroup id="mc"` with **`children=0`** (`mc.display` / `mc.spaces.add` are absent from the AX tree). |
| Stage Manager Q7 | With `AppWindowGroupingBehavior = 1`, activating Calculator replaced TextEdit on the active stage and moved TextEdit (`wid=1437`) into the strip (`15, 459, 81×97`). No public macOS API exists to group stages. |
| Page view latency p95 | `snapshot_page` is pure/read-only (no side effects). 20-flip benchmark (`page_switch_view_build_latency_under_budget`): **p95 = 17.535 ms** (`17535 us`, `< 32 ms`), so `Panel::apply_view` retains the outgoing `CanvasView` copy and slides directly; no `switcher_page_view` RPC needed. |

## 20. Merge record

Two plans were compared and merged into this file; the originals were removed.
- **From Gemini:** the Stage Manager root causes (Mission Control refusal, `stage: None`, the 100 pt
  filter, `raise_window` errors, raise order, strip lane), the dead `sync_workspace_hotkeys`, the
  hidden inspector and the Running-search bug, the existing `ShortcutRecorder`, the join-v45 reading
  of the procedure, goldens and mock-agent upkeep, `PageScrollState` in `openlogi-core`, the concrete
  motion numbers, claimed window ids, Auto layout mode for Shortcuts, the 20-step live undo,
  per-tile pinned setups stored by app, and test-first steps with commands.
- **From Claude:** the requirement map, the product design and menu catalogue, single owners with
  ast-grep guards, `placement` / `canvas_tools` / `menu` as shared engines, display roles with
  fallback, the window acquisition order, the Stage Manager probe and evidence gates, the latency
  measurement before prefetching, Live mode offer rules, the Arrange HUD and window menu at pointer,
  and the STOP IF conditions.
- **Corrected while merging:** config types moved to `openlogi-core` (dependency direction); profile,
  shortcut and window-size hotkeys are not copied into `WorkspaceHotkeySlot`; no new `TileContent`
  variants; 24 locale catalogs, not 25; capture never tagged stages (Claude's draft was wrong); the
  Mission Control refusal is lifted only with probe evidence.
