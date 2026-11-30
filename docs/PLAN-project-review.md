# OpenLogi project review — executable plan

Status: findings from a read-only review (no code changed). Each task is written so a
cheap agent can run it alone: the file, the line, the change, and how to verify it.
Some lines belong to files with uncommitted user work (marked **WIP**). Do those last,
and re-read the file before editing.

Ground rules for every task:
- Read `AGENTS.md` and the crate's `AGENTS.md` first.
- Keep commits small. Conventional commit style: `type(scope): imperative lowercase`.
- Verify with the narrowest command first: `cargo check -p <crate>`, then
  `cargo test -p <crate> <filter>`. Clippy only once per changed crate at the end.
- Do not change behavior in a "structure" task. Those are pure moves.

## A. Bugs (fix first)

**A1. Overlay: failed window update leaves an untracked window** — WIP
- File: `crates/openlogi-overlay/src/desktop_switch.rs:498-519`.
- Problem: when `view.update` fails, `updated` is false, so `reused` becomes false, but
  the `else` branch that parks or closes the view never runs. The old window stays on
  screen and a second one opens.
- Change: after the `if updated { ... }` block, add `else { park_or_close(cx, &view); }`.
- Verify: `cargo check -p openlogi-overlay`; `cargo test -p openlogi-overlay`.

**A2. Overlay: discarded send results on Activate/Cancel**
- File: `crates/openlogi-overlay/src/ring.rs:161, 215, 278, 331`.
- Problem: `Result` from the command send is dropped, and the window is dismissed
  anyway. A closed channel loses the user's choice with no log.
- Change: `if let Err(e) = tx.send(..) { tracing::warn!(?e, "...") }` at each site.

**A3. Overlay: discarded window close results**
- Files: `desktop_switch.rs:456, 511, 569`; `lock_key.rs:102, 118`;
  `app_switcher.rs:387, 406, 454`; `notice.rs:262, 270`.
- Change: replace `let _ = view.update(... remove_window())` with a shared
  `close_window` helper in `openlogi-ui` that logs at `debug!` on error.

**A4. Device layer: unbounded retry on persistent read errors**
- File: `crates/openlogi-hidpp/src/channel.rs:823-829`.
- Problem: every `read_report` error is retried with no delay. A permanent error (for
  example revoked Input Monitoring) busy-spins one core and floods the log.
- Change: back off after consecutive errors (10 ms, doubling, cap 1 s), reset on
  success. Keep the disconnect path as is.
- Verify: `cargo test -p openlogi-hidpp`.

**A5. Device layer: out-of-range read length can panic**
- File: `crates/openlogi-hidpp/src/channel.rs:816-836`.
- Change: `let len = len.min(buf.len());` before `buf[..len]`.

**A6. Device layer: notification-flag restore is silent on failure**
- File: `crates/openlogi-device/src/pairing.rs:489-491`.
- Change: replace `let _ = ...` with a `warn!` that includes the error.

**A7. Device layer: SmartShift read errors become "unknown", which triggers a blind write**
- File: `crates/openlogi-device/src/write/smartshift.rs:546` (`.status().await.ok()`).
- Change: propagate `IoSuspended` and unreachable errors. Use "unknown" only for an
  unsupported-feature result.
- Verify: add a test where the status read returns `IoSuspended` and the write is not sent.

**A8. Agent: lock poisoning silently stops updates**
- Files: `crates/openlogi-agent-core/src/orchestrator.rs:408, 432, 541-546, 934-942, 1222-1224`;
  `crates/openlogi-agent-core/src/runtime.rs:289, 304, 324, 389, 403`.
- Problem: `if let Ok(..)` on a poisoned lock permanently stops DPI bookkeeping, receiver
  rescan, and hook-map updates. Other sites (`observable.rs:168`, `dpi.rs:100`,
  `action_ring.rs:308`) already recover.
- Change: one helper, `fn lock_or_recover<T>(m: &Mutex<T>) -> MutexGuard<'_, T>` using
  `unwrap_or_else(PoisonError::into_inner)`, used at all these sites. These are replaceable
  snapshots, so recovery is correct.

**A9. Windows: held key release looks up the key again**
- File: `crates/openlogi-inject/src/inject/windows.rs:410-445`.
- Problem: release calls `held_key` again, which can return `None` if the layout changed
  during the hold. A key pressed as X can then stay down. A warning is logged, so this is
  not silent.
- Change: store the `Key` emitted on press in the held state and replay that exact key on
  release. Retry a short Up send once (`send_inputs` at 448-468).
- Verify: `cargo test -p openlogi-inject`; Windows cross-check per `.agents/rules/cross-platform.md`.

**A10. Desktop: retry button does nothing when the IPC thread is gone** — WIP (`runtime.rs`)
- Files: `crates/openlogi-desktop/src/state/agent.rs:182-186`; `state.rs:353-359`;
  `runtime.rs:171`.
