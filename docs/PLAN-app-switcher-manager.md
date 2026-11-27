# Plan: App Switcher → App Manager (live tiles, recipes, badges, pages)

Status: ready to implement. Written 2026-11-10 for an implementer model (Haiku).
Read this whole file before writing code. Do the phases **in order**, one phase per
commit series. Do not stop between phases to ask for confirmation; stop only when a
**STOP IF** condition happens, and then write what you found under "Open problems" at
the end of this file. After each phase, run that phase's **Proof** and rebuild and
restart the dev app yourself (section 12). Never tell the user to run a command.

This plan continues `docs/PLAN-app-switcher-designer.md`, which is done: the designer
window, rows, tiles and the click mode already exist on branch
`feat/app-switcher-designer`. Do not redo that work.

## 0. The idea

Today the overlay is a list of apps. We turn it into a small **launcher and dashboard**
the user opens from a mouse button. Every tile is one of three things:

| Kind | Meaning | Examples |
|---|---|---|
| **Launch** | Does something when chosen | app, shortcut, script, Apple Shortcut, folder, URL |
| **Live** | Shows something that changes | clock, CPU, storage, network, mouse battery |
| **Live + Launch** | Shows a state and acts on it | now playing (play/pause), keyboard layout (switch), script widget (run a second command), app with unread badge |

Everything in this plan is one of those three. Do not invent a fourth kind.

What the user gets, in order:

1. A better looking card: real icons on action tiles, a running dot, an open animation.
2. Templates (Cmd-Tab strip, Launcher, Dashboard) and a full-screen presentation.
3. **Recipes**: ready-made builders for "run in Terminal", "Apple Shortcut",
   "shortcut inside one app", "open URL". They produce ordinary actions.
4. **Badges**: the Dock's unread count on app tiles (Telegram, Mail, Slack).
5. **Widgets**: clock, CPU, memory, storage, network, device battery.
6. **Smart widgets**: script widget, now playing, keyboard layout.
7. **Context rows**: a row shown only while chosen apps are in front.
8. **Pages**: several layouts, switched from a tab row on the overlay.

## 1. Ground truth about the repository (verified 2026-11-10)

Branch `feat/app-switcher-designer`, HEAD `de2b8022`. The tree has 5 modified files
under `crates/openlogi-desktop/src/` (`platform/registration*`, `runtime.rs`,
`state/settings.rs`) that belong to other work. **Do not touch, stage or revert them.**
Stage files by name; never `git add -A`.

| What | Where |
|---|---|
| Layout model, validation, geometry | `crates/openlogi-core/src/switcher_layout.rs` |
| Edit operations (`place`, `resize_tile`, `add_row`, …) | `crates/openlogi-core/src/switcher_layout/edit.rs` |
| View filled from live data, pointer selection | `crates/openlogi-core/src/switcher_layout/view.rs` |
| Layout tests | `crates/openlogi-core/src/switcher_layout/tests.rs` |
| Card renderer shared by overlay and designer | `crates/openlogi-ui/src/switcher_card.rs` (`canvas_card`, `tile_face`, `describe`) |
| Overlay window for the switcher | `crates/openlogi-overlay/src/app_switcher.rs` |
| Agent port: snapshot, show, hide, activate, pin, pick | `crates/openlogi-agent-core/src/switcher.rs` |
| Hold runtime (press, motion, release) | `crates/openlogi-agent-core/src/runtime/app_switcher.rs` |
| Notice posting | `crates/openlogi-agent-core/src/notices.rs` (`post_app_canvas`, `end_app_switcher`) |
| Inputs set by the orchestrator | `crates/openlogi-agent-core/src/orchestrator.rs` (`publish_switcher_inputs`, ~line 2072) |
| IPC contract | `crates/openlogi-ipc/src/ipc.rs`, goldens in `crates/openlogi-ipc/tests/wire_format.rs` (`switcher_canvas`) |
| IPC server methods | `crates/openlogi-agent/src/server.rs` (`switcher_sources`, `switcher_pick`, `switcher_close`), mock in `crates/openlogi-agent/src/bin/mock_agent.rs` |
| Designer window | `crates/openlogi-desktop/src/windows/switcher_designer.rs` + `switcher_designer/{sidebar,stage,toolbar,model,sources,tests}.rs` |
| Layout commit | `crates/openlogi-desktop/src/state/settings.rs` (`commit_switcher_layout`) |
| Config field | `AppSettings.app_switcher_layout` in `crates/openlogi-core/src/config/settings.rs` |
| Locale keys | `[app_switcher]` and `[switcher_designer]` tables in `crates/openlogi-ui/locales/*.toml` (25 files) |
| Action icons | `ActionRingIcon` in `crates/openlogi-core/src/binding/action_ring/icon.rs` (`asset_path()`), SVGs in `crates/openlogi-ui/action-icons/` |
| macOS helpers | `crates/openlogi-inject/src/inject/macos/` (`ax.rs`, `app_focus.rs`, `dock.rs`, `keyboard_layout.rs`, `main_thread.rs`); facade in `crates/openlogi-inject/src/inject.rs` |

Facts you must rely on:

- `PROTOCOL_VERSION` is **45** and the last release has 44. So 45 is unreleased:
  **join it, never bump it**. Extend the `/// v45:` doc note with one sentence per wire
  change. Leave the pinned-version assertion alone.
- Wire enums and structs are **append-only**: new enum variants go last, new struct
  fields go last. This covers `TileContent`, `ViewEntry`, `CanvasView`, `Row`,
  `SwitcherLayout`, `SwitcherSources`, `RowKind`, `ActionRingIcon`, `Action`.
- `TileContent` today: `Slot`, `App(String)`, `Action(ActionRingEntry)`.
- `ViewEntry` today: `Window`, `App`, `Action`, `EmptySlot`.
- `CanvasView` today ends with `cursor`, then `interactive`.
- `Action` already has `RunShellCommand(String)`, `RunAppleScript(String)`,
  `Workflow(Vec<WorkflowStep>)`, `OpenApplication(ApplicationTarget)`,
  `CustomShortcut(KeyCombo)`, `PlayPause`. **This plan adds no `Action` variant.**
