# Plan — Any mouse, any keyboard ("generic input")

Audience: an implementing model (Haiku). Follow the phases in order. Each phase ends
with its tests green and one or more small commits. Do not push. Do not open a PR.

Read first: `AGENTS.md`, `.agents/rules/rust.md`, `.agents/rules/cross-platform.md`,
`crates/openlogi-hook/AGENTS.md`, `crates/openlogi-ipc/AGENTS.md`,
`.agents/rules/gui.md`, `.agents/rules/i18n.md`.

## 0. Goal

Today OpenLogi remaps buttons only on Logitech devices it has identified. The user
wants the same actions (app switcher, space switching, any existing `Action`) from:

1. a plain mouse of any brand: middle-button tap, hold on Back or Forward, and so on;
2. a Logitech mouse OpenLogi could not identify (no model match): same simple behaviour;
3. left and right button pressed together ("chord");
4. a keyboard shortcut on any keyboard.

No hardware features (DPI, SmartShift, battery) for generic devices. Buttons only.
macOS is the target of this plan. Linux and Windows must keep compiling and keep
their current behaviour (section 9).

## 1. Facts verified on 2026-11-10

Hook (`crates/openlogi-hook/src/`):
- `Hook::start(cb: impl Fn(HookEvent) -> EventDisposition)` at `lib.rs:565`.
- `HookEvent { Mouse(MouseEvent), Key(KeyEvent) }` (`lib.rs:263`).
- `MouseEvent::Button { id: ButtonId, pressed: bool, device: Option<EventDevice> }` (`lib.rs:272`).
- `EventDevice { vendor_id, product_id, product_name }` (`lib.rs:75`).
- `KeyEvent { keycode: u16, pressed: bool, modifiers: KeyModifiers }` (`lib.rs:249`). No device.
- macOS tap mask already has left, right and other mouse down/up, scroll, key down/up,
  flags changed (`macos.rs:281-298`). OS button 0..4 maps to LeftClick, RightClick,
  MiddleClick, Back, Forward (`macos/translate.rs:20-28`).
- Suppression is allowed only when `source_is_remappable` (`lib.rs:239`: Logitech and
  not trackpad-like) and `ButtonId::is_os_hook_button` (`openlogi-core`
  `binding/button.rs:171`: Middle, Back, Forward).
- The agent gate is `button_source_may_remap` (`crates/openlogi-agent-core/src/runtime/hook.rs:237-247`).
  On macOS it fails closed when the event has no device.
- Windows events always have `device: None` (`windows/hook.rs:459`). Linux grabs only
  vendor `0x046D` (`linux.rs:205-240`).

Bindings and timing:
- `Config` (`openlogi-core` `config.rs:136`): `devices`, `keyboard: KeyboardConfig`, `apps`.
- `DeviceConfig` (`config/device.rs:214`): `bindings: BTreeMap<ButtonId, Binding>`,
  `per_app_bindings: BTreeMap<String, BTreeMap<ButtonId, PerAppBinding>>`.
- `Binding` (`binding/value.rs:244`): `Single, Gesture, LongPress, WheelHold, AppSwitcher`.
- Long press exists: 500 ms default, `hold_ms` 200..=3000; state machine in
  `agent-core/src/runtime/button.rs` (`PressBehavior::new` 205, `fire_long` 335,
  `due_long_presses` 518). So "hold Back" needs no new timing code.
- Mouse path: `handle_button` (`runtime/hook.rs:290`) reads `HookMaps::press_binding`
  (`runtime/hook.rs:75`). Maps are built by `hook_maps_for(key)` (`orchestrator.rs:875`)
  for the selected device. With no device, only defaults apply (`core bindings.rs:46-60`).
- Keyboard path exists: `KeyboardConfig { bindings: BTreeMap<KeyTrigger, Action> }`
  (`config/key_trigger.rs:127-131`), `KeyTrigger { keycode: u16, modifiers }`
  (`key_trigger.rs:49`), dispatched in `handle_key` (`runtime/hook.rs:476`). Trigger
  names are limited to `esc`, `f1`..`f19`.
