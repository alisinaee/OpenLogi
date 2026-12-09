# This fork

This repository (`alisinaee/OpenLogi`) is a fork of
[AprilNEA/OpenLogi](https://github.com/AprilNEA/OpenLogi). It carries
everything upstream ships plus a set of macOS-first productivity features.
`master` is the only branch; upstream is tracked as the `upstream` remote.

## What the fork adds

| Area | What it does | Where it is configured |
|---|---|---|
| App Switcher | A tile overlay opened from a mouse button: pinned, recent and most-used apps, live widgets (clock, CPU, memory, network, battery, now playing, volume, Persian calendar), pages, and a tile menu with app commands. A designer window edits its rows, pages and appearance. | `[app_settings.app_switcher_*]`, the Switcher tab and its designer window |
| Desktop Switcher | The thumb wheel's desktop presets show a Mission Control–style strip of desktops. | Switcher tab, `DesktopSwitcherSize` |
| Clipboard history | Encrypted, local-only clipboard history with pins, search, previews, "Recently used", and a panel on a hotkey or the `ClipboardHistory` action. | `[app_settings.clipboard]` |
| Workspaces | Workspace Studio: capture and restore window layouts, zones and snapping, window-size presets, auto layout, Launch Shortcuts, the Arrange HUD and a Live window menu. | `[app_settings.workspaces]`, the Workspaces tab |
| Buttons | Tap and hold actions with a per-button hold time, per-app long press, per-app DPI and per-app main-wheel speed. | Buttons tab |
| Camera | Field of view and Show Mode over the Logitech extension unit. | Camera tab, Lens group |
| CLI | `openlogi config` subcommands read and change every setting. | `openlogi config --help` |

The configuration keys are documented in [CONFIGURATION.md](CONFIGURATION.md).

## Keeping up with upstream

```sh
git fetch upstream
git merge upstream/master
```

Resolve conflicts with these rules, which the last merge followed:

- **IPC wire format.** `crates/openlogi-ipc/src/ipc.rs` is append-only. When
  both sides appended trait methods or enum variants, keep the fork's first
  and append upstream's after them, renumber upstream's `PROTOCOL_VERSION`
  history entries past the fork's, and bump `PROTOCOL_VERSION` and the
  golden in `crates/openlogi-ipc/tests/wire_format.rs` to match.
- **`Action` variants.** Upstream's new variants go before the fork's
  appended ones; config is TOML by name, so only the IPC encoding moves.
- **GUI toolkit.** Upstream uses `gpui-kit` (`gpui_kit::component`,
  `gpui_kit::base`, `gpui_kit::assets`). Port any fork code that still names
  `gpui_component`, `gpui_base` or `gpui_kit_assets`.
- **Feature code.** Prefer upstream's refactors in shared code, and keep the
  fork's feature code where the two rewrote the same screen.

### What the last merge did not take

The merge of upstream's 221 commits on 2026-12-09 kept the fork's mouse
binding editor (tap/hold, app switcher, per-app controls), so two upstream
GUI changes are not in it yet: the editor-mode refactor (#2477) and the
per-direction thumb-wheel picker (#2675, #1441). The agent and config support
for per-direction thumb-wheel bindings did merge; only the editor UI is
missing.

The upstream guards (`cargo xtask ci ast-grep`) now cover the fork's code
too, so it follows the same owners: overlay greys use
`openlogi_ui::color::neutral`, config writers save through `ConfigEdit`,
bespoke controls take `pressable_fill`, and the window actions live only in
`app::menu::install`. On compact detail navigation the tab keeps upstream's
single tooltip, and the Switcher designer's hover no longer brightens the
text of icon buttons: the press fill is the one hover state.

## Development notes

- Build and run as in [DEVELOPMENT.md](DEVELOPMENT.md). Without devenv, the
  macOS GUI needs `DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer`
  for GPUI's Metal shaders.
- Each dev rebuild re-signs the bundle. If launchd starts the old agent while
  the bundle is being rewritten, macOS kills it with a *Launch Constraint
  Violation* and writes an `openlogi-agent-*.ips` crash report. These are dev
  artifacts, not agent crashes; the dev runner restarts the agent.
- `rust-toolchain.toml` follows stable. Run `rustup update stable` when
  Clippy disagrees with CI: upstream drops lint suppressions as soon as a new
  Clippy stops needing them.