- `card::describe` returns no icon for an action tile, so action tiles show a letter.
  Phase 1 fixes that.
- `sysinfo = "0.38.4"` is already a dependency of `openlogi-agent` and `xtask`.
  `wait-timeout` and `chrono` are in `Cargo.lock` only transitively.
- Verified on this Mac: `/usr/bin/shortcuts list` prints one Apple Shortcut name per
  line. The Dock's Accessibility tree gives `AXStatusLabel` for a Dock item
  (Telegram returned `51`). `lsappinfo` returns nothing useful; do not use it.
- Shell and AppleScript actions run through `openlogi_inject::execute`, which calls
  `/bin/sh -c` and `osascript -e` and waits for them.

## 2. Rules you must follow

Read before editing: `AGENTS.md`, `.agents/rules/rust.md`, `.agents/rules/gui.md`,
`.agents/rules/i18n.md`, `.agents/rules/cross-platform.md`,
`crates/openlogi-ipc/AGENTS.md`, `crates/openlogi-desktop/AGENTS.md`, and
`.agents/rules/objc-ffi.md` before any file under `inject/macos/`. For GUI work load
the skills `gpui-kit`, `gpui-kit-design-guides` and `testing-openlogi-ui`.

The points that bite most:

- No `unwrap`/`expect` outside tests. No `#[allow]`; use `#[expect(lint, reason = "…")]`.
- rustdoc on every `pub` item. No banner comments.
- No `bool` parameters for modes; use a small enum.
- Geometry is computed only in `openlogi-core::switcher_layout`. The card, the overlay,
  the pointer and the designer consume it.
- The overlay and the desktop are IPC clients. They do no system reads for the
  switcher. Sampling (CPU, scripts, badges, media) happens in the agent.
- `openlogi-ui` is shared by desktop and overlay; the overlay never depends on
  `openlogi-desktop`.
- Every new user-facing string goes through `tr!`/`rust_i18n::t!` with a key added to
  **all 25** locale files at the **same position** (copy the English text into the
  others). Check with `cargo test -p openlogi-ui locale`.
- Platform code: a function added to `inject/macos.rs` needs the same function name
  in the facade `inject.rs` with a `cfg_select!` fallback for other systems, as
  `activate_app` and `open_windows` do. Linux and Windows must still compile.
- A new file under `inject/macos/` gets a row in the inventory table of
  `.agents/rules/objc-ffi.md`.
- Commits: `type(scope): lowercase imperative`, small and focused, in English.
  Follow the attribution rule of the session you run in.
- Inner loop: `cargo check -p <crate>` and one focused test. Clippy once per changed
  crate when the phase is stable: `cargo clippy -p <crate> --all-targets -- -D warnings`.

## 3. Shared data model (read once, used by every phase)

All new types are pure data in `openlogi-core`. Add them in the phase that first needs
them, with exactly these names, so later phases fit.

### 3.1 Widgets (Phase 5 and 6)

New file `crates/openlogi-core/src/switcher_layout/widget.rs`, declared `mod widget;`
and re-exported from `switcher_layout.rs`.

```rust
/// A live tile: what it measures or shows.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Widget {
    /// The time, with the date under it.
    Clock(ClockStyle),
    /// Processor load, in percent.
    Cpu,
    /// Memory in use, in percent.
    Memory,
    /// Free space on the startup disk.
    Storage,
    /// Download and upload speed.
    Network,
    /// Battery of the first connected Logitech device that reports one.
    DeviceBattery,
    /// The track playing in Spotify or Music. Choosing it toggles play and pause.
    NowPlaying,
    /// The current keyboard input source. Choosing it selects the next one.
    KeyboardLayout,
    /// The output of the user's own command.
    Script(ScriptWidget),
}

/// 24-hour or 12-hour clock.
pub enum ClockStyle { H24, H12 }            // derive the same set, Default = H24

/// A command whose output a tile shows.
pub struct ScriptWidget {
    /// Run with `/bin/sh -c`. Line 1 of its output is the value, line 2 the detail.
    pub command: String,
    /// Seconds between runs while the overlay is open, `2..=3600`.
    pub every_s: u16,
    /// Title drawn on the tile, at most `MAX_NAME_CHARS` characters.
    pub title: String,
    /// Command run when the tile is chosen. Empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub on_choose: String,
}

/// What a widget shows right now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reading {
    /// The main value, short: "14:05", "37%", "212 GB".
    pub primary: String,
    /// A second line: the date, "of 500 GB", the artist. May be empty.
    pub secondary: String,
    /// A 0..=100 level for the bar, when the value is a share.
    pub percent: Option<u8>,
    /// Whether the value can be trusted.
    pub freshness: Freshness,
}

/// How good a reading is.
pub enum Freshness {
    /// Not measured yet. Default.
    Waiting,
    /// Measured within the widget's interval.
    Fresh,
    /// This system or this moment has no value (no player running, not macOS).
    Unavailable,
}
```

- `TileContent::Widget(Widget)` — appended after `Action`.
- `ViewEntry::Widget(WidgetView)` — appended after `EmptySlot`, where
  `pub struct WidgetView { pub widget: Widget, pub reading: Reading }`.
- `Widget::interval(&self) -> Duration`, the one owner of refresh rates: Clock 1 s,
  Cpu 2 s, Memory 2 s, Network 2 s, NowPlaying 2 s, KeyboardLayout 2 s, Storage 60 s,
  DeviceBattery 30 s, Script `every_s`.
- Validation in `SwitcherLayout::validate`: a widget is allowed only in a `List` row
  (reuse `LayoutError::ItemInAutomaticRow`); `ScriptWidget.every_s` in `2..=3600` and a
  non-empty `command` (new `LayoutError::Script`, appended); title length
  (reuse `LayoutError::NameLength`).