- No double-press and no mouse chord exist today.
- The hook starts on macOS whenever Accessibility is granted and
  `capture_mouse_events` is on (`openlogi-agent` `lifecycle.rs:615, 649`). No Logitech
  device is required.
- Bindings do not travel over IPC. They reach the agent through `config.toml` and the
  `reload_config` RPC. `PROTOCOL_VERSION` is 45. **This plan needs no IPC change. If
  you think you need one, STOP and write it under Open problems.**

GUI and CLI:
- Zero devices shows `home::device_empty_state` (`openlogi-desktop/src/app/home.rs:780`).
- Mouse mapping screen: `openlogi-desktop/src/features/mouse/{view,inspector,hotspots}.rs`.
- CLI: `openlogi config bindings list|set|clear --device <key> [--app <app>]`
  (`openlogi-cli/src/cmd/config/bindings.rs`).

Before each phase, open the files named above and confirm the line still says what
this section says. If it does not, trust the code and note the difference under Open
problems.

## 2. Design decisions (do not re-decide)

1. **Off by default.** One switch: `generic_mouse.enabled`. With it off, behaviour is
   byte-for-byte what it is today. A user's other mouse must never change behaviour
   without them asking.
2. **One owner for "which bindings apply to this event".** A single pure function in
   `openlogi-core` decides the source class. Nobody else compares vendor ids.
3. **Identified Logitech devices are untouched.** Generic bindings apply only to
   sources OpenLogi has no device config path for.
4. **Never the trackpad, never Apple pointing devices.** Vendor `0x05AC` and `0x004C`
   and anything the existing trackpad-like check matches are always passed through.
5. **Only Middle, Back, Forward are remappable alone.** Left and right take part only
   in the chord. This keeps `ButtonId::is_os_hook_button` as it is.
6. **Chord without delay.** The first button of a chord passes through as normal. Only
   the second button is swallowed. No click is ever delayed or replayed.
7. **Keyboard shortcuts need a modifier.** A non-function key needs Cmd, Ctrl or Alt
   (Shift alone is not enough), so typing can never be swallowed.
8. **Unattributed events on macOS stay fail-closed.** `device: None` on macOS is
   passed through, as today.

## 3. Phase 1 — Pin today's behaviour (tests only)

Purpose: prove later phases change nothing when the switch is off.

1. In `crates/openlogi-agent-core/src/runtime/hook/tests.rs`, add characterization
   tests (use the existing `test_dispatcher`, `hook_press` helpers) for
   `button_source_may_remap` and `handle_button`:
   - Logitech source + bound Middle → `Suppress`.
   - Non-Logitech source (`vendor_id: 0x1234`) + bound Middle → `PassThrough`.
   - Apple source (`0x05AC`) → `PassThrough`.
   - `device: None` → whatever the code does today on this OS (assert it, with a
     comment naming the OS).
   - LeftClick and RightClick → always `PassThrough`.
2. Run `cargo test -p openlogi-agent-core hook`. All green before continuing.

Commit: `test(agent): pin button source policy before generic input`.

## 4. Phase 2 — Config model (core only)

File: new `crates/openlogi-core/src/config/generic.rs`, re-exported next to
`DeviceConfig`.

```rust
/// Bindings for pointing devices OpenLogi cannot identify.
pub struct GenericMouseConfig {
    /// Master switch. Default false.
    pub enabled: bool,
    /// Global bindings. Keys are limited to `ButtonId::is_os_hook_button` ids.
    pub bindings: BTreeMap<ButtonId, Binding>,
    /// Per-app bindings, same app-key format as `DeviceConfig::per_app_bindings`.
    pub per_app_bindings: BTreeMap<String, BTreeMap<ButtonId, PerAppBinding>>,
    /// Two-button chords.
    pub chords: BTreeMap<MouseChord, Action>,
}

/// A two-button mouse chord.
pub enum MouseChord {
    /// Left and right pressed together, either order.
    LeftRight,
}
```

Rules:
- `Config` gains `generic_mouse: GenericMouseConfig` with `#[serde(default)]`, and
  `skip_serializing_if` when it equals the default, so untouched configs do not change
  on save. Check whether `Config` or `DeviceConfig` rides the bincode wire
  (`crates/openlogi-ipc/AGENTS.md`). If it does, the new field goes **last** and you
  follow the append-only rule; STOP IF a wire golden changes for any released type.
