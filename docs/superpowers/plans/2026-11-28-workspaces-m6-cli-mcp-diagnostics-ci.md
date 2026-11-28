# M6: Full CLI Parity, Unified `openlogi mcp` Server, Diagnostics, Debug Harness, i18n & Full CI Gate — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Complete full `openlogi workspace` CLI parity, ship a **unified `openlogi mcp` JSON-RPC 2.0 server** (covering Devices, Workspaces, Clipboard, and Config together as one native OpenLogi AI surface) with one-click Claude Code / Claude Desktop connect in `Settings → AI Agent`, integrate `SkyLightHealth` / redacted diagnostics export / `DebugTestRunner` natively into `Settings → Diagnostics` and `openlogi diag`, verify 25-locale i18n parity, enforce `ast-grep` guards, and pass the full workspace CI gate.

**Architecture:** `openlogi-workspaces-core::mcp` implements the pure JSON-RPC 2.0 (`2025-06-18`) MCP protocol, machine-readable command schema, and `confirm: true` safety gate across all registered OpenLogi CLI tools. `openlogi-cli` finishes all `openlogi workspace` subcommands and adds top-level `openlogi mcp`. `openlogi-workspaces` provides `DebugTestRunner`, redacted `BugReportCollector`, and non-destructive `AgentInstaller` (Claude Code `~/.claude.json` & Claude Desktop `claude_desktop_config.json`). `openlogi-desktop` unifies MCP Connect inside `settings/ai_agent.rs` and `SkyLightHealth` + Diagnostics bundle + gated Debug Runner inside `settings/diagnostics.rs`.

**Tech Stack:** Rust edition 2024, `openlogi-workspaces-core`, `openlogi-workspaces`, `openlogi-cli`, `openlogi-ipc`, `openlogi-desktop`, `serde_json`, `clap`, `ast-grep`.

**Spec:** [2026-11-28-native-workspaces-design.md](../specs/2026-11-28-native-workspaces-design.md)

## Global Constraints

- `openlogi mcp` MUST enforce `confirm: true` on every tool where `touches_windows == true` or `--yes` is required, rejecting unconfirmed calls with an actionable message before invoking any mutation.
- `BugReportCollector` MUST scrub `$HOME` paths, exclude clipboard contents/secrets, and never touch the network unless `--submit` is passed explicitly.
- `openlogi workspace debug run` MUST require `--yes` (rearranges real desktop windows; exit 2 without `--yes`).
- Every consolidation ships its `ast-grep` rule registered in `sgconfig.yml`.
- Final gate MUST pass the full local tier from `.agents/rules/ci.md`: `RUSTFLAGS="-D warnings"`, `cargo fmt --all -- --check`, `wasm32` checks, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, non-GUI `RUSTDOCFLAGS="-D warnings" cargo doc`, and `cargo xtask ci ast-grep`.

## Review Focus

1. **AI agent rearranging desktop or mutating device/backup state without consent via MCP:** Any MCP call to window-moving or destructive tools (`workspace_run`, `workspace_capture`, `workspace_debug_run`, `workspace_backup_restore`, `workspace_profile_delete`, `workspace_windows_limits` with `--probe`) without `confirm: true` must fail closed before executing — pinned by Task 1's confirmation-gate tests.
2. **Claude Code / Claude Desktop MCP setup clobbering existing user MCP servers:** `AgentInstaller` must preserve every unrelated JSON key and MCP server verbatim, write atomically, and support clean disconnect — pinned by Task 2's non-destructive JSON merge tests.
3. **Diagnostics zip leaking `$HOME` username, clipboard history, or tokens:** `BugReportCollector` must redact `$HOME` and never include clipboard storage — pinned by Task 2's redaction unit test.
4. **Locale key drift across 25 `openlogi-ui/locales/*.toml` files breaking i18n checks:** Every new UI key across M0–M6 must exist in all 25 locale files — pinned by Task 4's i18n audit.
5. **macOS FFI leaks or missing `.agents/rules/objc-ffi.md` inventory entries:** Every `crates/openlogi-workspaces/src/macos/*.rs` file must be tracked in `objc-ffi.md` and pass a macOS `leaks` check — pinned by Task 4's hygiene & CI audit.