### 3.2 Fields appended to existing types

| Type | New field (append last) | Phase |
|---|---|---|
| `SwitcherLayout` | `presentation: Presentation` (`Card` default, `FullScreen`) | 2 |
| `CanvasView` | `presentation: Presentation` | 2 |
| `SwitcherSources` | `badges: BTreeMap<String, String>` (app display name → label) | 4 |
| `CanvasView` | `badges: BTreeMap<String, String>` | 4 |
| `SwitcherSources` | `readings: BTreeMap<Widget, Reading>` | 5 |
| `SwitcherSources` | `frontmost: Option<String>` | 7 |
| `Row` | `when: Vec<String>` with `#[serde(default, skip_serializing_if = "Vec::is_empty")]` | 7 |

Each of these changes the wire. In the same commit: update the `switcher_canvas`
golden in `crates/openlogi-ipc/tests/wire_format.rs` (run
`cargo test -p openlogi-ipc --test wire_format`; the failure prints the new bytes as
`left`), extend the `/// v45:` note, and fix every constructor the compiler reports
(`NoSwitcherOverlay::snapshot`, `SwitcherSources::sample`, the mock agent, tests).

### 3.3 What choosing a tile does

`SwitcherTarget` (`crates/openlogi-agent-core/src/switcher.rs`, not on the wire) gains
`Widget(Widget)`. `SwitcherTarget::of` maps `ViewEntry::Widget(view)` to it.
`ObservableSwitcher::activate` handles it:

| Widget | On choose |
|---|---|
| `NowPlaying` | `openlogi_inject::execute(&Action::PlayPause)` |
| `KeyboardLayout` | `openlogi_inject::select_next_input_source()` (Phase 6) |
| `Script` with non-empty `on_choose` | `openlogi_inject::execute(&Action::RunShellCommand(on_choose))` |
| every other widget | nothing |

The hold runtime and `switcher_pick` already send every non-action target to
`activate`, so they need no change beyond the new match arm the compiler asks for.

## 4. Phase 1 — Look: icons, running dot, animation

Goal: the card looks finished before anything new is added. Files:
`crates/openlogi-ui/src/switcher_card.rs`, `crates/openlogi-overlay/src/app_switcher.rs`.

1. **Action icons.** In `describe`/`tile_face`, an action tile draws an SVG instead of
   a letter. Read how `crates/openlogi-overlay/src/ring.rs` gets `icon_path` for a ring
   slot (`svg().path(icon_path)`), and use the same lookup for
   `ViewEntry::Action(entry)`: the entry's own icon, else the action's default icon.
   If that lookup lives in the overlay crate, move it to `openlogi-ui` and call it from
   both (second copy rule in `AGENTS.md`). The glyph is white at 92% lightness, sized
   like the app icon (`icon_px`).
2. **Running dot.** An app tile that is running (`RowApp.open`) shows a 4 px round dot
   centred under the icon, colour `SELECTED`. Stop dimming non-running app tiles to
   55% opacity; use 80% so pinned apps stay readable. Window tiles show no dot.
3. **Selected state.** The selected tile gets the `SELECTED` 2 px outline it has now,
   plus fill `TILE_SELECTED`, plus label weight `SEMIBOLD`. Keep rectangles unchanged:
   no size change on selection, so nothing shifts.
4. **Card surface.** Corner radius stays `18 * scale`. Replace the flat fill with the
   same `CARD` colour at alpha 0.96 and add a 1 px inner highlight line at the top
   (`white` at 6%). Keep `shadow_lg`.
5. **Open animation.** In `Panel::render` wrap the card in a 120 ms fade from opacity
   0 to 1 that runs once when the window opens. Copy the `with_animation` /
   `Animation::new` usage from `crates/openlogi-overlay/src/desktop_switch.rs` (~line
   429). The animation must not replay when the view updates in place (same window);
   give it an element id that does not change with the view.
6. Update the designer only if it stops compiling; it draws through `tile_face` and
   gets the new look for free.

**STOP IF** window-level blur (`WindowBackgroundAppearance::Blurred`) seems needed: it
blurs the whole rectangular window, not the rounded card, so it is out of scope.

**Proof:** `cargo test -p openlogi-ui` and `cargo check -p openlogi-overlay -p openlogi-desktop`.
Then run the app (section 12), open the switcher, and save a screenshot showing an
app tile, a running app tile and an action tile with its icon.

Commits: `feat(ui): draw action icons on switcher tiles`,
`feat(ui): mark running apps with a dot on the switcher card`,
`feat(overlay): fade the app switcher in`.

## 5. Phase 2 — Templates and full-screen presentation

### 5.1 Templates (core + designer)

A template is a function that returns a complete, valid `SwitcherLayout`. Add to
`crates/openlogi-core/src/switcher_layout.rs` (or a child `templates.rs` if it grows
past ~120 lines):

```rust
/// A ready-made layout the designer can load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template { Strip, Launcher, Dashboard }

impl Template {
    pub const ALL: [Self; 3] = [Self::Strip, Self::Launcher, Self::Dashboard];
    pub fn layout(self) -> SwitcherLayout { … }
}
```

| Template | Content |
|---|---|
| `Strip` | Like Cmd-Tab: one `Windows` row, height 1, fill on, cell `Xl`, 10 columns, titles hidden, labels shown |
| `Launcher` | Rows `Windows` (height 1), `Recent` (height 1), one empty `List` named "Favourites" (height 2); cell `L`, 10 columns, titles shown |
| `Dashboard` | Row `Windows` (height 1), a `List` named "Tools" (height 2), a `List` named "Status" (height 2); cell `L`, 12 columns. In Phase 5 add `Clock`, `Cpu`, `Memory`, `Storage` widgets (2×2 each) to "Status" |

Test: each template's `layout().validate()` is `Ok`.