- TOML shape:
  ```toml
  [generic_mouse]
  enabled = true
  [generic_mouse.bindings]
  middle_click = "..."        # same value syntax DeviceConfig uses
  [generic_mouse.chords]
  left_right = "..."
  ```
  Use the exact serialized names `ButtonId` and `Binding` already use; do not invent a
  second spelling.
- Validation (same place `DeviceConfig` is validated): reject a binding whose
  `ButtonId` is not `is_os_hook_button`; reject `Binding::Gesture` and
  `Binding::WheelHold` (they need HID++). Allowed: `Single`, `LongPress`, `AppSwitcher`.
- Reuse the existing per-app resolution function for `per_app_bindings`. Do not write
  a second resolver; if the existing one takes `&DeviceConfig`, change it to take the
  two maps it needs and call it from both sites.

Tests (in core): TOML round trip; default config serializes without a
`[generic_mouse]` table; each validation rejection; an old config without the table
loads.

Commit: `feat(core): generic mouse config with bindings and chords`.

## 5. Phase 3 — Source policy and dispatch (hook, agent-core)

### 5.1 One policy owner

In `openlogi-core` (next to `ButtonId`), add:

```rust
/// Which binding set an input source uses.
pub enum SourceClass {
    /// A Logitech pointing device: the selected device's bindings (today's path).
    Logitech,
    /// Any other real mouse: the generic bindings, when enabled.
    Generic,
    /// Trackpads, Apple pointing devices, unknown sources: never remapped.
    Untouchable,
}
```

and one pure function that takes vendor id, the existing trackpad-like signal and
"is there a device at all", and returns `SourceClass`. Move the vendor constant and
the trackpad check so `openlogi_hook::source_is_remappable` and
`button_source_may_remap` both call this function instead of holding their own
comparison. If `openlogi-hook` cannot depend on the place you chose, put the function
where both can reach it (the hook already uses `ButtonId` from core).

Guard: add an ast-grep rule beside the owner that fails on a literal `0x046D`/`0x046d`
vendor comparison outside the owner (follow `.agents/rules/ci.md#ast-grep-rules`).
STOP IF existing code has many such comparisons in other crates (device enumeration
is a different decision; scope the rule to `openlogi-hook` and
`openlogi-agent-core/src/runtime`).

Decision table (write it as one table-driven test):

| Source | generic off | generic on |
|---|---|---|
| Logitech, device selected and enabled | device bindings | device bindings |
| Logitech, no selected device / no match | defaults (today) | generic bindings |
| Other vendor, real mouse | pass through | generic bindings |
| Apple vendor or trackpad-like | pass through | pass through |
| No device info, macOS | pass through | pass through |
| No device info, other OS | today's behaviour | today's behaviour |

### 5.2 Dispatch

- `HookMaps` gains the generic maps (press bindings, per-app, chords) built from
  `GenericMouseConfig` in the same place `hook_maps_for` builds device maps. Rebuilt on
  `reload_config`, like the device maps.
- `handle_button` picks the map by `SourceClass`, then runs the **same** dispatcher
  path (`try_hook_button_down`), so `LongPress` and `AppSwitcher` work with no new
  timing code. Press/release pairing must hold: a release is suppressed exactly when
  its press was (see the existing test `fail_open_press_pairs_release`).
- The hook callback rules still apply: no blocking, no panic, `try_read`/`try_lock`,
  fail open (pass through) when a lock is busy.

Tests (agent-core `runtime/hook/tests.rs`):
- every row of the decision table;
- generic Middle `Single` → action queued, press and release suppressed;
- generic Back `LongPress` → short action on quick release, long action after the
  threshold, never both (model on
  `threshold_fires_long_once_and_suppresses_short_on_release`);
- generic `AppSwitcher` binding on Middle opens the switcher path;
- per-app generic binding wins over the global one for that frontmost app;
- with `enabled = false`, all Phase 1 tests still pass unchanged.

### 5.3 Guidance