---

## File Structure

| Action | Path | Responsibility |
|---|---|---|
| Create | `crates/openlogi-workspaces-core/src/{cli_schema,mcp}.rs` | Unified OpenLogi tool schema registry (Devices, Workspaces, Clipboard, Config), `agent_guide`, and JSON-RPC 2.0 `McpServer` (`2025-06-18`) with `confirm: true` gate |
| Create | `crates/openlogi-workspaces/src/{debug,bug_report,agent_installer}.rs` | `DebugTestRunner` (fixtures, scramble, verify rules, NDJSON + `debug-run.json`), redacted `BugReportCollector`, non-destructive Claude Code / Claude Desktop MCP config installer |
| Create | `crates/openlogi-cli/src/cmd/mcp.rs`, `src/cmd/workspace/{layouts,rules,hotkeys,backup,virtual_ws,debug,report,profile_edit}.rs` | Unified `openlogi mcp` stdio command + complete `openlogi workspace` subcommand parity |
| Modify | `crates/openlogi-cli/src/cmd.rs`, `src/cmd/workspace.rs`, `crates/openlogi-core/src/agent_skill.rs` | Register `Command::Mcp`; update OpenLogi's built-in AI Agent skill text to cover Workspaces & `openlogi mcp` |
| Modify | `crates/openlogi-ipc/src/ipc.rs`, `tests/wire_format.rs`, `crates/openlogi-agent/src/server.rs`, `src/bin/mock_agent.rs` | Append `workspace_debug_list`, `workspace_debug_run`, `workspace_debug_results`, `workspace_bug_report` (v45) |
| Modify | `crates/openlogi-desktop/src/windows/settings/{ai_agent,diagnostics}.rs`, `src/services/ipc.rs` | Add one-click **Connect OpenLogi MCP** (Claude Code & Claude Desktop) in `AI Agent`; add `SkyLightHealth`, Diagnostics Zip export, and `debugMode`-gated Debug Runner in `Diagnostics` |
| Create | `crates/openlogi-workspaces/.ast-grep/rules/{workspaces-no-direct-os-in-ui,workspaces-no-cgwindow-name}.yml` | Enforce pure-IPC UI boundary and Screen Recording safety |
| Modify | `sgconfig.yml`, `.agents/rules/objc-ffi.md`, `crates/openlogi-ui/locales/*.toml`, `docs/CONFIGURATION.md`, `docs/USAGE.md` | Register ast-grep rules, finalize FFI table, align 25 locales, document `[workspaces]` config, `openlogi workspace`, and `openlogi mcp` |

---

### Task 1: Unified OpenLogi Command Schema & JSON-RPC 2.0 `McpServer` (`openlogi-workspaces-core`)

**Files:**
- Create: `crates/openlogi-workspaces-core/src/{cli_schema,mcp}.rs`
- Modify: `crates/openlogi-workspaces-core/src/lib.rs`
- Test: `crates/openlogi-workspaces-core/src/mcp/tests.rs`

**Interfaces:**
- `CommandSpec { path, summary, mutates, touches_windows, args, options }`, `ALL_OPENLOGI_MCP_COMMANDS` (covering `list`, `config`, `clipboard`, and all `workspace` subcommands).
- `McpServer::handle_line(&str) -> Option<String>` supporting `initialize` (`protocolVersion: "2025-06-18"`), `notifications/initialized`, `tools/list`, `tools/call` (enforcing `confirm: true` on `touches_windows` / `--yes` commands, returning `agent_guide`).