Designer: a "Templates" button in the toolbar (`switcher_designer/toolbar.rs`) opens
a small menu with the three names. Choosing one replaces the draft through the
existing `edit` path, so undo restores the old layout. Names are locale keys
`switcher_designer.template_strip`, `…_launcher`, `…_dashboard`, `…templates`.

### 5.2 Presentation

```rust
/// How the overlay sits on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Presentation {
    /// A card at the layout's own size in the middle of the screen.
    #[default]
    Card,
    /// The card scaled up to the usable-screen cap, over a dimmed screen.
    FullScreen,
}
```

- Add `presentation` to `SwitcherLayout` (edit op `set_presentation`) and copy it into
  `CanvasView` in `SwitcherLayout::build`.
- Overlay, `crates/openlogi-overlay/src/app_switcher.rs`: for `FullScreen`,
  - `scale_for` returns the scale that makes the card fill 80% of the usable area on
    its tighter axis, **also when that is above 1.0**. Read `fit` in
    `switcher_layout/view.rs` first: if it clamps the scale to 1.0, add a second
    function `fit_fill` beside it (same owner) instead of changing `fit`.
  - the window covers the whole usable area of the display under the cursor, and
    `Panel::render` paints a full-size backdrop `hsla(0, 0, 0, 0.45)` behind the
    centred card. Read `crates/openlogi-overlay/src/platform/placement.rs`
    (`NoticePlacement::capture_centred`) for how the centred window is placed and
    request the full usable size the same way.
  - in click mode a click on the backdrop sends `OverlayCommand::CloseSwitcher`.
- Designer: a two-way toggle "Card | Full screen" in the overlay inspector
  (`overlay_inspector` in `sidebar.rs`). The stage keeps drawing the card only.

**STOP IF** a full-size window cannot be opened through the existing
`NoticePlacement` API without changing its Windows or Wayland branches. Then keep the
window card-sized, apply only the larger scale, and write that in "Open problems".

**Proof:** `cargo test -p openlogi-core switcher_layout`,
`cargo test -p openlogi-ipc --test wire_format`, then screenshots of the Strip
template and of the Launcher template in full screen.

## 6. Phase 3 — Recipes (smart Launch tiles)

A recipe builds an ordinary `ActionRingEntry` from a few fields. No new action type,
no agent change, no wire change. All text building lives in one owner:
new file `crates/openlogi-core/src/binding/recipe.rs` (`pub mod recipe`).

```rust
/// Run `command` in a new Terminal window.
pub fn terminal_command(command: &str) -> Action
/// Run the Apple Shortcut named `name`.
pub fn apple_shortcut(name: &str) -> Action
/// Bring the app `bundle_id` to the front, then press `combo` in it.
pub fn shortcut_in_app(bundle_id: &str, combo: KeyCombo) -> Action
```

| Recipe | Builds |
|---|---|
| `terminal_command("forti1")` | `Action::RunAppleScript` with `tell application "Terminal"` / `activate` / `do script "forti1"` / `end tell` |
| `apple_shortcut("vpn0")` | `Action::RunShellCommand("/usr/bin/shortcuts run 'vpn0'")` |
| `shortcut_in_app("company.thebrowser.Browser", ⌘T)` | `Action::Workflow([RunShellCommand("/usr/bin/open -b 'company.thebrowser.Browser'"), Delay { millis: 350 }, PressKey(⌘T)])` |

Escaping is the whole risk here. Write two private helpers and test them:

- `applescript_string(text)`: wraps in `"`, escaping `\` as `\\` and `"` as `\"`.
- `sh_single_quoted(text)`: wraps in `'`, replacing each `'` with `'\''`.

Tests (in `recipe.rs` `mod tests`): a command containing `"`, `'`, `\` and `$HOME`
round-trips into the exact expected script text; an empty or whitespace-only input
is the caller's problem (the designer disables the Add button).

Designer, `switcher_designer/sidebar.rs`, Actions tab, under the existing custom
section, a new "Recipes" heading with four rows. Each has its own input and an Add
button and places the tile through the existing `place_picked`:

1. **Run in Terminal** — text input; icon `ActionRingIcon::Terminal`; label = the
   command's first word.
2. **Apple Shortcut** — a searchable list of names. The desktop reads them itself
   (like `discover_installed`): run `/usr/bin/shortcuts list` on a background task
   when the Actions tab first opens, macOS only; elsewhere the row is hidden.
   Icon `ActionRingIcon::Star`; label = the shortcut name.
3. **Shortcut in an app** — pick an app from the installed list (reuse the Apps tab
   data) and record a key chord (reuse the chord recorder the Actions Ring editor
   uses: read `crates/openlogi-desktop/src/features/action_ring/editor.rs`). Icon
   `ActionRingIcon::Keyboard`; label = `"<app name>: <chord display>"`.
4. **Open URL** — text input, must start with `http://` or `https://`; builds
   `Action::OpenApplication(ApplicationTarget::new(url, host))`. Icon
   `ActionRingIcon::Globe`.

Tile inspector (`tile_inspector` in `sidebar.rs`), for `TileContent::Action` tiles:

- a **Label** input that rewrites the entry's label,
- an **Icon** grid of every `ActionRingIcon` (read how the ring editor lists them and
  reuse it) that rewrites the entry's icon.

Both go through `set_tile_content` so undo works. `ActionRingEntry` keeps its fields
private: read `binding/action_ring.rs` for the constructors (`new`, `with_label`,
`into_parts`) and add `with_icon` beside `with_label` if it is missing.

**STOP IF** the chord recorder cannot be used outside the Actions Ring editor without
copying it. Then ship recipes 1, 2 and 4 and note recipe 3 in "Open problems".

**Proof:** `cargo test -p openlogi-core recipe`, `cargo check -p openlogi-desktop`.
Manual: add "Run in Terminal: echo hi", open the switcher, choose it, see Terminal
open and print `hi`. macOS asks once for permission to control Terminal; that is
expected.