`crates/openlogi-hook/AGENTS.md` says to suppress only Logitech sources. The
maintainer asked for this feature, so update that one rule to: "Suppress only sources
`SourceClass` allows: Logitech always, other real mice only when
`generic_mouse.enabled`; never trackpads or Apple pointing devices." Separate commit:
`docs(hook): source policy allows opted-in generic mice`.

Commits: `refactor(hook): single owner for input source class`,
`feat(agent): dispatch generic mouse bindings`.

## 6. Phase 4 — Left + right chord

Design (decision 6): zero added latency.

State, per hook runtime: which of Left/Right is currently down, and when it went down.

- First button down: `PassThrough`, record time.
- Second button down within `CHORD_WINDOW` (constant, 150 ms, in core next to
  `LONG_PRESS_THRESHOLD`) while the first is still down, source class `Generic` (or
  Logitech with generic enabled), and a `LeftRight` chord is bound: fire the action,
  return `Suppress`, remember to suppress that button's release.
- Everything else: `PassThrough`.
- The first button's release always passes through.
- Stale state: clear after `CaptureInterrupted` and when the first press is older than
  the existing hold-staleness limit (`runtime/hook.rs:115`).

Known cost, to document in the GUI hint and the guide: the first click still reaches
the app under the pointer.

Tests: left then right inside the window fires once and suppresses only the right
press and right release; right then left the same, mirrored; outside the window
nothing fires and nothing is suppressed; no chord bound → nothing suppressed; drag
(left held 2 s, then right) → no chord; `CaptureInterrupted` clears the state.

STOP IF the chord needs Left/Right to be delayed or replayed to work. Do not build
that; write what you saw under Open problems.

Commit: `feat(agent): left+right mouse chord for generic input`.

## 7. Phase 5 — Keyboard shortcuts with any key (macOS)

Today `KeyTrigger` names cover only `esc` and `f1`..`f19`.

1. Read `config/key_trigger.rs` and `binding/key_combo.rs`. `KeyCombo` already has
   key names and modifier parsing for actions. Reuse its key-name table for
   `KeyTrigger` naming; do not write a second table. `KeyTrigger` stores a macOS
   keycode and `KeyCombo` a HID usage, so add one conversion function at the owner of
   that table (there may already be one in `openlogi-inject`; if it lives there, move
   the pure table to core and consume it from both).
2. Accept names such as `cmd+shift+k`, `ctrl+alt+space`, `f13`.
3. Validation (decision 7): a non-function key with no Cmd, Ctrl or Alt is rejected
   with a clear error.
4. `handle_key` already dispatches; confirm it suppresses both key down and key up of
   a matched trigger and ignores auto-repeat for firing (fire once per press).
5. Windows keeps translating only Esc and F1–F19; Linux captures no keys. Other keys
   in config are simply never matched there. Do not extend those backends.

Tests: parse/format round trip for 10 representative triggers; the modifier rule;
`handle_key` fires once on down, suppresses down and up, passes unrelated keys; a
repeat does not fire twice.

STOP IF the two key tables cannot be unified without touching `openlogi-inject`
platform code. Then keep function keys plus letters, digits and space through a small
core table, and note it.

Commit: `feat(core): keyboard triggers accept any key with a modifier`.

## 8. Phase 6 — CLI, agent skill, GUI

### 8.1 CLI (`crates/openlogi-cli/src/cmd/config/`)

- `openlogi config bindings … --generic` as an alternative to `--device <key>`
  (mutually exclusive, clap `conflicts_with`). `list`, `set`, `clear` work as for a
  device, including `--app`.
- `openlogi config generic enable|disable|status`.
- `openlogi config chord set left-right <action>` and `chord clear left-right`.
- If no CLI exists for `[keyboard.bindings]`, add
  `openlogi config keyboard list|set <trigger> <action>|clear <trigger>`.
- Each writes `config.toml` and asks the agent to reload, exactly as `bindings set`
  does today. Tests modelled on `cmd/config/tests.rs`.

### 8.2 Agent skill

Extend `crates/openlogi-core/assets/agent-skill/SKILL.md` with a short "Any mouse and
keyboard shortcuts" section: the commands above, the off-by-default switch, the chord
caveat, and the modifier rule.

### 8.3 GUI (`crates/openlogi-desktop`)