- [ ] **Step 1: Write failing tests verifying `initialize`, `tools/list` (includes devices, clipboard, and workspace tools + `agent_guide`), unconfirmed `workspace_run` refusal (`isError: true`, runner not invoked), confirmed `workspace_run` dispatch, and read-only `workspace_profile_list` without `confirm`**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces-core mcp`
Expected: FAIL.

- [ ] **Step 3: Implement `cli_schema.rs` and `mcp.rs`**

- [ ] **Step 4: Run native + `wasm32` checks**

Run: `cargo test -p openlogi-workspaces-core && cargo check -p openlogi-workspaces-core --target wasm32-unknown-unknown`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces-core
git commit -m "feat(workspaces-core): add unified OpenLogi MCP server protocol and schema with confirmation gate"
```

---

### Task 2: `DebugTestRunner`, Redacted `BugReportCollector` & Claude MCP Installer (`openlogi-workspaces`)

**Files:**
- Create: `crates/openlogi-workspaces/src/{debug,bug_report,agent_installer}.rs`
- Modify: `crates/openlogi-workspaces/src/{lib,engine}.rs`
- Test: `crates/openlogi-workspaces/src/{debug,bug_report,agent_installer}/tests.rs`

**Interfaces:**
- `DebugTestRunner`: `list_scenarios()`, `run(scenario, on_event)` (writes `<data_dir>/workspaces/debug-run.json`), `last_results()`.
- `BugReportCollector::collect(BugReportRequest) -> Result<BugReportOutput, WorkspaceError>` (redacts `$HOME`, omits clipboard store & secrets).
- `agent_installer::{probe_targets, connect, disconnect}` managing the `"openlogi"` MCP server entry (`command: "<openlogi-cli>", args: ["mcp"]`) inside Claude Code (`~/.claude.json`) and Claude Desktop (`~/Library/Application Support/Claude/claude_desktop_config.json`) via atomic non-destructive JSON merge.

- [ ] **Step 1: Write failing tests for `BugReportCollector` redaction, `agent_installer` non-destructive merge/disconnect, and `DebugTestRunner` fake-platform scenario execution**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-workspaces debug bug_report agent_installer`
Expected: FAIL.

- [ ] **Step 3: Implement `debug.rs`, `bug_report.rs`, and `agent_installer.rs`**

- [ ] **Step 4: Run tests and clippy**

Run: `cargo test -p openlogi-workspaces && cargo clippy -p openlogi-workspaces --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces
git commit -m "feat(workspaces): add DebugTestRunner, redacted BugReportCollector, and Claude MCP installer"
```

---

### Task 3: Full `openlogi workspace` CLI, Unified `openlogi mcp` & Desktop AI/Diagnostics Integration

**Files:**
- Create: `crates/openlogi-cli/src/cmd/mcp.rs`, `src/cmd/workspace/{layouts,rules,hotkeys,backup,virtual_ws,debug,report,profile_edit}.rs`
- Modify: `crates/openlogi-cli/src/cmd.rs`, `src/cmd/workspace.rs`, `crates/openlogi-core/src/agent_skill.rs`
- Modify: `crates/openlogi-ipc/src/ipc.rs`, `tests/wire_format.rs`, `crates/openlogi-agent/src/server.rs`, `src/bin/mock_agent.rs`
- Modify: `crates/openlogi-desktop/src/windows/settings/{ai_agent,diagnostics}.rs`, `src/services/ipc.rs`
- Test: `crates/openlogi-cli/src/cmd/workspace/tests.rs`, `crates/openlogi-desktop/src/windows/tests.rs`

**Interfaces:**
- Completes all remaining `openlogi workspace` subcommands (`profile desktop|window|zone|grid|auto-layout|launch-order`, `layouts ...`, `snap`, `size`, `move-display`, `rules ...`, `hotkeys ...`, `backup ...`, `virtual ...`, `debug list|run --yes|results`, `report`, `schema`, `agent-guide`) and adds top-level `openlogi mcp`.
- Updates `openlogi-core::agent_skill` markdown to include `openlogi workspace` and `openlogi mcp`.
- `settings/ai_agent.rs` adds **OpenLogi MCP Server** section (one-click Connect / Disconnect for Claude Code & Claude Desktop, background I/O).
- `settings/diagnostics.rs` adds **SkyLight Health**, **Export Diagnostics Bundle**, and `debugMode`-gated **Workspace Debug Runner**.

- [ ] **Step 1: Write failing tests for CLI argument parsing, `openlogi mcp` stdio JSON-RPC handshake + unconfirmed refusal, and `wire_format` goldens**

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p openlogi-cli workspace && cargo test -p openlogi-ipc --test wire_format`
Expected: FAIL.