## 7. Phase 4 — Badges

The Dock already knows each app's unread count. We read it once when the overlay
opens. No per-app integration, no network.

1. macOS: new file `crates/openlogi-inject/src/inject/macos/dock_badges.rs`:
   `pub(super) fn dock_badges() -> BTreeMap<String, String>`.
   - Find the Dock: `NSRunningApplication::runningApplicationsWithBundleIdentifier`
     with `com.apple.dock`, take `processIdentifier()` (see `app_focus.rs`).
   - `AXUIElement::new_application(pid)`, then with the helpers in `ax.rs`: for each
     child of the app element (the Dock's list), for each of its children (a Dock
     item), read `AXTitle` and `AXStatusLabel` with `attr_string`. Keep items whose
     status label is non-empty: `title → label`.
   - The whole read must stay under ~20 ms; it is two levels deep, no recursion.
   - Add the file to the inventory in `.agents/rules/objc-ffi.md`.
2. Facade `inject.rs`: `pub fn dock_badges() -> BTreeMap<String, String>` with
   `cfg_select!`, empty off macOS. Export it from `lib.rs`.
3. Agent: `ObservableSwitcher::sources` fills `SwitcherSources.badges` from it.
4. Core: `SwitcherLayout::build` copies `sources.badges` into `CanvasView.badges`.
5. Card: for `ViewEntry::App` and `ViewEntry::Window`, look up the app's
   `display_name` in `view.badges`. When present, draw a red pill
   (`hsla(0.0, 0.78, 0.52, 1.0)`, white text, 10 px × scale, min width = height, fully
   rounded) at the top-right corner of the **icon**, text = the label, truncated to 3
   characters then "…". `Face` gains a `badge: Option<&str>` field.
6. Layout option: `SwitcherLayout.badges: Visibility` is **not** added. Badges are
   always on; the Dock only shows what the user already allowed.

The key is the app's display name because the Dock's tree has names, not bundle ids.
An app whose Dock title differs from its `display_name` shows no badge. That is
accepted; do not add a name-mapping table.

**STOP IF** `AXStatusLabel` reads return nothing while the Dock visibly shows a
badge. Check the agent has Accessibility permission (skill
`openlogi-macos-permissions`) before concluding the approach fails.

**Proof:** a unit test in `switcher_card.rs`'s test module is not practical for
drawing; instead test `SwitcherLayout::view` copies badges
(`crates/openlogi-core/src/switcher_layout/tests.rs`). Manual: with Telegram
unread, open the switcher and see the count on Telegram's tile.

## 8. Phase 5 — Live board and the first widgets

### 8.1 Core

Add everything in section 3.1 and `SwitcherSources.readings`. In `entries_for`, a
`TileContent::Widget(w)` in a list row becomes
`ViewEntry::Widget(WidgetView { widget, reading })` with the reading from
`sources.readings`, or `Reading::default()` (freshness `Waiting`) when absent.
Add `CanvasView::widgets(&self) -> Vec<Widget>` (distinct widgets on show) and
`CanvasView::set_readings(&mut self, readings: &BTreeMap<Widget, Reading>) -> bool`
(patches every widget tile, returns whether anything changed). Test both.

### 8.2 Agent: the live board

New module `crates/openlogi-agent-core/src/live.rs` with children in `live/`.

```rust
/// The latest reading of every widget that has been on show.
pub struct LiveBoard { /* Mutex<BTreeMap<Widget, Sample>> */ }
struct Sample { reading: Reading, taken: Instant }

impl LiveBoard {
    /// Every reading held now. Old readings are returned too: a stale value on
    /// the first frame is better than an empty tile.
    pub fn readings(&self) -> BTreeMap<Widget, Reading>
    /// The widgets of `wanted` whose sample is older than their interval at `now`.
    pub fn due(&self, wanted: &[Widget], now: Instant) -> Vec<Widget>
    /// Store a new reading taken at `now`.
    pub fn store(&self, widget: Widget, reading: Reading, now: Instant)
}
```

`due` is pure and takes `now`; give it an exhaustive unit test (never sampled → due,
fresh → not due, past the interval → due).

Put one `LiveBoard` and one "canvas on show" slot in `ObservableState`
(`crates/openlogi-agent-core/src/observable.rs`), next to `pinned_canvas`:

```rust
/// The canvas on screen now and the id of its showing, for the live sampler.
shown_canvas: Mutex<Option<Shown>>,   // struct Shown { view: CanvasView, showing: u64 }
```

Change `ObservableSwitcher` in `switcher.rs`:

- `sources()` fills `readings` from `board.readings()`. It never samples.
- `show(view)`: clone the view, `set_readings` from the board, store it in
  `shown_canvas` (keep the `showing` id if a canvas is already on show, else take the
  next id and **start the sampler** for that id), then `post_app_canvas`.
- `hide()` and every path that ends the canvas clear `shown_canvas`.
- new private `repost(showing)`: under the `shown_canvas` lock, if the slot still
  holds `showing`, `set_readings`; if that returned `true`, `post_app_canvas`.

The sampler is one thread per showing, named `openlogi-switcher-live`:

```
loop every 250 ms:
    read shown_canvas; if it is None or its showing id is not mine → exit
    wanted = view.widgets(); if empty → exit
    for widget in board.due(wanted, now):  reading = sample(widget); board.store(..)
    if anything was stored: repost(my showing id)
```

The showing id is the publication identity the Rust rules ask for: a sampler from an
older showing can never repost into a newer one. Sampling runs outside every lock.
A showing with no widget starts no thread, so today's behaviour costs nothing extra.

### 8.3 Samplers