- Change: when `send_ipc` returns false, show a message and disable the button, or respawn
  the IPC thread.

**A11. Desktop: error message hidden when the read has failed**
- File: `crates/openlogi-desktop/src/features/keyboard/disable_keys.rs:189-198, 249`.
- Change: render `error` above the `load_content` match so it shows in every branch.

## B. Product flow and UI/UX

**B1. App-wide controls sit on every device page (high)**
- File: `crates/openlogi-desktop/src/app.rs:177-180` (`tabs_for` pushes `Switcher` on any
  mouse), plus the designer card in `app/detail.rs:889-947`.
- Problem: the comment says "The mouse page holds their settings". `.agents/rules/gui.md`
  says app-wide controls belong in Settings, not on a device page.
- Change: move the desktop switcher and designer panels to Settings, and keep a link on
  the device page. Follow the device-override pattern in gui.md if a device needs its own value.
- Verify: `cargo test -p openlogi-desktop`; check the screens with the mock agent
  (`cargo run -p openlogi-agent --bin openlogi-agent-mock`).

**B2. "Lighting" and "Light" tabs share one label** (medium)
- File: `crates/openlogi-desktop/src/app.rs:220`; card title at `app/detail.rs:952`.
- Change: add a separate locale key for the standalone light tab, in `locales/` (see
  `.agents/rules/i18n.md`).

**B3. "Delete device" disappears with no explanation** (low)
- File: `crates/openlogi-desktop/src/app/home.rs:384`; `locales/en.toml:143-146`.
- Change: show the item disabled with the reason "Disconnect to delete". Use one verb
  (Delete or Forget) across menu, dialog and code.

**B4. Two different status-line styles** (low)
- Files: `windows/add_device.rs:597` vs `ui/status.rs:20`.
- Change: reuse `ui::status::status_line` with a tone parameter.

**B5. Designer thumbnail is sample data with no label** (low)
- File: `app/detail.rs:913` (`SwitcherSources::sample()`).
- Change: caption it "sample data", or feed it live sources. Also use the shared typography
  helpers (`text_body`, `text_caption`) in `switcher_designer_card` (`app/detail.rs:917-947`),
  and move the "applies to all" caption under the heading.

**B6. Designer polls the agent every 2 s with no regard to visibility** (low)
- File: `windows/switcher_designer/sources.rs:16` (`POLL_EVERY`).
- Change: poll only while the window is visible or focused.

**B7. Device Disable Keys gate uses a different capability accessor** (low, check first)
- File: `app/detail.rs:1012-1015` reads `record.capabilities`; `app.rs:123-130` uses
  `capabilities_or_presumed()`.
- Change: use one accessor in both places, or document why they differ.

## C. Structure (pure moves, no behavior change)

Do each as its own commit. After each: `cargo check -p <crate>` and `cargo test -p <crate>`.

- **C1.** `crates/openlogi-agent-core/src/hardware.rs`: move the `mod tests` block (lines
  1597-2535) to `hardware/tests.rs`.
- **C2.** `crates/openlogi-agent-core/src/runtime.rs`: tests (about 1009-1643) to `runtime/tests.rs`.
- **C3.** `crates/openlogi-inject/src/inject.rs` tests (949-1446) to `inject/tests.rs`.
- **C4.** `crates/openlogi-agent/src/server.rs` tests (1223-1467) to `server/tests.rs`.
- **C5.** `crates/openlogi-device/src/inventory/events.rs` tests (838-1873) and
  `inventory/features.rs` tests (833-1728) to `events/tests.rs` and `features/tests.rs`.
- **C6.** `crates/openlogi-agent-core/src/orchestrator.rs` (2695 lines): split into
  `orchestrator/{dpi,settings,disable_keys,hook_maps,receiver}.rs`. Each owns its own
  state. Do one domain per commit, and start with the smallest.
- **C7.** `crates/openlogi-desktop/src/app/detail.rs` (1601 lines): one module per tab under
  `app/detail/`, with shared card helpers in one place.
- **C8.** `crates/openlogi-desktop/src/state/disable_keys.rs` (2430 lines): split into
  `state/disable_keys/{transaction,reload,reconcile}.rs`, and move tests to a sibling file.
- **C9.** `crates/openlogi-desktop/src/services/ipc.rs` (1430 lines): move `GuiUpdate` and the
  command enums to `services/ipc/updates.rs`.
- **C10.** `crates/openlogi-desktop/src/windows/switcher_designer/stage.rs:677-711`: extract a
  shared "Never show" item builder used by `item_menu` and `tile_menu`, and route it through `edit_with`.
- **C11.** `crates/openlogi-core/src/config/settings.rs` (1246 production lines): split into
  a `settings/` module directory.
- **C12.** `crates/openlogi-device/src/session/host_switch.rs` (1411 lines): move keyboard
  position logic (lines 532-613) to `host_switch/keyboard.rs`.