Keep it small and form-based; no device picture.

- New page `features/generic_input/` reachable from (a) the device list as an entry
  "Any mouse" shown below real devices, and (b) a button on
  `home::device_empty_state` ("Use a mouse from another brand").
- Page content, top to bottom:
  1. Switch "Use these buttons on any mouse" (`generic_mouse.enabled`) with one line
     of hint: applies to mice OpenLogi does not recognise; never the trackpad.
  2. Rows: Middle button, Back button, Forward button. Each row: the existing action
     picker used by the mouse inspector (reuse it; do not copy it), plus a
     "When held" picker that turns the binding into `LongPress`.
  3. Row: "Left and right together" with the action picker and the caveat hint.
  4. Section "Keyboard shortcuts": list of trigger → action, Add and Remove. For Add,
     use the existing `shortcut_editor` text box
     (`features/action_ring/editor.rs`) to type `cmd+shift+k`. Another plan
     (`docs/PLAN-app-switcher-v2.md`, Phase 5) builds a real key-capture control; do
     not build one here.
- Save through the same config-save path the mouse inspector uses. **Do not edit
  `crates/openlogi-desktop/src/state/settings.rs`, `runtime.rs`, or
  `platform/registration*`**: they hold someone else's uncommitted work. Put new state
  in a new file under `state/`.
- Locale keys: add to all 25 `crates/openlogi-ui/locales/*.toml` at the same position
  (English text in every file is acceptable; see `.agents/rules/i18n.md`).
- Tests: one `#[gpui::test]` that renders the page with a default config and with a
  filled config (model: `gallery_renders_without_application_state`).

Commits: `feat(cli): generic mouse, chord and keyboard binding commands`,
`docs(skill): any-mouse and keyboard shortcut commands`,
`feat(gui): Any mouse page with buttons, chord and keyboard shortcuts`.

## 9. Not in this plan

- Linux: grabbing non-Logitech evdev mice, and key capture.
- Windows: keys beyond Esc and F1–F19.
- Different bindings per generic mouse (the OS merges them; one shared set).
- Double-click triggers; chords other than left+right; scroll-based triggers.
- Remapping Left or Right alone.
- DPI, SmartShift, battery for generic devices.
- A recorded-key capture control (owned by the switcher v2 plan).

Linux and Windows code must still compile and behave as before. You cannot run them
here: keep every change in those backends to calling the new policy owner with the
values they already have, and say in the final report that CI is the only check.

## 10. Verify (every phase)

- Inner loop: the focused test only, e.g. `cargo test -p openlogi-agent-core hook`.
- When the phase is stable: `cargo fmt --check`, the crate's tests, and
  `cargo clippy -p <crate> --all-targets -- -D warnings` once per changed crate.
- If `cargo` is not found, try `direnv exec . cargo …`.
- Repo rules that bite: no `unwrap`/`expect` outside tests; `#[expect(.., reason)]`
  not `#[allow]`; rustdoc on every pub item; no bool mode parameters.
- Commits: conventional, small, English. Follow the attribution rule of the session
  you run in.
- A physical button press cannot be tested by you. Do not claim on-device behaviour.
  The final report lists what only the user can try: middle tap, hold Back, left+right,
  and one keyboard shortcut, each with the switch on and off.

## 11. Done means

- [ ] Phase 1 characterization tests exist and pass unchanged at the end.
- [ ] With `generic_mouse.enabled = false`, no behaviour differs from before.
- [ ] Decision table test covers all six rows, both columns.
- [ ] Middle / Back / Forward on a non-Logitech source run Single, LongPress and
      AppSwitcher bindings (tests).
- [ ] Left+right chord fires once, delays nothing (tests).
- [ ] Keyboard trigger with any key + modifier works; bare keys rejected (tests).
- [ ] CLI commands and skill text exist; CLI tests pass.
- [ ] "Any mouse" page renders (GPUI test) and saves config.
- [ ] `cargo fmt --check`, tests and clippy pass for every changed crate.
- [ ] No IPC change; the five foreign-edited desktop files untouched.

## Open problems

(The implementer writes here when a STOP IF happens: phase, what was tried, what was seen.)