`live/system.rs` — `sysinfo`, cross-platform. Add the dependency to
`openlogi-agent-core` with `cargo add sysinfo@0.38.4 -p openlogi-agent-core
--no-default-features --features system,disk,network`, then confirm `Cargo.lock`
still has one 0.38 entry. Keep one `System`, `Disks` and `Networks` value inside the
sampler thread and refresh them; CPU load needs two refreshes at least 200 ms apart,
so the first CPU reading stays `Waiting` until the second pass.

| Widget | primary | secondary | percent |
|---|---|---|---|
| `Clock(H24)` | `14:05` | `Tue 10 Nov` | none |
| `Clock(H12)` | `2:05 PM` | `Tue 10 Nov` | none |
| `Cpu` | `37%` | empty | 37 |
| `Memory` | `62%` | `9.9 of 16 GB` | 62 |
| `Storage` | `212 GB` | `free of 500 GB` | used share |
| `Network` | `↓ 1.2 MB/s` | `↑ 80 KB/s` | none |
| `DeviceBattery` | `85%` | device name | 85 |

- Clock: local time. Run `cargo tree -p openlogi-agent-core | grep -E "chrono|time v"`.
  If neither is a direct dependency, `cargo add chrono -p openlogi-agent-core
  --no-default-features --features clock`. Day and month names stay English in this
  phase (note it in "Open problems"; localizing them is a follow-up).
- Byte formatting: one helper `format_bytes(u64) -> String` (KB, MB, GB, one decimal
  under 10, none above), with a table test. Network speed = byte delta ÷ seconds
  since the last sample.
- `DeviceBattery`: read how the agent's device inventory exposes
  `battery: Option<BatteryInfo>` (`grep -n "battery" crates/openlogi-agent-core/src/observable.rs
  crates/openlogi-core/src/device.rs`). Use the first connected device with a battery.
  No device or no battery → `Freshness::Unavailable`.
- Widgets of Phase 6 return `Freshness::Unavailable` for now, through one
  `fn sample(widget: &Widget, state: &mut SamplerState) -> Reading` with an exhaustive
  `match` (no `_` arm), so Phase 6 fails to compile until each arm is written.

### 8.4 Card

`tile_face` draws `ViewEntry::Widget`:

- fill: `TILE`; no opacity dimming.
- top-left: the widget's title in `LABEL` colour, 10 px × scale, uppercase. Titles are
  locale keys resolved by the **caller** like row titles are: extend the `row_title`
  callback idea with a second callback `widget_title: &dyn Fn(&Widget) -> SharedString`
  on `canvas_card` (overlay and designer each pass theirs). A `Script` widget's title
  is its own `title` field.
- centre: `primary` in `TEXT`, weight `SEMIBOLD`, size `min(h * 0.32, w * 0.22)`
  clamped to `11..=34` px × scale, truncated.
- under it: `secondary` in `LABEL`, 10 px × scale, truncated. Hidden when the tile is
  1 cell high.
- bottom: when `percent` is `Some`, a 3 px bar across the tile's inner width,
  track `white` 8%, fill `SELECTED`; fill turns `hsla(0.0, 0.78, 0.52, 1.0)` at 90 or
  above (and for `DeviceBattery` at 15 or below instead).
- `Freshness::Waiting` draws `…` as primary. `Unavailable` draws `—` and dims the tile
  to 55%.

### 8.5 Designer

- A fourth sidebar tab "Widgets" (`SidebarTab` in `switcher_designer.rs`): one row per
  widget of this phase, draggable and click-to-place exactly like `action_row`, placing
  `TileContent::Widget(..)` at 2×2 by default (2×1 for `Network`).
- Tile inspector for a widget: the size buttons, and for `Clock` a "24 h | 12 h"
  toggle.
- The designer's preview gets readings through the existing `switcher_sources` call
  (it now carries `readings`); it does not start a sampler. So a widget the user has
  never opened shows `…` in the designer. For the preview only, fill missing readings
  with fixed sample values in `switcher_designer/sources.rs` (`14:05`, `37%`, …) so the
  stage never shows an empty tile.
- Add the Phase 2 Dashboard template's "Status" widgets now.

**STOP IF** posting a notice every second makes the overlay flicker or reopen its
window. `present` in the overlay already updates a same-size view in place; if it
does not for this path, fix `present`, do not slow the sampler.

**Proof:** `cargo test -p openlogi-core switcher_layout`,
`cargo test -p openlogi-agent-core live`, `cargo test -p openlogi-ipc --test wire_format`,
`cargo check --workspace`. Manual: Dashboard template, click mode, watch the clock
change its minute and the CPU value move while the overlay stays open.

## 9. Phase 6 — Smart widgets

### 9.1 Script widget

`live/script.rs`: run `/bin/sh -c <command>` with a **3 second limit**. `wait-timeout`
is already in `Cargo.lock`; add it to `openlogi-agent-core` with `cargo add` and use
`ChildExt::wait_timeout`, killing the child on timeout. stdout is captured, stderr is
dropped, at most 4 KB are read.

- line 1 → `primary`, cut to 24 characters;
- line 2 → `secondary`, cut to 40 characters;
- if `primary` is a number from 0 to 100 followed by `%`, `percent` is that number;
- non-zero exit, timeout or empty output → `Freshness::Unavailable`.

Parsing is a pure function `parse_output(&str) -> Reading` with a table test
(one line, two lines, percent, empty, long lines, non-UTF-8 replaced lossily).

Designer: in the Widgets tab a "Script" form with Title, Command, Every (seconds,
default 10) and "When chosen, run" (optional). This is what covers the user's own
ideas with no code: VPN state (`splitnet status`), Windows Manager profiles (`wm`),
a counter of anything. Offer three **examples** as buttons that fill the form:

| Example | Command |
|---|---|
| Wi-Fi name | `networksetup -getairportnetwork en0 \| sed 's/.*: //'` |
| Uptime | `uptime \| sed 's/.*up \([^,]*\),.*/\1/'` |
| Public IP | `curl -s --max-time 2 https://ifconfig.me` |

### 9.2 Now playing (macOS)