- [ ] **Step 3: Implement all CLI subcommands, `openlogi mcp`, the 4 debug/report IPC RPCs (v45), updated `agent_skill`, and `ai_agent.rs` + `diagnostics.rs` UI**

- [ ] **Step 4: Run CLI, IPC, agent, and desktop tests + clippy**

Run: `cargo test -p openlogi-cli -p openlogi-ipc -p openlogi-agent -p openlogi-desktop && cargo clippy -p openlogi-cli -p openlogi-desktop --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-cli crates/openlogi-core/src/agent_skill.rs crates/openlogi-ipc crates/openlogi-agent crates/openlogi-desktop
git commit -m "feat(cli,gui): complete openlogi workspace CLI, unified openlogi mcp, and AI/Diagnostics settings"
```

---

### Task 4: `ast-grep` Guards, 25-Locale i18n Parity, Docs & Full Workspace CI Gate

**Files:**
- Create: `crates/openlogi-workspaces/.ast-grep/rules/workspaces-no-direct-os-in-ui.yml`, `workspaces-no-cgwindow-name.yml`
- Modify: `sgconfig.yml`, `.agents/rules/objc-ffi.md`, `crates/openlogi-ui/locales/*.toml`, `docs/CONFIGURATION.md`, `docs/USAGE.md`

**Interfaces:**
- `workspaces-no-direct-os-in-ui.yml`: fails CI if `openlogi_workspaces::` is referenced under `crates/openlogi-desktop/` or `crates/openlogi-overlay/`.
- `workspaces-no-cgwindow-name.yml`: fails CI if `kCGWindowName` appears under `crates/openlogi-workspaces/`.

- [ ] **Step 1: Add both `ast-grep` rules, register `crates/openlogi-workspaces/.ast-grep/rules` in `sgconfig.yml`, and verify `cargo xtask ci ast-grep` passes (plus negative-fixture smoke check)**

- [ ] **Step 2: Audit all 25 `crates/openlogi-ui/locales/*.toml` files, `.agents/rules/objc-ffi.md`, `docs/CONFIGURATION.md`, and `docs/USAGE.md`**

- [ ] **Step 3: Run the complete workspace local CI gate**

```sh
export RUSTFLAGS="-D warnings"
cargo fmt --all -- --check
cargo check -p openlogi-core --no-default-features --target wasm32-unknown-unknown
cargo check -p openlogi-workspaces-core --target wasm32-unknown-unknown
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items \
  --exclude openlogi-ui --exclude openlogi-desktop --exclude openlogi-overlay --exclude openlogi-agent
cargo xtask ci ast-grep
```
Expected: ALL commands exit 0 with zero warnings.

- [ ] **Step 4: macOS live dev-bundle smoke & FFI memory hygiene check**

Run `cargo run -p openlogi-desktop` and confirm:
- Unified Main Window switches cleanly across `Devices | Workspaces | Switcher | Clipboard` at `1240×780` and `960×640`.
- Workspace Studio View/Edit/Compare/Preview/Layouts, App Switcher `RowKind::Workspaces` + `Widget::Workspace`, Actions Ring & mouse gesture window snapping, Option-drag click-through Snap HUD in `openlogi-overlay`, live hotkey reload, `openlogi workspace status --json`, and `openlogi mcp` handshake all succeed.
- Run `leaks openlogi-agent` after sustained scan/snap/restore activity to confirm flat `CFString`/`NSString`/`AXUIElement` counts.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-workspaces/.ast-grep sgconfig.yml .agents/rules/objc-ffi.md crates/openlogi-ui/locales docs/CONFIGURATION.md docs/USAGE.md
git commit -m "chore(workspaces): add ast-grep guards, complete i18n/docs, and pass full workspace CI gate"
```