- **C13.** Overlay: `ring.rs`, `notice.rs`, `lock_key.rs`, `backlight.rs`, `app_switcher.rs`,
  and desktop each repeat the literal-vs-translated label logic. Add one
  `localized_label(&ActionRingPresentation)` helper in `openlogi-ui` and use it from each.

## D. Architecture and layering

**D1. `openlogi-device` touches the host (high)**
- File: `crates/openlogi-device/src/host_lock.rs:36-37` (`std::env::temp_dir()`), `53-100`
  (filesystem and flock).
- Violates `crates/openlogi-device/AGENTS.md` ("knows nothing about a host").
- Change: move the lock behind a trait method on `HidBackend`, implement it in
  `openlogi-hid`, and keep the phase decision in the device layer with a no-op fallback.
- Verify: the `wasm (portable crates)` CI job must still pass. Run `cargo xtask ci --list`.

**D2. Duplicate decision in DPI cycle** (medium)
- Files: `openlogi-agent-core/src/runtime.rs:289-415` and `orchestrator.rs:408, 432, 1222, 1744`.
- Change: give `DpiCycles` methods `write_requested`, `write_rejected`, `reconnected`, and
  have both callers use them.

**D3. Dead code**
- `crates/openlogi-hid/src/host.rs:298-312`: `persisted_enumerator()` and `enumerator()` have no callers. Delete them, or have the agent call `persisted_enumerator()` (see `openlogi-agent-core/src/hardware/context.rs:91-98`).
- `crates/openlogi-hidpp/src/receiver.rs:116-122`: `Receiver::name()` has no callers and disagrees with `openlogi-core/src/hid/route.rs:107-113`. Delete it.

**D4. Performance**
- Per-write round trip: `crates/openlogi-device/src/write/*.rs` calls `Device::new` (33 sites),
  which pings the device every time. Cache the resolved device per channel in the registry.
- Haptic cache is a single global: `openlogi-device/src/write/haptic.rs:197-241`. Key it per
  channel and remove the `.ok()` on the poisoned mutex.
- Listener clone per report: `openlogi-hidpp/src/channel.rs:834, 922`. Publish an
  `Arc<[_]>` snapshot, or skip the lock when the listener count is zero.
- Observer deep clones: `openlogi-agent-core/src/observable.rs:173-205` and
  `backlight_overlay.rs:70-75`. Store `Arc<AgentSnapshot>` in the watch channel.
- Switcher republishes on every mouse delta: `runtime/app_switcher.rs:51-63`. Publish
  only when selection, page or tab changes.

**D5. Process-global state**
- `openlogi-agent-core/src/runtime.rs:928` `BROWSER_NAV_LAST` static. Move into `ActionExecutor`.
- `openlogi-hidpp/src/feature/device_friendly_name.rs:54-124` and `device_type_and_name.rs:50-62`:
  decode UTF-8 once over concatenated bytes, not per 15-byte chunk.

## E. Docs

- `docs/USAGE.md` does not document `diag battery`, `wheel`, `onboard`, `sidetone`, `snapshot`,
  `camera`, `light`, `fixture`. Document them, or mark them internal (`openlogi-cli/src/cmd.rs:23-47`).
- `docs/USAGE.md:135` says `tunable_torque` is 1-100 or null; `openlogi-cli/src/cmd/config/schema.rs:387`
  accepts 0-100 with 0 meaning none. State the difference.
- `overlay/src/desktop_switch.rs:137`: remove the stale "until its module is wired in" comment.

## F. Suggested order

1. A1-A8, A11 (bugs, one commit each). 2. D1 with its CI check. 3. B1 (needs a design choice
first; ask the owner). 4. C1-C5 (mechanical). 5. C6-C12. 6. B2-B7, D2-D5, E.
A9 and A10 and everything marked WIP wait until the owner's uncommitted changes land.

## G. Not problems (checked)

- `openlogi-overlay` `Placement::AtPointer` `expect(dead_code)` is a Windows-only `cfg_attr`. Fine.
- `ShowingRing` drop logic in `openlogi-overlay/src/session.rs:70-80` is correct.
- IPC wire format: no append-only violation (`openlogi-ipc/src/ipc.rs:56, 814-823` is in released protocol 44).
- `hook/macos.rs:420-445` exits on a stuck callback on purpose.
- `lock().await` hits at `orchestrator.rs:497` and `backlight_overlay.rs:56-71` are false positives: guards drop before any await.

## H. Notes

- The desktop review agent ran one shell command that created and then deleted
  `/Users/ali/.cache_keys_tmp`. It no longer exists. No other writes were made.
- Haiku reviewer findings were verified line by line for A1, A9 (corrected: warning exists),
  D1, B1 and the lock-poisoning claim. Items not re-verified: C-series line counts, D4, B3-B7.
  Re-check those before editing.