`live/media.rs`. Only ask a player that is **already running**, or the question
itself would launch it. Add `openlogi_inject::app_is_running(bundle_id) -> bool`
(macOS: `NSRunningApplication::runningApplicationsWithBundleIdentifier` non-empty,
next to `activate_app` in `app_focus.rs`; `false` elsewhere).

For the first running app of `com.spotify.client`, then `com.apple.Music`, run through
the same 3 s-limited runner:

```
osascript -e 'tell application id "com.spotify.client" to return (name of current track) & "\n" & (artist of current track) & "\n" & (player state as text)'
```

- line 1 → `primary` (track), line 2 → `secondary` (artist); state `paused` prefixes
  the secondary with `⏸ `.
- no player running, or an error → `Freshness::Unavailable` with primary `—`.
- The first run makes macOS ask the user to let OpenLogi control the player. Until
  it is granted the script fails and the tile shows `—`. Do not retry faster.
- Off macOS: `Unavailable`.

Choosing the tile already toggles play and pause (section 3.3).

### 9.3 Keyboard layout (macOS)

Extend `crates/openlogi-inject/src/inject/macos/keyboard_layout.rs`, which already
binds Text Input Source Services and runs them on the main thread through
`main_thread::on_main`. Add:

- `pub(super) fn input_source_name() -> Option<String>`: the current keyboard input
  source's `kTISPropertyLocalizedName`.
- `pub(super) fn select_next_input_source()`: the list of enabled, selectable
  keyboard input sources (`TISCreateInputSourceList` with
  `kTISPropertyInputSourceIsSelectCapable = true` and category keyboard), find the
  current one, `TISSelectInputSource` the next, wrapping.

Both run inside `on_main`. Facade functions `input_source_name()` and
`select_next_input_source()` in `inject.rs`, `None` / no-op elsewhere.
Reading: `primary` = the name cut to 12 characters, `secondary` empty.
After `select_next_input_source` the agent drops the widget's sample from the board so
the next sampler pass (≤ 250 ms) shows the new name.

**STOP IF** Text Input Source calls crash or hang when run through `on_main`. Do not
move them off the main thread (the file's header explains why). Ship 9.1 and 9.2 and
note 9.3 in "Open problems".

**Proof:** `cargo test -p openlogi-agent-core live`, `cargo check --workspace`.
Manual: a script widget `date +%S` every 2 s changes while open; with Spotify playing,
the tile shows the track and choosing it pauses.

## 10. Phase 7 — Context rows

A list row may be tied to apps: it is shown only while one of them is in front. This
is how "New tab only for Arc" becomes a row of Arc actions that appears in Arc.

1. Core: `Row.when: Vec<String>` (app ids). Empty means always. Only `List` rows may
   have it (`LayoutError::NotList` otherwise). Edit op
   `set_row_when(id, apps: Vec<String>)`.
2. Core: `SwitcherSources.frontmost`. The agent fills it from `inputs.frontmost` in
   `ObservableSwitcher::sources`.
3. Geometry must not lay out a hidden context row, and geometry does not see sources.
   So do the filtering **before** geometry: add
   `SwitcherLayout::for_context(&self, frontmost: Option<&str>) -> SwitcherLayout`,
   which returns a clone without the rows whose `when` is non-empty and does not
   contain `frontmost`. `SwitcherLayout::view` calls it first; `view_for_designer`
   does not (the designer shows every row). This keeps `geometry` the single owner
   of rectangles.
4. Designer, row inspector (`row_inspector` in `sidebar.rs`), for list rows: "Show
   only in" with an app picker (reuse the Apps tab list) and chips for the chosen
   apps. A context row's title on the stage gets a small "· only in Arc" suffix.
5. Frontmost when the overlay is open is still the app the user was in: the overlay
   is a non-activating pop-up window. Verify it manually; if the overlay itself
   becomes frontmost in click mode, read the app from the snapshot taken in `pin`
   (it is built before the window opens), not from a later one.

Tests: `for_context` keeps unconditional rows, keeps a matching row, drops a
non-matching row, and with `None` drops every conditional row; row ids of kept rows
are unchanged.

**Proof:** `cargo test -p openlogi-core switcher_layout`. Manual: a row tied to
Terminal shows when the switcher opens over Terminal and not over Finder.

## 11. Phase 8 — Pages

Do this phase only after phases 1–7 are committed and their proofs pass. It touches
the config shape, so it is isolated on purpose.

- Config: `AppSettings.app_switcher_pages: Vec<SwitcherPage>` appended after
  `app_switcher_layout`, `#[serde(default, skip_serializing_if = "Vec::is_empty")]`,
  where `SwitcherPage { name: String, layout: SwitcherLayout }`. The existing
  `app_switcher_layout` stays **page 1**. At most 5 extra pages
  (`MAX_PAGES = 6` in `switcher_layout.rs`). `AppSettings` is `deny_unknown_fields`:
  read `crates/openlogi-core/src/config/tests/app_settings.rs` and add round-trip
  tests.
- View: when there is more than one page, the overlay shows a **tab row** above the
  first row: one small tile per page name. Model it as data, not as a new renderer:
  `CanvasView` gains `pages: Vec<String>` and `page: u8` (appended), geometry reserves
  one band of height `TITLE_H + 10` at the top when `pages.len() > 1`, and
  `ViewRow`-independent tab rectangles are returned in `CanvasView.tabs: Vec<Rect>`.
- Switching: a tab is a selectable target. Extend the cursor's meaning with a new
  type instead of overloading `(u16, u16)`: `enum Pick { Tile { row, slot }, Tab(u8) }`
  is the cleanest, but it changes `CanvasView.cursor` on the wire. Before coding, read
  every use of `cursor` (`grep -rn "\.cursor" crates/`) and decide; if more than ~15
  sites change, keep `cursor` and add `tab_cursor: Option<u8>` appended.
- Hold mode: when the pointer's nearest target becomes a tab, the runtime asks the
  port for that page's snapshot and continues the selection on it with the pointer
  placed on the same tab. Click mode: clicking a tab re-pins with that page.
- Designer: page tabs above the stage with add, rename, remove; each page has its own
  undo history or one shared history — use one shared history of the whole page list,
  it is simpler and undo then also restores a removed page.

**STOP IF** this needs changes to `CanvasSelection::motion`'s gain or clamping to
keep working; write the problem down instead of adjusting the pointer math.

**Proof:** config round-trip tests, `cargo test -p openlogi-core`,
`cargo test -p openlogi-agent-core app_switcher`, wire goldens, and a manual check
that hold mode can reach a tile on page 2 in one hold.

## 12. Build, run, verify (every phase)

```sh
cargo check -p <changed crate>
cargo test -p <changed crate> <filter>
cargo clippy -p <changed crate> --all-targets -- -D warnings
cargo fmt --all -- --check
```

If `cargo` is not on PATH, prefix with `direnv exec .`.

Run the app yourself after each phase: quit the running OpenLogi dev instance, then
`cargo run -p openlogi-desktop` in the background. `cargo build` alone does not
refresh the dev bundle. Use the mock agent
(`cargo run -p openlogi-agent --bin openlogi-agent-mock`) only for designer-only
checks; widgets, badges and choosing tiles need the real agent.

Wire changes: `cargo test -p openlogi-ipc --test wire_format` before every commit
that touched a type in section 3.

Locale changes: `cargo test -p openlogi-ui locale`.

Before any push, follow `.agents/rules/ci.md` (the local gate). This plan does not
authorize a push or a PR.

## 13. Done means

- [ ] Action tiles show icons; running apps show a dot; the card fades in.
- [ ] Three templates load from the designer; full screen works or is noted.
- [ ] Recipes: Terminal command, Apple Shortcut, shortcut in an app, URL.
- [ ] Label and icon of an action tile are editable.
- [ ] Unread badges show on app and window tiles.
- [ ] Clock, CPU, Memory, Storage, Network and device battery update while open.
- [ ] Script widget, now playing and keyboard layout work or are noted.
- [ ] A row can be tied to apps.
- [ ] Pages work or are noted.
- [ ] No sampler thread runs while the overlay is closed.
- [ ] `PROTOCOL_VERSION` is still 45; goldens, locale parity, clippy and fmt pass.

## 14. Not in this plan (ideas kept for later)

- Window thumbnails in the Windows row (needs Screen Recording permission).
- Type to filter in click mode; scroll wheel to change page.
- Drill-down: dwell on an app tile to see its windows.
- Automatic rows from data: recent files of a folder, clipboard history.
- Sliders: scroll over a volume or brightness tile.
- Calendar next event, weather, timers.
- Import and export of a layout file; a shared template gallery.
- Per-device layouts (a different overlay per mouse).
- Blur behind the card.

## Open problems

(The implementer writes here when a STOP IF happens: phase, what was tried, what was seen.)

- Phase 2, full screen on Windows: the overlay's Windows branch has no usable-area
  reading (`cursor_usable` returns `None` in `platform.rs`), so the larger scale and
  the full-size window both need a display size it cannot give. There the window
  stays card-sized at scale 1.0 and no backdrop is drawn. macOS and Linux use the
  existing `NoticePlacement::capture_centred` with the usable size; its Windows and
  Wayland branches were not changed. Not run on screen (no screenshots taken).

- Phase 3, recipe 3 "Shortcut in an app": not built in the designer (STOP IF). There is
  no chord recorder in `crates/openlogi-desktop`: the Actions Ring editor's shortcut
  field (`shortcut_editor` in `features/action_ring/editor.rs`) is a text box parsed
  with `KeyCombo::from_str`, private to that module and tied to a ring slot. Reusing it
  would mean copying it. The core half is done: `recipe::shortcut_in_app(bundle_id,
  combo)` exists and is tested. What is left is an app picker (Apps tab data) plus a
  real key-capture control that yields a `KeyCombo`, then a row using icon
  `ActionRingIcon::Keyboard` and label `"<app name>: <chord>"`.
- Phase 5: the clock's day and month names, and the "of", "free of" words of the
  Memory and Storage readings, are English. They are built in the agent, which has no
  catalog; localizing them is a follow-up (send a format-free reading, or the UI locale).
- Phase 5: adding `chrono` moved `Cargo.lock` from chrono 0.4.44 to 0.4.45. Pin 0.4.44
  in `openlogi-agent-core/Cargo.toml` if that churn matters.
- Phase 5: `crates/openlogi-cli/src/cmd/fixture/record_profile/tests.rs` `TestAgent` lacks
  `switcher_pick` and `switcher_close` (earlier phase), so `cargo check --all-targets`
  fails on the CLI test target. Not touched here.
- Phase 5: the overlay flicker check (STOP IF) was settled by reading `present`, which
  already updates a same-size view in place; it was not watched on screen. Also not run
  by hand: Dashboard template, click mode, clock and CPU moving.
- Phase 5: the sampler ends a showing after `APP_SWITCHER_HOLD_LIMIT`, because a repost
  would otherwise outlive the notice's own lifetime.
- Phase 8: no STOP IF. `CanvasSelection::motion` keeps its gain and clamping; only the
  "nearest target" step now also considers the tab rectangles. `cursor` kept; `tab_cursor`
  appended (the `.cursor` sites were few, but changing its type would break the
  append-only rule). Click mode needed one new IPC method, `switcher_page`, appended last.
  Not run by hand: hold mode reaching a tile of page 2 in one hold, tab clicks in click
  mode, the designer's page strip (covered by unit tests only).
- Phase 8: `AppState::commit_switcher_layout` (in `state/settings.rs`) is now unused outside
  its test; the designer saves through `commit_switcher_pages` (`state/switcher_pages.rs`).
  Remove the old method and port its reload test when `settings.rs` is free to edit.
