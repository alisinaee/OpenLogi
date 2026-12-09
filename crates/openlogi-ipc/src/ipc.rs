//! tarpc service contract between the GUI (client) and the agent (server).
//!
//! tarpc generates the `AgentClient` and the `serve` glue from this trait. tarpc
//! is strict request/response — no server push — so anything the agent needs to
//! *tell* a client is shaped as a request the client leaves open, and the agent
//! holds it until there is something to say or its hold window elapses.
//! [`Agent::observe`] is that channel for state: it answers the moment the
//! agent's observable state changes, and answers with the whole of it, so a
//! client needs no subscription and no replay to converge. `next_pairing` and
//! `next_action_ring` are the same shape for their own streams.

use std::collections::BTreeMap;
use std::time::Duration;

use openlogi_core::app::ForegroundApp;
use openlogi_core::binding::{ActionRingIcon, ActionRingSize, ActionRingSlot};
use openlogi_core::clipboard::{
    ClearScope, ClipId, ClipSearchMode, ClipboardError, ClipboardPage, ClipboardPanelView,
    ClipboardPreviewData, ClipboardRuntimeStatus, CopyOnlyReason, MaccyImportError, PasteOutcome,
    PasteboardPermission,
};
use openlogi_core::config::{
    ConfigRevision, DesktopSwitcherSize, FlowPeerName, FlowPublicKey, Lighting,
};
use openlogi_core::desktop_schema::DesktopSchema;
use openlogi_core::device::{
    BatteryInfo, ChangedOnLight, DeviceInventory, DeviceKind, LightState, LockKey, StandaloneDevice,
};
use openlogi_core::hid::{
    BacklightChange, BacklightState, DeviceRoute, DisableKeysMask, DisableKeysState, Dpi, DpiInfo,
    EasySwitchHosts, FnLockState, ForceSensingInfo, LightCommand, OnboardState, PairingError,
    PasskeyMethod, PointerSpeed, ReceiverSelector, ReportRate, ReportRateInfo, ScrollWheelMode,
    SidetoneLevel, SmartShiftStatus, WriteError,
};
use openlogi_core::switcher_layout::{CanvasView, SwitcherSources};
use openlogi_core::switcher_rows::SwitcherView;
use serde::{Deserialize, Serialize};
pub use succession::Identity;

/// Wire-protocol version. Bumped on a breaking change to the types below, at
/// most once per release: a change made while this is already above the latest
/// release's value joins that unreleased version (`crates/openlogi-ipc/AGENTS.md`).
/// Independent of the crate version. The GUI checks it via
/// [`Agent::protocol_version`] on connect and refuses to drive a mismatch
/// (transient only: both binaries ship in one `.app` and update atomically).
///
/// v2: `AgentStatus::inventory_ready` added.
/// v3: `inventory_ready` widened to [`InventoryHealth`] (adds `Unavailable`).
/// v4: [`Agent::snapshot`] added for atomic status + inventory polling.
/// v5: [`PairingUpdate::Failed`] carries a typed [`PairingFailure`].
/// v6: `Capabilities::scroll_inversion` added.
/// v7: pairing commands return typed acceptance errors.
/// v8: [`WriteError`] carries typed HID++ operation failures.
/// v9: `poll_event_monitor` appended + [`MonitorEvent`] (live event monitor).
/// v10: `Capabilities::hires_wheel` appended.
/// v11: standalone raw-HID inventory, camera state, and light methods appended.
/// v12: standalone registry model identity appended to `StandaloneDevice`.
/// v13: `Capabilities::thumbwheel` appended.
/// v14: Actions Ring RPCs and haptic capability fields appended.
/// v15: custom Actions Ring presentation icons and locale appended.
/// v16: `ActionRingPresentation::literal` inserted (custom labels render
///      verbatim instead of passing through localization).
/// v17: `reload_config` returns a typed parse/validation result.
/// v18: `identity` appended (supervised helpers bind to one agent run).
/// v19: `observe` appended (level-triggered state channel; see [`Agent::observe`]).
/// v20: `AgentSnapshot::pairing` appended — the pairing session is state now,
///      not a stream of steps (see [`PairingPhase`]).
/// v21: `observe_action_ring` appended — the showing ring is state too (see
///      [`RingObservation`]).
/// v22: DPI scalar values use the validated [`Dpi`] type end to end.
/// v23: SmartShift writes carry one typed [`SmartShiftStatus`] value.
/// v24: `StandaloneDevice::registry_model_id` is always encoded (bincode fix).
/// v25: `AgentStatus::input_monitoring_granted` appended.
/// v26: `AgentStatus::hid_open_failures` appended.
/// v27: `AgentSnapshot::foreground` appended — the frontmost application the
///      agent matches per-app profiles against, plus the ones it saw recently.
/// v28: `Action::HoldShortcut` appended for lifecycle-held keyboard output.
/// v29: `Agent::declare_client` + [`ClientKind`] appended — typed demand for
///      the macOS dormancy gate.
/// v30: `Agent::read_wheel` and `Agent::read_backlight` appended.
/// v31: `Capabilities::dpi_gestures` appended.
/// v32: `Agent::read_fn_lock`, `Agent::set_fn_lock` and
///      `HidppOperation::ReadFnLock` appended.
/// v33: `Agent::unpair_device` appended.
/// v34: `KeyCombo` gains the Super modifier bit (`Super`, `Win`, `Meta`).
/// v35: `HidppOperation::{ReadPointerScaling, WritePointerScaling}` appended.
/// v36: `Action::TapKeyHoldingModifiers` appended for switcher-style output
///      that holds the modifiers and taps the ordinary key once;
///      `WriteError::{DpiUnsupported, DpiNotApplied}` appended — `set_dpi`
///      rejects unsupported values and reports a write the device kept;
///      `BatteryInfo::percentage` became `Option<u8>` — `None` when the
///      device reports only a level (a `0x1004` without the state-of-charge
///      capability) or has no reading yet; `PairedDevice::settings_revision`
///      appended — it moves when the device reports a setting changed on it;
///      `FnLockState::default_fn_lock` became `Option<bool>` — `None` for a
///      `0x40a0` keyboard, which reports no default;
///      `WriteError::HapticWaveformUnsupported` appended — a haptic play of a
///      waveform the device does not advertise is refused before it is sent;
///      `Capabilities::os_layout` and `HidppOperation::WriteOsLayout`
///      appended — a `0x4531` keyboard whose platform software can set is kept
///      on the host OS's key layout; `Agent::{read_report_rate,
///      set_report_rate}`, `Capabilities::report_rate`,
///      `HidppOperation::{ReadReportRate, WriteReportRate}` and
///      `WriteError::{ReportRateUnsupported, ReportRateNotApplied}` appended —
///      the `0x8061`/`0x8060` report rate in hertz; `BacklightState::{power_save,
///      controls}` and `WriteError::{BacklightChangeUnsupported,
///      BacklightNotApplied}` appended — `0x1982` battery saving and the
///      backlight changes a keyboard offers; `Agent::set_backlight` and
///      `Capabilities::backlight` appended — the keyboard backlight set from
///      the settings app; `WriteError::HapticsUnavailable` appended — a
///      haptic play is refused before it is sent while the device reports a
///      non-zero `0x19b0` haptic status; `Agent::{read_easy_switch_hosts,
///      rename_easy_switch_host}`, `Capabilities::easy_switch`,
///      `HidppOperation::{ReadHosts, RenameHost}` and
///      `WriteError::{HostRenameUnsupported, HostSlotEmpty, HostNameRejected,
///      HostNameNotApplied}` appended — the `0x1815` Easy-Switch host names
///      and OS, and renaming a slot's computer.
/// v37: `Capabilities::virtual_thumbwheel` appended — Back/Forward can hold
///      the main wheel as a virtual thumb wheel; `AgentSnapshot::lights`
///      appended — what each standalone light reached over HID++ `0x1990`
///      reads back, and the settings changed on the light itself;
///      `Agent::reload_saved_config` appended — the reload after a save of
///      the settings app, with the revision of the file it wrote. It keeps a
///      change made on a light unless the save holds its value, removes the
///      control's value, or the user chose that control. A file at another
///      revision loads as a plain reload. `Agent::observe_backlight`
///      appended — the level a keyboard's backlight keys set, for the
///      overlay's transient indicator. `Agent::observe_notices`,
///      [`NoticeObservation`], [`Notice`] and [`NoticeKind`] appended —
///      the notices the overlay shows, first among them a device's low
///      battery. `Agent::observe_lock_keys`, [`LockKeyObservation`] and
///      [`LockKeyChange`] appended — the lock key a keyboard turned on or
///      off over HID++ `0x4220`, for the overlay's transient indicator.
/// v38: `AgentStatus::secure_input` and [`SecureInput`] appended — whether
///      macOS Secure Event Input is hiding key presses from the hook, and
///      the app macOS attributes it to. `Capabilities::pointer_scaling`
///      appended — a mouse without adjustable DPI whose speed HID++ `0x2205`
///      scales; `Agent::{read_pointer_speed, set_pointer_speed}` appended —
///      that speed read and set from the settings app;
///      `Action::TogglePrecisionMode` appended — precision mode bound to a
///      button; `HidppOperation::WriteLed` appended — the `0x1300` DPI LED
///      that precision mode lights. `ReceiverSelector::ReceiverUid`
///      appended — a pairing target matched by receiver product ID and
///      unique ID, never falling back to another receiver.
/// v39: `AgentStatus::virtual_keyboard` and [`VirtualKeyboardStatus`]
///      appended — whether the agent types synthesized keys on its macOS
///      virtual HID keyboard.
/// v40: `Capabilities::force_sensing` appended — a force-sensing button,
///      the MX Master 4's Haptic Sense Panel, whose press force HID++
///      `0x19c0` lets software change; `Agent::{read_force_sensing,
///      set_force_sensing}` appended — that force read and set from the
///      settings app, with [`ForceSensingInfo`];
///      `HidppOperation::{ReadForceSensing, WriteForceSensing}` and
///      `WriteError::{ForceSensingUnchangeable, ForceSensingNotApplied}`
///      appended.
/// v41: Disable Keys capability and read/write methods appended after the
///      v40 press-force methods, together with raw-preserving masks and
///      guarded-write/superseded errors; `Agent::reload_saved_config_with_verdict`
///      and [`SavedConfigVerdict`] appended, so a GUI distinguishes its accepted
///      saved revision from an external edit that replaced it before reload.
///      `BacklightControls` became the bit set of the changes the keyboard
///      offers, and `BacklightState::duration` and
///      `BacklightChange::Duration` appended — the `0x1982` backlight
///      timer, five-second steps up to two hours.
/// v42: `KeyboardUsage` accepts Insert (`0x49`) and Print Screen (`0x46`),
///      so a `KeyCombo` can carry a usage a v41 agent rejects.
/// v43: `Capabilities::{onboard_profiles, button_spy}`, the `NextDpiPreset`,
///      `PreviousDpiPreset`, `DpiShift` and `GShift` actions,
///      `Agent::read_onboard`, `HidppOperation::ReadOnboard` and
///      `PairingFailure::ReceiverFull` appended — G-series onboard memory,
///      host mode and G-Shift. `HidppOperation::WriteKeyImage` appended after
///      them — an image written to one of the MX Creative Keypad's LCD keys;
///      `Action::{PreviousKeypadPage, NextKeypadPage}` appended after the
///      G-series actions, and `ButtonId` grid keys gain page-qualified names
///      (`page2:gridMiddle`) — the keypad's binding pages. `PairedDevice::hidpp10`
///      appended, so the GUI can tell a HID++ 1.0 device from one it never
///      probed.
/// v44: `Agent::switch_host`, `WriteError::HostOutOfRange` and
///      `HidppOperation::ChangeHost` appended — software-initiated `0x1814`
///      host switching of one device. `AgentSnapshot::flow` appended —
///      whether Flow is enabled, and the coarse link state of each
///      configured peer. `Capabilities::sidetone`,
///      `HidppOperation::{ReadSidetone, WriteSidetone}` and
///      `Agent::{read_sidetone, set_sidetone}` appended after them — a
///      headset's HID++ `0x8300` sidetone level, as a [`SidetoneLevel`].
///      `FlowStatus::pairing` with [`FlowPairingPhase`], and
///      `Agent::{read_flow_identity, start_flow_pairing, pair_flow_peer,
///      confirm_flow_pairing, cancel_flow_pairing, stop_flow_pairing}`
///      appended after those — pairing another computer for Flow.
///      `NoticeKind::DesktopSwitch` appended — the overlay's desktop switcher
///      after Previous Desktop or Next Desktop on macOS, with its
///      `DesktopSchema` — the apps and window frames of each desktop.
///      `Action::AppSwitcher` and `Binding::AppSwitcher` appended — the app
///      switcher button. `NoticeKind::AppSwitcher` appended after it — the
///      switcher's rows and selection while the button's mouse travel moves
///      the cursor across them, as a [`SwitcherView`]. `size` appended to
///      `NoticeKind::DesktopSwitch` after its schema — the switcher's
///      [`DesktopSwitcherSize`]. Its `ExtraLarge` and `Maximum` variants are
///      appended after the original three.
///      `NoticeKind::AppCanvas` appended after `AppSwitcher` — the sectioned
///      canvas view, [`openlogi_core::switcher_layout::CanvasView`].
///      The canvas becomes rows of tiles on a pixel-cell grid, and
///      `switcher_sources` is appended as the last method for the designer's
///      live preview.
///      `switcher_pick` and `switcher_close` are appended after it, for the
///      click-mode switcher; `CanvasView` gains `interactive`, appended last.
///      `CanvasView` gains `presentation` after it: how the overlay sits on
///      the screen, a card or the whole usable area.
///      `SwitcherSources` gains `frontmost`, appended last: the id of the app
///      in front, which context rows are matched against.
///      `Row` gains `when`, appended last and skipped while empty: the app
///      ids a list row is tied to.
///      `CanvasView` and `SwitcherSources` gain `badges`, appended last: the
///      Dock's badge label per app display name.
///      `TileContent::Widget` appended after `Action`: a live tile. `ViewEntry::Widget`
///      appended after `EmptySlot`: a widget with its reading. `SwitcherSources`
///      gains `readings`, appended last: the latest reading per widget.
///      `GestureDirection::Hold` appended after `Click`: a gesture press
///      held past the long-press threshold without a swipe.
///      `CanvasView` gains `pages`, `page`, `tabs` and `tab_cursor`, appended
///      last in that order: the page names (empty with one page, the first name
///      empty), the page shown, the tab rectangles, and the tab the pointer is
///      on. `switcher_page` is appended after `switcher_close`: a click on a
///      page tab of the click-mode canvas. `AppSettings` gains
///      `app_switcher_pages` (config file only, not the wire).
///      `CanvasView` gains `full_scale`, appended last: how a full-screen card
///      is scaled, `Fill` or `Natural`. `CanvasView` gains `appearance`, appended
///      last: the card's theme, accent, material, corners, tiles and density
///      (`Theme` adds `Aurora`, `Nord`, `Espresso`, `Mist`; `TileStyle` adds `Glass`).
///      `CanvasView` gains `app_statuses` and `window_scale`, `ViewTile` `tint`,
///      `Reading` `rows` and `month`, `Appearance` the app-status style and
///      colours, and `SwitcherSources` `app_statuses` and `names`, each appended last;
///      `Widget` and `Material` gain variants. `ActionRingEntry` and
///      `ScriptWidget` always encode every field (bincode fix).
///      `Agent::observe_clipboard` and the `clipboard_*` methods appended after
///      `switcher_page`, with [`ClipboardObservation`] — the clipboard history
///      panel. `Action::ClipboardHistory`, `Action::OpenSpotlight` and
///      `NoticeKind::ClipboardCopiedOnly` appended last.
///      `RowKind::Clipboard`, `ClipboardRowData`, `ClipboardViewData`,
///      [`SwitcherClipboardAction`], and `Agent::switcher_clipboard_action`
///      appended last. `MaccyImportError::PermissionDenied`, the
///      `Delete`/`SetView`/`ShowMore` switcher clipboard actions,
///      `ClipboardViewData::offset` and `CanvasView::clipboard_page`
///      appended; `clipboard_import_maccy` takes the staged store directory.
///      Native Workspaces: `Action::{RunWorkspaceProfile, CaptureWorkspace,
///      SnapWindowToZone, CycleWindowSize, MoveWindowToDisplay,
///      SwitchVirtualWorkspace, NextVirtualWorkspace, PrevVirtualWorkspace,
///      MoveWindowToVirtualWorkspace}`, `Widget::Workspace`, `RowKind::Workspaces`,
///      `WorkspaceRowData`, [`WorkspaceObservation`], [`SwitcherWorkspaceAction`],
///      `Agent::observe_workspaces`, `switcher_workspace_action`, and
///      `workspace_*` profile/capture/plan/run/verify/import RPCs appended last.
///      `WorkspaceSettings::{auto_profile, pins}` (Auto Profile and Pin rules,
///      `AutoProfileConfig` / `PinRule`) appended last in the settings struct.
///      `Agent::observe_snap_overlay` and [`SnapOverlayObservation`] appended
///      last — the Snap-on-Drag HUD, long-polled like `observe_workspaces`.
///      `WorkspaceSnapshot::hotkey_errors` (`WorkspaceHotkeyTarget`,
///      `WorkspaceHotkeyError`) appended last.
///      `CanvasView::page_scroll` (`PageScrollSettings`, `PageAnimation`)
///      appended last.
///      Window sizes / canvas defaults / `Action::{RunLaunchShortcut,
///      ApplyWindowSizePreset, AutoLayoutActiveDisplay, ShowArrangeHud,
///      ShowWindowMenu}`, `WorkspaceHotkeyTarget::SizePreset`,
///      `Agent::workspace_window_apply`, `Agent::workspace_desktop_add`, `WorkspaceSnapshot::stage`
///      (`StageGeometry`), `LiveWindow` stage fields,
///      `ProfileOptions::{restore_minimized, stage_manager}`,
///      `RestoreStep::ActivateStageWindow`, and
///      `WorkspacePreviewWindow::stage_group` appended last.
///      Live Layout, Shortcuts and switcher sync: `SnapOverlayObservation::
///      {arrange_hud, window_menu}` (`ArrangeHudState`, `WindowMenuState`),
///      `SwitcherWorkspaceAction::{RunShortcut, ApplyAppPlacement,
///      PinAppSetup, UnpinAppSetup, AutoLayoutDisplay, UndoLiveChange,
///      PinCurrentAppSetup, App}` with
///      `openlogi_workspaces_core::menu::SwitcherAppCommand`, `Agent::{workspace_live_apply,
///      workspace_live_suggestions, workspace_live_auto_layout,
///      workspace_live_undo, workspace_live_dismiss_overlays,
///      workspace_shortcuts_list, workspace_shortcut_get,
///      workspace_shortcut_save, workspace_shortcut_delete,
///      workspace_shortcut_run}` (`LivePlacement`), `WorkspaceSnapshot::
///      shortcuts`, `WorkspaceRowData::{shortcuts, size_presets,
///      auto_layouts, app_pinned_setups}` (`SwitcherShortcutItem`),
///      `CanvasView::{size_presets, app_pinned_setups, clipboard_full_height}`,
///      `ClipboardSettings::switcher_page_full_height`, and
///      `SwitcherClipboardAction::ToggleFullHeight` appended last.
///      `ClipSummary::last_used_ms` and `ClipMeta::last_used_ms` appended last.
/// v46: `Agent::action_ring_unhover` appended — the ring's held trigger
///      chooses on release, so the overlay reports the pointer leaving every
///      slot as well as entering one. `ActionRingInvocation::size` appended,
///      the size the overlay draws the ring at.
/// v47: `Capabilities::{g_keys, m_keys, macro_record}` appended — a G-series
///      keyboard's HID++ `0x8010` G-keys, `0x8020` M-keys and `0x8030` MR
///      key. `ButtonId::{GKey, ModeKey}` appended — the G1–G5 slot of an M
///      profile and M1–M3/MR. `Capabilities::change_host` appended after
///      them — `0x1814` ChangeHost without `0x1815` HostsInfo.
///      `Action::HoldModifier` appended for bare-modifier holds.
///      `AgentSnapshot::config_revision` appended — the revision of
///      `config.toml` the agent last loaded, so the settings app learns of
///      a save another writer made.
///      `Action::{EasySwitchChannel1, EasySwitchChannel2, EasySwitchChannel3}`
///      and `ActionRingIcon::{Channel1, Channel2, Channel3}` appended after
///      them — a device's move to another Easy-Switch channel, bound to a
///      button or an Actions Ring slot.
pub const PROTOCOL_VERSION: u32 = 47;

/// Environment variable through which the agent hands a supervised helper the
/// run token it will serve, so the helper knows which agent it belongs to
/// before it has spoken to one. Absent for a hand-started helper, which then
/// adopts whichever run answers first.
pub const RUN_ENV: &str = "OPENLOGI_RUN";

/// Why the agent refused to adopt the config currently on disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigReloadError {
    /// Actionable config error including path and TOML location when known.
    pub message: String,
}

/// Where the agent's device enumeration stands. The distinction matters
/// because an empty inventory list is ambiguous on its own: the GUI must keep
/// its scanning state while the answer simply isn't in yet, show the empty
/// state only for a *completed* scan that found nothing, and surface an error —
/// rather than scan forever — when enumeration itself is broken.
///
/// bincode encodes the variant *index*, so variants are append-only, like the
/// [`Agent`] trait methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InventoryHealth {
    /// The first enumeration hasn't completed yet — the device set is unknown.
    Scanning,
    /// At least one enumeration has completed; the inventory list is
    /// authoritative (an empty list really means no devices).
    Ready,
    /// Enumeration has never succeeded and has stopped being retried as a
    /// startup condition (the HID backend is broken or inaccessible, or the
    /// watcher died). Details are in the agent log.
    Unavailable,
}

/// macOS Secure Event Input, as the agent last read it. While it is on,
/// macOS delivers no key presses to any event tap, so key bindings made
/// through the OS hook do not fire; mouse buttons, scrolling, gestures and
/// HID++-diverted controls keep working. Always [`Self::Off`] on Linux and
/// Windows.
///
/// The agent reports `On` only once it has stayed on for two consecutive
/// reads (about 2 s), so focusing a password field for a moment does not
/// flash a notice. Variants are append-only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SecureInput {
    #[default]
    Off,
    /// On, attributed to this app — or `None` when macOS names no running
    /// app. The attribution is the window server's: a background process
    /// that turns it on is attributed to the frontmost app.
    On(Option<ForegroundApp>),
}

/// Whether the agent types synthesized keys on its virtual HID keyboard,
/// "OpenLogi Virtual Keyboard". macOS handles keys from that device as keys
/// from a USB keyboard; keys the agent posts as `CGEvent`s instead are
/// ignored by some apps and system shortcuts. Variants are append-only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VirtualKeyboardStatus {
    /// Linux and Windows, which inject keys through their own interfaces.
    #[default]
    Unsupported,
    /// macOS without the device: the agent may not create one (a build
    /// without the `com.apple.developer.hid.virtual.device` entitlement), is
    /// not armed yet, or removed it after it rejected a report. Keys are
    /// posted as `CGEvent`s.
    Unavailable,
    /// macOS, and synthesized keys type on the device.
    Active,
}

/// Agent health the GUI surfaces: the Accessibility gate, whether the hook is
/// live, the autostart toggle state, and enumeration progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "AgentStatus is a serialized health DTO; bools keep the IPC shape explicit"
)]
pub struct AgentStatus {
    pub accessibility_granted: bool,
    pub hook_installed: bool,
    pub launch_at_login: bool,
    /// See [`InventoryHealth`]; the GUI picks its empty-state body off this.
    pub inventory: InventoryHealth,
    pub protocol_version: u32,
    pub agent_version: String,
    /// Whether the agent process holds Input Monitoring (HID) access.
    pub input_monitoring_granted: bool,
    /// Whether the last enumeration tick failed to open at least one HID++
    /// node. Paired with [`Self::input_monitoring_granted`] it distinguishes
    /// a missing grant from an exclusive open or a stale permission session.
    pub hid_open_failures: bool,
    /// See [`SecureInput`].
    pub secure_input: SecureInput,
    /// See [`VirtualKeyboardStatus`].
    pub virtual_keyboard: VirtualKeyboardStatus,
}

impl AgentStatus {
    /// Whether Secure Event Input is pausing key bindings right now, and if
    /// so the app macOS attributes it to (`None` inside when it names none).
    /// `has_key_bindings` is whether the user bound any key through the OS
    /// hook.
    ///
    /// Mouse buttons, scrolling, gestures and HID++-diverted controls keep
    /// working under Secure Event Input, so it pauses something only when
    /// such a binding exists and the hook that would run it is installed.
    #[must_use]
    pub fn secure_input_pausing_keys(
        &self,
        has_key_bindings: bool,
    ) -> Option<Option<&ForegroundApp>> {
        match &self.secure_input {
            SecureInput::On(app) if has_key_bindings && self.hook_installed => Some(app.as_ref()),
            SecureInput::On(_) | SecureInput::Off => None,
        }
    }
}

/// Status and inventory as one poll result. Kept together so the GUI never
/// pairs inventory readiness from one orchestrator state with the inventory
/// list from another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSnapshot {
    pub status: AgentStatus,
    pub inventory: Vec<DeviceInventory>,
    /// Recognized standalone raw-HID devices, kept separate from receiver
    /// pairing inventories.
    pub standalone: Vec<StandaloneDevice>,
    /// Whether at least one host camera stream is currently in use.
    /// Runtime-only state used by camera-linked light rendering.
    pub camera_active: bool,
    /// The pairing session the agent has open, if any. See [`PairingPhase`].
    pub pairing: Option<PairingPhase>,
    /// Which application per-app profiles are resolving against. See
    /// [`ForegroundApps`].
    pub foreground: ForegroundApps,
    /// The online standalone lights the agent reads over HID++ `0x1990`. A
    /// light reached only through its raw report reads nothing back and is
    /// not listed.
    pub lights: Vec<ObservedLight>,
    /// Whether cross-machine Flow is enabled, and the coarse link state of
    /// each configured peer. See [`FlowStatus`].
    pub flow: FlowStatus,
    /// The revision of the `config.toml` the agent last loaded: it moves
    /// when the agent reloads any writer's save — the settings app's,
    /// `openlogi api --save`, Flow pairing, or the agent's own. The default
    /// revision until the agent first reloads the file. A client holding the
    /// file at another revision reads the file to tell whether it is the one
    /// behind.
    pub config_revision: ConfigRevision,
}

/// A standalone light as it reported itself to the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedLight {
    /// The route the light is reached on, as in [`AgentSnapshot::standalone`].
    pub route: DeviceRoute,
    /// What the light last read back: when its watch began, after each of
    /// its notifications, and after each write OpenLogi made.
    pub state: LightState,
    /// Settings changed on the light itself that the saved settings do not
    /// hold yet. The agent already uses them; the GUI saves them.
    pub changed_on_light: ChangedOnLight,
}

/// Cross-machine Flow state at the snapshot's low update rate.
///
/// Ping sequence numbers, round-trip times, and last-seen timestamps stay out
/// of IPC. They change every few seconds without changing what the UI shows,
/// and each change would publish a new observation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowStatus {
    /// The loaded config enables Flow.
    pub enabled: bool,
    /// The configured peers, in config order.
    pub peers: Vec<FlowPeerStatus>,
    /// Where pairing stands while it is open, whether or not Flow is
    /// enabled. `None` while pairing is closed: never started, stopped,
    /// expired, or lost with an agent restart. See [`FlowPairingPhase`].
    pub pairing: Option<FlowPairingPhase>,
}

/// One configured Flow peer and the state of its session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowPeerStatus {
    /// The peer's name in `[[flow.peers]]`.
    pub name: FlowPeerName,
    /// The peer's pinned identity key.
    pub public_key: FlowPublicKey,
    /// The state of the application session with the peer.
    pub state: FlowLinkState,
}

/// The state of the application session with one Flow peer.
///
/// Append new variants only: the enum crosses the bincode IPC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowLinkState {
    /// QUIC and the Flow `Hello` exchange are complete, and the peer answers
    /// pings.
    Connected,
    /// The QUIC connection stays open, but the peer's pongs are late.
    Degraded,
    /// No Flow connection to the peer exists.
    Lost,
}

/// This computer's Flow identity: what another computer shows and pins for
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowIdentity {
    /// The name other computers show for this one: its host name.
    pub machine_name: String,
    /// The key other computers pin for this one.
    pub public_key: FlowPublicKey,
}

/// Another computer in a Flow pairing session.
///
/// `name` and `platform` are what the computer says about itself, for
/// display. Once connected, `public_key` is the key the connection proved; in
/// [`FlowPairingPhase::Found`] it is the key the computer advertises.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowPairingPeer {
    /// The computer's own name for itself, possibly empty.
    pub name: String,
    /// The computer's Flow identity key.
    pub public_key: FlowPublicKey,
    /// The operating system the computer runs.
    pub platform: FlowPlatform,
}

/// The operating system a Flow computer runs, as it reports it.
///
/// Append new variants only: the enum crosses the bincode IPC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowPlatform {
    /// The computer did not say, or named a platform this build does not know.
    Unknown,
    /// macOS.
    Macos,
    /// Windows.
    Windows,
    /// Linux, on X11 or Wayland.
    Linux,
}

/// The computer [`Agent::pair_flow_peer`] pairs with.
///
/// Append new variants only: the enum crosses the bincode IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowPairTarget {
    /// A computer that [`FlowPairingPhase::Found`] lists, by its key.
    Nearby(FlowPublicKey),
    /// A host name or IP address, optionally with a port, for a computer
    /// that the local network cannot find, such as one across a VPN. The
    /// agent saves the host as the peer's address once pairing succeeds.
    Address(String),
}

/// Where Flow pairing stands, while it is open.
///
/// State, not a stream of steps, as [`PairingPhase`] is. Both computers open
/// pairing; either one picks the other, and then both show the same code.
/// The agent saves the peer only after both users confirm the code.
///
/// Append new variants only: the enum crosses the bincode IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowPairingPhase {
    /// Pairing is open and no other computer with pairing open is found.
    Searching,
    /// The computers found with pairing open, in the order they appeared.
    Found(Vec<FlowPairingPeer>),
    /// Connecting to the picked computer, or another computer is connecting
    /// to this one. `peer` is `None` until an address answers.
    Connecting { peer: Option<FlowPairingPeer> },
    /// Both computers show `code`, six ASCII digits. This computer's user
    /// has not answered yet.
    ShowingCode { peer: FlowPairingPeer, code: String },
    /// This computer's user confirmed `code`; the other computer's user has
    /// not yet.
    WaitingForPeer { peer: FlowPairingPeer, code: String },
    /// Both users confirmed. The agent saved the computer in `config.toml`
    /// as the `[[flow.peers]]` entry `name`, with no screen edge, and it
    /// appears in [`FlowStatus::peers`].
    Paired {
        peer: FlowPairingPeer,
        name: FlowPeerName,
    },
    /// The attempt ended, and this computer saved nothing. `peer` is `None`
    /// when no computer answered. When the connection ends just after the
    /// other user confirmed second, the other computer may have saved this
    /// one already.
    Failed {
        peer: Option<FlowPairingPeer>,
        reason: FlowPairingFailure,
    },
}

/// Why a Flow pairing attempt failed.
///
/// Append new variants only: the enum crosses the bincode IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowPairingFailure {
    /// The other computer's user cancelled or declined.
    PeerCancelled,
    /// The other computer reported that the codes differ, or its reply did
    /// not match what it had committed to.
    CodeMismatch,
    /// The users did not both confirm within the two minutes the code is
    /// valid, or the other computer stopped answering before a code showed.
    TimedOut,
    /// No computer answered at the picked computer's addresses, or the
    /// address did not resolve.
    Unreachable,
    /// The other computer is pairing with another computer.
    PeerBusy,
    /// The two computers share no Flow protocol version; one of them needs
    /// an update.
    IncompatibleVersion,
    /// The connection closed, or the other computer broke the pairing
    /// protocol, before both users confirmed.
    ConnectionLost,
    /// Both users confirmed, but this computer could not save the other in
    /// `config.toml`.
    SaveFailed { message: String },
}

/// Why a Flow pairing command was refused. Progress after an accepted
/// command shows in [`FlowStatus::pairing`].
///
/// Append new variants only: the enum crosses the bincode IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowPairingCommandError {
    /// Pairing is not open.
    NotStarted,
    /// A pairing attempt is already in progress.
    Busy,
    /// The key is not among the computers [`FlowPairingPhase::Found`] lists.
    UnknownPeer,
    /// No code is waiting for this computer's answer.
    NothingToConfirm,
    /// The Flow identity or the pairing endpoint is unavailable.
    Unavailable { message: String },
}

/// The controls of a standalone light that the user set in the GUI without
/// a write to the light, as [`Agent::reload_saved_config`] tells the agent.
/// A change made on the light to one of them gives way to the saved value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChosenLight {
    /// The config key of the light, as `[lights.<key>]` in `config.toml`.
    /// It names the light whether it is online or not.
    pub device: String,
    /// The user set the power.
    pub power: bool,
    /// The user set the brightness.
    pub brightness: bool,
    /// The user set the colour temperature.
    pub temperature: bool,
}

/// A save of the GUI, which [`Agent::reload_saved_config`] reloads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedConfig {
    /// The revision of `config.toml` that the GUI wrote. A file at another
    /// revision was edited after the save, so the agent loads it as
    /// [`Agent::reload_config`] does.
    pub revision: ConfigRevision,
    /// The controls of lights the user set in the save without a write.
    pub chosen: Vec<ChosenLight>,
}

/// How the agent treated a GUI save when it re-read `config.toml`.
///
/// Variants are append-only because this type crosses the IPC boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SavedConfigVerdict {
    /// The agent read the exact revision the GUI saved.
    Accepted,
    /// Another writer changed the file after the GUI saved it. The agent
    /// applied that external revision without restoring the GUI's older save.
    FileChangedAfterSave,
}

/// The application the agent currently resolves per-app profiles against, and
/// the ones it recently saw in front.
///
/// `recent` carries identifiers defined by [`ForegroundApp::id`] that the agent
/// observed in front. These are the exact keys the matcher compares, so a client
/// can create a profile without guessing an installed application's runtime
/// identifier.
///
/// It also answers the case [`Self::current`] cannot: while a client's own
/// window is in front, *it* is the foreground application, so the app the user
/// means is the previous entry, not the current one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForegroundApps {
    /// The application whose profile is live right now, or `None` when nothing
    /// is frontmost or the platform cannot say (a pure-Wayland session with no
    /// usable backend). OpenLogi's own processes are reported here like any
    /// other application — this is the matcher's view, not a filtered one.
    pub current: Option<ForegroundApp>,
    /// The most recently frontmost applications, newest first, deduplicated by
    /// identifier and capped at [`RECENT_APPS`]. Excludes OpenLogi's own
    /// processes, which are never a sensible profile target. Includes
    /// [`Self::current`] when it is not one of them.
    pub recent: Vec<ForegroundApp>,
}

/// How many applications [`ForegroundApps::recent`] remembers: enough to fill a
/// picker with what the user was just doing, few enough that the list stays a
/// rounding error in every observation.
pub const RECENT_APPS: usize = 12;

/// Where a pairing session stands.
///
/// State, not a stream of steps, and the GUI renders it directly. That is what
/// makes an agent restart mid-session self-healing: the replacement agent has no
/// session, so a window left on "Searching…" resolves itself instead of needing
/// a terminal event synthesized on its behalf.
///
/// A terminal phase ([`Self::Paired`], [`Self::Failed`]) stays until the session
/// is cancelled or a new one starts, so a result cannot fall between two
/// observations the way an event can.
///
/// bincode encodes the variant *index*, so variants are append-only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PairingPhase {
    /// Discovery (Bolt) or the pairing lock (Unifying) is open.
    Searching,
    /// Bolt: the devices discovered so far, in discovery order.
    Found(Vec<FoundDevice>),
    /// A discovered device was picked; the agent is driving the receiver.
    Pairing,
    /// Bolt: the device asks the user to authenticate with a passkey.
    Passkey(PasskeyMethod),
    /// A device paired into `slot`.
    Paired { slot: u8 },
    /// The session ended without pairing.
    Failed(PairingFailure),
}

/// How long the agent holds an [`Agent::observe`] request that has nothing to
/// report before answering with the unchanged state. Exported so a client can
/// set its request deadline above it — tarpc cancels a handler whose deadline
/// passes, so a shorter deadline would kill the hold instead of waiting it out.
pub const OBSERVE_HOLD: Duration = Duration::from_secs(20);

/// Monotonic stamp on the agent's observable state, bumped only when something
/// in it actually changes.
///
/// `0` is the client's "I have seen nothing" sentinel and the agent's cell
/// starts at 1, so a first [`Agent::observe`] answers immediately instead of
/// waiting out the hold for a change that already happened.
pub type Generation = u64;

/// The agent's observable state together with the generation it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observation {
    /// See [`Generation`]. Pass it back to the next [`Agent::observe`].
    pub generation: Generation,
    /// The complete state at that generation — never a delta.
    pub snapshot: AgentSnapshot,
}

/// A nearby unpaired device surfaced during Bolt discovery, in the minimal form
/// the GUI needs: a name to show and the address to pair by. The agent keeps the
/// full `openlogi_hid::DiscoveredDevice` (kind, auth bits) internally, keyed by
/// this address, so the wire form needs neither the non-serializable device-kind
/// nor the auth bitfield.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundDevice {
    pub address: [u8; 6],
    pub name: String,
}

/// Terminal failure reason for a pairing session.
///
/// Kept typed across the agent↔GUI boundary so the GUI can choose recovery UI,
/// telemetry, and localized copy without matching human-readable strings.
///
/// bincode encodes the variant *index*, so variants are append-only, like the
/// [`Agent`] trait methods.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PairingFailure {
    /// The HID transport returned an error.
    Hid { message: String },
    /// No connected receiver supports pairing.
    ReceiverNotFound,
    /// HID++ receiver register access failed.
    Register { message: String },
    /// The device or receiver did not complete pairing before its deadline.
    Timeout,
    /// The receiver reported a protocol-level pairing error code.
    Device { code: u8 },
    /// The user cancelled the pairing session.
    Cancelled,
    /// The agent could not obtain exclusive receiver ownership for pairing.
    ReceiverBusy,
    /// The pairing watcher is unavailable inside the agent process.
    WatcherUnavailable,
    /// The background agent restarted during an active pairing session.
    ///
    /// No longer produced by the agent: a restart is now visible as the absence
    /// of a session in [`PairingPhase`], so nothing has to synthesize this. The
    /// GUI still reports it locally when a pairing command cannot be delivered.
    AgentRestarted,
    /// The agent could not store its exclusive receiver ownership lease.
    ReceiverAccessUnavailable,
    /// A pairing session is already active.
    AlreadyActive,
    /// The GUI asked to pair an address that is not in the current discovery cache.
    UnknownDevice,
    /// There is no pairing session to receive this command.
    NoActiveSession,
    /// The receiver has no free slot.
    ReceiverFull,
}

/// Immediate command-acceptance failure for pairing RPCs.
///
/// Progress after a command is accepted still arrives through
/// [`PairingUpdate`]. This type only covers failures that prevent the agent from
/// accepting the command in the first place.
///
/// bincode encodes the variant *index*, so variants are append-only, like the
/// [`Agent`] trait methods.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PairingCommandError {
    /// A pairing session is already active.
    AlreadyActive,
    /// The agent could not obtain exclusive receiver ownership for pairing.
    ReceiverBusy,
    /// The pairing watcher is unavailable inside the agent process.
    WatcherUnavailable,
    /// The GUI asked to pair an address that is not in the current discovery cache.
    UnknownDevice,
    /// There is no pairing session to receive this command.
    NoActiveSession,
}

impl From<PairingCommandError> for PairingFailure {
    fn from(error: PairingCommandError) -> Self {
        match error {
            PairingCommandError::AlreadyActive => Self::AlreadyActive,
            PairingCommandError::ReceiverBusy => Self::ReceiverBusy,
            PairingCommandError::WatcherUnavailable => Self::WatcherUnavailable,
            PairingCommandError::UnknownDevice => Self::UnknownDevice,
            PairingCommandError::NoActiveSession => Self::NoActiveSession,
        }
    }
}

impl From<PairingError> for PairingFailure {
    fn from(error: PairingError) -> Self {
        match error {
            PairingError::Hid(message) => Self::Hid { message },
            PairingError::ReceiverNotFound => Self::ReceiverNotFound,
            PairingError::Register(message) => Self::Register { message },
            PairingError::Timeout => Self::Timeout,
            PairingError::Device(code) => Self::Device { code },
            PairingError::Cancelled => Self::Cancelled,
            // The public agent API prevents this library-boundary rejection;
            // retain the existing wire enum if an in-process caller violates it.
            PairingError::UnsupportedCommand => Self::Hid {
                message: "pairing command is not supported by the active receiver".into(),
            },
            // Carried as the generic transport-failure message so the wire
            // format stays unchanged (PairingFailure variants are append-only).
            PairingError::MalformedNotification(what) => Self::Hid {
                message: format!("malformed pairing notification ({what})"),
            },
            PairingError::ReceiverFull => Self::ReceiverFull,
        }
    }
}

/// One step of a pairing session, streamed to the GUI via [`Agent::next_pairing`].
/// Mirrors `openlogi_hid::PairingEvent` but in a wire-safe form — the discovered
/// device collapses to [`FoundDevice`] and terminal failures to
/// [`PairingFailure`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum PairingUpdate {
    /// Discovery (Bolt) / the pairing lock (Unifying) is open.
    Searching,
    /// Bolt only: a nearby unpaired device was discovered.
    DeviceFound(FoundDevice),
    /// Bolt only: the device asks the user to authenticate with a passkey.
    Passkey(PasskeyMethod),
    /// A device paired into `slot`.
    Paired { slot: u8 },
    /// The flow ended without pairing a device.
    Failed(PairingFailure),
}

/// One input event the agent's mouse hook observed, streamed to the GUI's live
/// event monitor via [`Agent::poll_event_monitor`]. Pointer-move events are
/// deliberately excluded — they would flood the buffer — so this is the
/// button/scroll/interrupt view of what OpenLogi's hook actually receives.
///
/// bincode encodes the variant *index*, so variants are append-only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MonitorEvent {
    /// A mouse button changed state. `button` is the display label (e.g. `Back`).
    Button { button: String, pressed: bool },
    /// A scroll-wheel tick; positive `delta_x` = right, positive `delta_y` = down.
    Scroll { delta_x: f32, delta_y: f32 },
    /// The OS interrupted capture (the tap was disabled by a timeout or by
    /// competing user input). Surfaced because it explains a momentary gap.
    CaptureInterrupted,
}

/// Non-executable presentation data for one populated Actions Ring slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRingPresentation {
    /// Localization key or user-defined label shown by the overlay.
    pub label: String,
    /// When set, `label` is user-authored free text and renders verbatim —
    /// without this a custom label that collides with a localization key
    /// ("Copy") would be translated on non-English locales.
    pub literal: bool,
    /// Fully resolved icon; the overlay does not need the executable action.
    pub icon: ActionRingIcon,
}

/// One request for the overlay helper to display an Actions Ring.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRingInvocation {
    /// Opaque session identity used by hover/activate/cancel commands.
    pub session_id: u64,
    /// Read-only presentation snapshots. Executable actions never cross into
    /// the overlay helper and remain in the agent-owned session.
    pub slots: BTreeMap<ActionRingSlot, ActionRingPresentation>,
    /// Configured UI locale, or `None` to follow the overlay host's system locale.
    pub language: Option<String>,
    /// How large the overlay draws this ring.
    pub size: ActionRingSize,
}

/// The ring the overlay should be showing, stamped with its generation.
///
/// Its own cell rather than a field of [`AgentSnapshot`]: the overlay is a
/// different observer with a different working set, and waking it on every
/// device hotplug to hand it a full device inventory would be wrong for a
/// helper whose only job is to paint a ring the instant a button goes down.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingObservation {
    /// See [`Generation`]. Pass it back to the next [`Agent::observe_action_ring`].
    pub generation: Generation,
    /// The ring to show, or `None` for none — which is also how a dismissal
    /// arrives, so there is no "closed" message to invent.
    pub invocation: Option<ActionRingInvocation>,
}

/// A transient keyboard backlight level indicator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BacklightObservation {
    /// Generation of this observation on the backlight channel.
    pub generation: Generation,
    /// Current level, where zero is off.
    pub current_level: u8,
    /// Number of levels reported by the keyboard, including level zero.
    pub levels: u8,
    /// Whether the firmware reports a visible backlight state.
    pub visible: bool,
}

/// The transient lock-key indicator: the lock key a keyboard just turned on
/// or off, or none once the indicator's time is up.
///
/// Its own cell, as [`BacklightObservation`] is. The agent owns how long the
/// indicator shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockKeyObservation {
    /// See [`Generation`]. Pass it back to the next [`Agent::observe_lock_keys`].
    pub generation: Generation,
    /// The change to show, or `None` for none — which is also how the
    /// indicator ends.
    pub shown: Option<LockKeyChange>,
    /// Configured UI locale, or `None` to follow the overlay host's system
    /// locale.
    pub language: Option<String>,
}

/// The clipboard history panel, or none while it is closed.
///
/// Its own cell, as [`RingObservation`] is. The panel carries previews only,
/// never the contents of an item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardObservation {
    /// See [`Generation`]. Pass it back to the next [`Agent::observe_clipboard`].
    pub generation: Generation,
    /// The panel to show, or `None` for none — which is also how it closes.
    pub panel: Option<ClipboardPanelView>,
    /// Configured UI locale, or `None` to follow the overlay host's system
    /// locale.
    pub language: Option<String>,
}

/// A lock key that a keyboard reported turning on or off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockKeyChange {
    /// The key that changed.
    pub key: LockKey,
    /// Whether the key is now on.
    pub engaged: bool,
}

/// How long the desktop switcher stays fully visible after the latest switch.
pub const DESKTOP_SWITCH_HOLD: Duration = Duration::from_millis(200);

/// How long the desktop switcher then takes to fade out. The agent keeps the
/// notice for the hold plus this, and the overlay draws the fade inside it.
pub const DESKTOP_SWITCH_FADE: Duration = Duration::from_millis(250);

/// What a notice tells the user.
///
/// Variants are append-only because this enum crosses bincode IPC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoticeKind {
    /// A device's battery came to need attention
    /// ([`BatteryInfo::needs_attention`]).
    LowBattery {
        /// What to call the device: the name the user gave it, else the name
        /// it reports. `None` when it has neither, and the overlay names it
        /// by its kind.
        name: Option<String>,
        /// The device's kind, for that fallback name.
        kind: DeviceKind,
        /// The reading that made the battery low.
        battery: BatteryInfo,
    },
    /// The desktop (macOS Space) switcher: one box per desktop of the
    /// display the pointer is on, the current one highlighted. A newer one
    /// replaces the one on show, and each is short-lived.
    DesktopSwitch {
        /// How many desktops the display has.
        count: u16,
        /// The current desktop, counted from 1.
        current: u16,
        /// What each desktop holds, for the boxes to map. `None` draws plain
        /// numbers: the user turned it off, or the windows could not be read
        /// in time.
        schema: Option<DesktopSchema>,
        /// How large to draw the switcher. Appended after `schema`, so a
        /// build that predates it cannot decode this notice.
        size: DesktopSwitcherSize,
    },
    /// The app switcher, open while its button is held and the mouse has
    /// moved: the rows and the cursor. A newer one replaces the one on show;
    /// the agent removes it when the press ends.
    AppSwitcher {
        /// What the rows hold, and where the cursor is.
        view: SwitcherView,
    },
    /// The app switcher as a free canvas of sections on a grid, the editor's
    /// layout made live. Appended after `AppSwitcher`, which stays until the
    /// overlay draws this one.
    AppCanvas {
        /// The canvas, its enabled sections, and each cell's entry.
        view: CanvasView,
    },
    /// A clipboard item was asked to paste, but was only copied.
    ClipboardCopiedOnly {
        /// Why nothing was pasted.
        reason: CopyOnlyReason,
    },
}

/// One notice the overlay is showing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    /// Unique among the notices of one agent run, so a notice that is still
    /// showing keeps its place while others come and go.
    pub id: u64,
    /// What the notice says.
    pub kind: NoticeKind,
}

/// The notices the overlay should be showing, stamped with their generation.
///
/// Its own cell, as [`RingObservation`] is. The agent owns how long a notice
/// shows: it posts the notice and removes it when its time is up, so an
/// overlay that starts or reconnects shows only what is still current.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoticeObservation {
    /// See [`Generation`]. Pass it back to the next [`Agent::observe_notices`].
    pub generation: Generation,
    /// The notices to show, oldest first. Empty when there are none, which
    /// is also how the last one ends.
    pub notices: Vec<Notice>,
    /// Configured UI locale, or `None` to follow the overlay host's system
    /// locale.
    pub language: Option<String>,
}

/// An action triggered directly from the App Switcher's Clipboard section.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SwitcherClipboardAction {
    /// Copy `id` onto the system clipboard and close the click-mode switcher.
    /// `plain` forces plain text; without it the paste-plain setting decides.
    Copy { id: ClipId, plain: bool },
    /// Copy `id`, close the click-mode switcher, and paste into the app it opened over.
    Paste { id: ClipId, plain: bool },
    /// Toggle pin state on `id` and refresh the open switcher in place.
    TogglePin { id: ClipId },
    /// Close the switcher and open the full searchable clipboard panel.
    OpenPanel,
    /// Delete `id` from the history and refresh the open switcher in place.
    Delete { id: ClipId },
    /// Show the Clipboard section `row` of switcher page `page` as `mode`,
    /// listing only pinned items when `pinned_only`. Held by the agent until
    /// it restarts or the saved layout of that row changes; the designer
    /// keeps the saved default.
    SetView {
        page: u8,
        row: u16,
        mode: openlogi_core::switcher_layout::ClipboardSectionMode,
        pinned_only: bool,
    },
    /// Show more of the history than the section on page `page` holds: turn
    /// to the clipboard page, or open the full panel from that page itself.
    ShowMore { page: u8 },
    /// Toggle full-screen-height expansion on the dedicated Clipboard page.
    ToggleFullHeight,
}

/// Long-poll snapshot of the Snap-on-Drag HUD: the zone grid and highlight
/// while a snap gesture shows one, `None` otherwise.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SnapOverlayObservation {
    /// See [`Generation`]. Pass it back to the next [`Agent::observe_snap_overlay`].
    pub generation: Generation,
    /// The HUD to draw now, or `None` when no snap gesture shows one.
    pub overlay: Option<openlogi_workspaces_core::layout::SnapOverlayState>,
    /// Live Arrange HUD snapshot when active on screen, else `None`.
    pub arrange_hud: Option<openlogi_workspaces_core::wire::ArrangeHudState>,
    /// Pointer-anchored Live Window Menu snapshot when open, else `None`.
    pub window_menu: Option<openlogi_workspaces_core::wire::WindowMenuState>,
}

/// Long-poll snapshot of the native Workspaces subsystem.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceObservation {
    /// See [`Generation`]. Pass it back to the next [`Agent::observe_workspaces`].
    pub generation: Generation,
    /// Current workspace profiles, displays, SkyLight health, and active run.
    pub snapshot: Box<openlogi_workspaces_core::wire::WorkspaceSnapshot>,
}

/// An action triggered directly from the App Switcher's Workspaces section.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SwitcherWorkspaceAction {
    /// Restore profile `id` and close the click-mode switcher.
    RunProfile {
        /// Saved workspace profile UUID.
        id: uuid::Uuid,
    },
    /// Capture the current desktop into a new profile and close the switcher.
    CaptureCurrent,
    /// Open the main app directly to the Workspaces tab.
    OpenWorkspaces,
    /// Capture only the frontmost application's windows into a new profile.
    CaptureActiveApp,
    /// Launch or focus `app_id`, move its frontmost window to `display_uuid`,
    /// and optionally enter native full-screen mode.
    OpenAppOnDisplay {
        /// Bundle ID or application name.
        app_id: String,
        /// Target display UUID.
        display_uuid: String,
        /// Whether to enter native full-screen (`AXFullScreen = true`).
        full_screen: bool,
    },
    /// Restore only the windows of profile `id` that belong to `display_uuid`.
    RunProfileOnDisplay {
        /// Saved workspace profile UUID.
        id: uuid::Uuid,
        /// Target display UUID.
        display_uuid: String,
    },
    /// Re-capture the live desktop into existing profile `id` (preserving its name/ID).
    UpdateProfile {
        /// Saved workspace profile UUID.
        id: uuid::Uuid,
    },
    /// Clone profile `id` into a new saved profile.
    DuplicateProfile {
        /// Saved workspace profile UUID.
        id: uuid::Uuid,
    },
    /// Move profile `id` to Trash.
    DeleteProfile {
        /// Saved workspace profile UUID.
        id: uuid::Uuid,
    },
    /// Capture only the windows on `display_uuid` into a new profile.
    CaptureDisplay {
        /// Target display UUID.
        display_uuid: String,
    },
    /// Cycle the frontmost window's size along an edge (`½ → ⅔ → ⅓`).
    SizeFrontmost {
        /// Target sizing edge or center.
        direction: openlogi_core::workspaces::WindowSizeDirection,
    },
    /// Maximize the frontmost window to fill its display's visible area.
    MaximizeFrontmost,
    /// Toggle native macOS full-screen mode on the frontmost window.
    FullScreenFrontmost,
    /// Move the frontmost window to the next or previous connected display.
    MoveFrontmostDisplay {
        /// Display step direction.
        direction: openlogi_core::workspaces::DisplayDirection,
    },
    /// Move the frontmost window directly onto `display_uuid`, optionally full-screen.
    SnapFrontmostToDisplay {
        /// Target display UUID.
        display_uuid: String,
        /// Whether to enter native full-screen (`AXFullScreen = true`).
        full_screen: bool,
    },
    /// Run a saved Launch Shortcut by UUID.
    RunShortcut {
        /// Saved Launch Shortcut UUID.
        id: uuid::Uuid,
    },
    /// Focus or launch `app_id`, acquire `window_id` (or frontmost window), and apply `placement`.
    ApplyAppPlacement {
        /// Canonical bundle ID or app name.
        app_id: String,
        /// Optional OS window ID when acting on a specific window tile.
        window_id: Option<u32>,
        /// Target display, Desktop, and size preset.
        placement: openlogi_core::workspaces::WindowPlacement,
    },
    /// Pin a window setup onto `app_id` (max 6 per app) and refresh the overlay in place.
    PinAppSetup {
        /// Canonical bundle ID or app name.
        app_id: String,
        /// Setup entry to pin.
        setup: openlogi_core::workspaces::TilePinnedSetup,
    },
    /// Remove pinned setup `setup_id` from `app_id` and refresh the overlay in place.
    UnpinAppSetup {
        /// Canonical bundle ID or app name.
        app_id: String,
        /// Setup UUID to unpin.
        setup_id: uuid::Uuid,
    },
    /// Auto-layout arrangeable live windows on `display_uuid` using `preset`.
    AutoLayoutDisplay {
        /// Target display UUID.
        display_uuid: String,
        /// Selected auto-layout preset family.
        preset: openlogi_core::workspaces::AutoLayoutPreset,
    },
    /// Undo the latest live window change from the overlay Workspaces page.
    UndoLiveChange,
    /// Pin where `app_id`'s window is now — its display and its frame, as the
    /// matching size preset or a relative rectangle — as a new pinned setup.
    /// The agent reads the live window, which the overlay cannot see.
    PinCurrentAppSetup {
        /// Canonical bundle ID or app name.
        app_id: String,
    },
    /// Open, hide, quit or reveal `app_id` from a switcher tile's menu.
    App {
        /// Canonical bundle ID or app name.
        app_id: String,
        /// What to do with the app.
        command: openlogi_workspaces_core::menu::SwitcherAppCommand,
    },
}

/// Why an Actions Ring interaction command was rejected.
///
/// Variants are append-only because this enum crosses bincode IPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionRingCommandError {
    /// The session was replaced, cancelled, expired, or never existed.
    SessionNotFound,
    /// The selected position has no action.
    SlotEmpty,
}

/// What kind of client a connection is, declared through
/// [`Agent::declare_client`] right after the version handshake.
///
/// Variants are append-only because this enum crosses bincode IPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientKind {
    /// The desktop app. The only kind whose declaration arms a dormant agent.
    Gui,
    /// The `openlogi` CLI reading a snapshot; served without arming.
    Cli,
    /// The Actions Ring overlay helper; served without arming — one that
    /// connects on its own is an orphan of a previous run.
    Overlay,
}

#[tarpc::service]
pub trait Agent {
    /// Wire-protocol version, for the connect handshake.
    ///
    /// Method *order* is part of the wire format: tarpc generates one request
    /// enum from this trait and bincode encodes the variant index, so this
    /// method must stay **first** — and new methods must be appended at the
    /// end, never inserted — or the handshake itself stops decoding across a
    /// version skew and a mismatch can no longer be detected and reported.
    /// There is deliberately no minor version / compat negotiation: GUI and
    /// agent ship in one bundle and the agent re-execs itself when its binary
    /// is replaced, so strict equality plus a clean refusal is the whole
    /// contract (see [`PROTOCOL_VERSION`]).
    async fn protocol_version() -> u32;
    /// Accessibility / hook / autostart state for the GUI gate + settings.
    async fn status() -> AgentStatus;
    /// Latest device inventory snapshot (the GUI polls this on a timer while a
    /// window is open).
    async fn inventory() -> Vec<DeviceInventory>;
    /// Re-read `config.toml` and rebuild the live binding/DPI maps. Called by
    /// the GUI at startup and by the CLI after it edits the file: a saved
    /// light value that differs from the one the agent had replaces a change
    /// made on the light, as a hand edit does.
    async fn reload_config() -> Result<(), ConfigReloadError>;
    /// Apply a DPI value to `route` now (slider preview / commit).
    async fn set_dpi(route: DeviceRoute, dpi: Dpi) -> Result<(), WriteError>;
    /// Apply a lighting config to `route` now.
    async fn set_lighting(route: DeviceRoute, lighting: Lighting) -> Result<(), WriteError>;
    /// Apply a full SmartShift config to `route` now.
    async fn set_smartshift(route: DeviceRoute, status: SmartShiftStatus)
    -> Result<(), WriteError>;
    /// Read the current DPI + supported values from `route`. A permanent error
    /// (`FeatureUnsupported` / `EmptyDpiList`) reaches the GUI intact so it can
    /// stop re-probing a device that genuinely lacks the feature.
    async fn read_dpi(route: DeviceRoute) -> Result<DpiInfo, WriteError>;
    /// Read the current SmartShift config from `route`.
    async fn read_smartshift(route: DeviceRoute) -> Result<SmartShiftStatus, WriteError>;
    /// Prompt for Accessibility from the agent, so the system dialog names the
    /// agent — the actually-trusted binary — rather than the GUI.
    async fn request_accessibility_prompt();
    /// Begin a pairing session against `selector`. The agent owns all device
    /// I/O, so pairing (which opens the receiver) runs here, not in the GUI —
    /// the GUI opening a receiver channel would clash with the agent's live
    /// capture session on the same Bolt receiver.
    async fn start_pairing(selector: ReceiverSelector) -> Result<(), PairingCommandError>;
    /// Bolt: pair with a discovered device by its address (from a prior
    /// [`PairingUpdate::DeviceFound`]).
    async fn pair_device(address: [u8; 6]) -> Result<(), PairingCommandError>;
    /// Abort the in-progress pairing session.
    async fn cancel_pairing() -> Result<(), PairingCommandError>;
    /// Long-poll the next pairing step. Returns `None` when the agent's hold
    /// window elapses with no event.
    ///
    /// Superseded by [`PairingPhase`] in [`AgentSnapshot::pairing`], which the
    /// GUI observes instead — a session's progress is state, so it survives a
    /// missed poll and a reconnect. The agent still serves this faithfully; the
    /// method stays because trait order is wire format.
    async fn next_pairing() -> Option<PairingUpdate>;
    /// Atomically fetch status and the latest inventory for the GUI poll loop.
    ///
    /// Appended for protocol v4. Keep future methods append-only; method order
    /// is wire-sensitive (see [`Self::protocol_version`]).
    async fn snapshot() -> AgentSnapshot;
    /// Drain the events the hook has observed since the last poll, for the GUI's
    /// live event monitor. The first poll enables monitoring; the agent
    /// auto-disables it once polls stop (the GUI closed the panel or died), so
    /// there is no explicit stop. Its position is retained before the Actions
    /// Ring methods appended by protocol v13/v14.
    async fn poll_event_monitor() -> Vec<MonitorEvent>;
    /// Apply a semantic standalone-light command to a raw HID route.
    async fn set_light(route: DeviceRoute, command: LightCommand) -> Result<(), WriteError>;
    /// Manually override effective power for a camera-linked light until the
    /// next aggregate camera-use transition.
    async fn set_light_manual_power(route: DeviceRoute, enabled: bool) -> Result<(), WriteError>;
    /// Long-poll the next Actions Ring invocation.
    ///
    /// Superseded by [`Agent::observe_action_ring`], which reports the showing
    /// ring as state: an overlay that restarts mid-ring then paints the live one
    /// instead of having missed its invocation. The method stays because trait
    /// order is wire format.
    async fn next_action_ring() -> Option<ActionRingInvocation>;
    /// Report a changed highlighted slot for optional haptic feedback.
    async fn action_ring_hover(
        session_id: u64,
        slot: ActionRingSlot,
    ) -> Result<(), ActionRingCommandError>;
    /// Execute the snapshotted action in `slot` and consume the session.
    async fn action_ring_activate(
        session_id: u64,
        slot: ActionRingSlot,
    ) -> Result<(), ActionRingCommandError>;
    /// Close a ring without executing an action.
    async fn action_ring_cancel(session_id: u64);
    /// Identity of this agent *run* — the Actions Ring overlay latches it and
    /// exits when it changes, so a helper orphaned by an agent restart yields
    /// the `overlay.lock` role instead of wedging its replacement out of it
    /// (#621, #644).
    ///
    /// **Frozen.** Both halves of [`Identity`] are plain `u64`s and this
    /// method's position never changes, so any past or future build can read
    /// it. New facts about the agent go on a new method or in [`AgentStatus`],
    /// never in here — an identity a helper cannot decode is an identity that
    /// cannot tell it to leave.
    async fn identity() -> Identity;
    /// Block until the agent's observable state differs from `since`, then
    /// return it whole.
    ///
    /// This is the state channel the GUI runs on. The *timing* is edge-driven —
    /// the agent answers the moment one of its watchers changes something — but
    /// the *content* is always the complete current state, never a delta, so a
    /// client converges from any starting point (a fresh window, a reconnect, an
    /// agent restart) by asking once with the last generation it saw, or `0`.
    /// That is what keeps the protocol free of subscriptions, replay, and
    /// gap detection: nothing has to be remembered on either side.
    ///
    /// With nothing to report the agent answers after [`OBSERVE_HOLD`] with the
    /// unchanged state, which doubles as a liveness heartbeat — an agent that is
    /// hung rather than gone stops answering, while a dead one drops the socket.
    async fn observe(since: Generation) -> Observation;
    /// Block until the ring the overlay should be showing differs from `since`,
    /// then return it. Same contract as [`Agent::observe`] — whole state, hold
    /// window, `0` for "seen nothing" — over the ring's own cell.
    async fn observe_action_ring(since: Generation) -> RingObservation;
    /// Declare what kind of client this connection is. Informational for an
    /// armed agent, load-bearing for a dormant one: the macOS dormancy gate
    /// arms only on [`ClientKind::Gui`]. The takeover probe never declares —
    /// it speaks only [`Agent::protocol_version`] — and so never arms.
    async fn declare_client(kind: ClientKind);
    /// Read the current HiResWheel reporting mode from `route`.
    async fn read_wheel(route: DeviceRoute) -> Result<ScrollWheelMode, WriteError>;
    /// Read the current keyboard-backlight state from `route`.
    async fn read_backlight(route: DeviceRoute) -> Result<BacklightState, WriteError>;
    /// Read the current keyboard Fn-lock state from `route`.
    async fn read_fn_lock(route: DeviceRoute) -> Result<FnLockState, WriteError>;
    /// Write keyboard Fn-lock on `route` now and answer with the state the
    /// keyboard echoes back, so the GUI shows what the keyboard took rather
    /// than what it asked for.
    async fn set_fn_lock(route: DeviceRoute, fn_lock: bool) -> Result<FnLockState, WriteError>;
    /// Remove the device `route` names from the receiver it is paired to, so a
    /// forgotten device stops coming back with the next inventory. The device
    /// must pair again to reach this host through that receiver. Refused with
    /// [`PairingFailure::ReceiverBusy`] while a pairing session holds the
    /// receiver, and with [`PairingFailure::ReceiverNotFound`] for a route
    /// that names no receiver slot or a receiver that is not connected.
    async fn unpair_device(route: DeviceRoute) -> Result<(), PairingFailure>;
    /// Read the report rate of the mouse on `route` and every rate it lists
    /// for its current connection.
    async fn read_report_rate(route: DeviceRoute) -> Result<ReportRateInfo, WriteError>;
    /// Write the report rate of the mouse on `route` now and answer with what
    /// it reads back. A rate the mouse does not list is refused with
    /// [`WriteError::ReportRateUnsupported`] before anything is written; one
    /// it acknowledges but does not keep — an onboard profile owns the rate —
    /// with [`WriteError::ReportRateNotApplied`].
    async fn set_report_rate(
        route: DeviceRoute,
        rate: ReportRate,
    ) -> Result<ReportRateInfo, WriteError>;
    /// Apply one backlight change to the keyboard on `route` and answer with
    /// the backlight it reads back. A change the keyboard does not offer is
    /// refused with [`WriteError::BacklightChangeUnsupported`] before anything
    /// is written; one it acknowledges but does not keep with
    /// [`WriteError::BacklightNotApplied`]. The keyboard stores the result
    /// itself, so nothing is persisted or replayed.
    async fn set_backlight(
        route: DeviceRoute,
        change: BacklightChange,
    ) -> Result<BacklightState, WriteError>;

    /// Read the Easy-Switch host slots of the device on `route`: which are
    /// paired, how each reaches its computer, and the name and OS that
    /// computer recorded (`0x1815 HostsInfo`).
    async fn read_easy_switch_hosts(route: DeviceRoute) -> Result<EasySwitchHosts, WriteError>;

    /// Name the computer on Easy-Switch `slot` (zero-based) of the device on
    /// `route` and answer with the slots it reads back. A device that cannot
    /// rename, an empty slot and a name that does not fit are refused with
    /// [`WriteError::HostRenameUnsupported`], [`WriteError::HostSlotEmpty`]
    /// and [`WriteError::HostNameRejected`] before anything is written; a
    /// name the device acknowledges but does not keep with
    /// [`WriteError::HostNameNotApplied`]. The device stores the name itself,
    /// so nothing is persisted or replayed.
    async fn rename_easy_switch_host(
        route: DeviceRoute,
        slot: u8,
        name: String,
    ) -> Result<EasySwitchHosts, WriteError>;
    /// Re-read `config.toml` after the GUI saved it, as
    /// [`Agent::reload_config`] does, except for changes made on lights. The
    /// GUI writes a light it changes, and that write already takes the change
    /// on the light. So this reload keeps such a change unless the save holds
    /// its value, the save removes the control's value, or `saved.chosen`
    /// names the control: the user set it while the light could not be
    /// written. This holds only for the file the GUI wrote: a file at another
    /// revision than `saved.revision` was edited since, and loads as
    /// [`Agent::reload_config`] loads it.
    async fn reload_saved_config(saved: SavedConfig) -> Result<(), ConfigReloadError>;
    /// Block until the transient keyboard-backlight indicator changes.
    async fn observe_backlight(since: Generation) -> BacklightObservation;

    /// Long-poll the notices the overlay should be showing. Answers as soon
    /// as they differ from generation `since`, or with the unchanged notices
    /// after [`OBSERVE_HOLD`]. Pass `0` to read the current notices at once.
    async fn observe_notices(since: Generation) -> NoticeObservation;

    /// Long-poll the lock-key indicator. Answers as soon as it differs from
    /// generation `since`, or with the unchanged indicator after
    /// [`OBSERVE_HOLD`]. Pass `0` to read the current indicator at once.
    async fn observe_lock_keys(since: Generation) -> LockKeyObservation;

    /// Read the pointer speed of the mouse on `route` (HID++ `0x2205`). A
    /// reading outside [`PointerSpeed`]'s range comes back clamped into it.
    async fn read_pointer_speed(route: DeviceRoute) -> Result<PointerSpeed, WriteError>;
    /// Write the pointer speed of the mouse on `route` now and answer with
    /// what it reads back. The write ends precision mode on that mouse, so
    /// the pointer moves at the speed the settings app shows.
    async fn set_pointer_speed(
        route: DeviceRoute,
        speed: PointerSpeed,
    ) -> Result<PointerSpeed, WriteError>;

    /// Read the press force of the force-sensing button on `route` (HID++
    /// `0x19c0`), with the range the device accepts and whether software may
    /// change it.
    async fn read_force_sensing(route: DeviceRoute) -> Result<ForceSensingInfo, WriteError>;
    /// Write the press force of the force-sensing button on `route` now and
    /// answer with what it reads back. A force outside the device's range is
    /// clamped into it. A button that does not let software change its force
    /// is refused with [`WriteError::ForceSensingUnchangeable`] before
    /// anything is written; a force the device acknowledges but does not keep
    /// with [`WriteError::ForceSensingNotApplied`].
    async fn set_force_sensing(
        route: DeviceRoute,
        force: u16,
    ) -> Result<ForceSensingInfo, WriteError>;
    /// Read raw Disable Keys capabilities and current state for `route`.
    async fn read_disable_keys(route: DeviceRoute) -> Result<DisableKeysState, WriteError>;
    /// Replace the desired known disabled-key set for `route`.
    async fn set_disable_keys(
        route: DeviceRoute,
        desired: DisableKeysMask,
    ) -> Result<DisableKeysState, WriteError>;
    /// Re-read a GUI save and report whether its exact revision was still on
    /// disk. Unlike [`Self::reload_saved_config`], callers use this to
    /// reconcile presentation after another writer replaced the saved file.
    ///
    /// This method is appended to preserve the existing service-method order.
    async fn reload_saved_config_with_verdict(
        saved: SavedConfig,
    ) -> Result<SavedConfigVerdict, ConfigReloadError>;

    /// Read a G-series mouse's onboard memory.
    async fn read_onboard(route: DeviceRoute) -> Result<OnboardState, WriteError>;

    /// Switch the device on `route` to the zero-based Easy-Switch slot `host`
    /// through HID++ `0x1814 ChangeHost`.
    ///
    /// The agent refuses a slot beyond the device's channel count with
    /// [`WriteError::HostOutOfRange`], and a slot `0x1815 HostsInfo` reports
    /// as unpaired with [`WriteError::HostSlotEmpty`]; nothing is written
    /// then. `Ok` means the device already used `host` or the fire-and-forget
    /// write was issued. It does not mean the device arrived: once the write
    /// takes effect, its radio link has left this computer.
    async fn switch_host(route: DeviceRoute, host: u8) -> Result<(), WriteError>;

    /// Read the sidetone level of the headset on `route` (HID++ `0x8300`).
    async fn read_sidetone(route: DeviceRoute) -> Result<SidetoneLevel, WriteError>;
    /// Write the sidetone level of the headset on `route` now and answer with
    /// the level the headset confirms. The headset keeps it across power
    /// cycles, so nothing is saved to the config.
    async fn set_sidetone(
        route: DeviceRoute,
        level: SidetoneLevel,
    ) -> Result<SidetoneLevel, WriteError>;

    /// This computer's Flow identity. The agent creates the machine key on
    /// first use, so this works before pairing is opened or Flow enabled.
    async fn read_flow_identity() -> Result<FlowIdentity, FlowPairingCommandError>;
    /// Open Flow pairing: this computer appears in the nearby list of other
    /// computers with pairing open, lists them in [`FlowStatus::pairing`],
    /// and accepts one of them pairing with it. Pairing closes itself after
    /// ten minutes without an attempt; calling this again while it is open
    /// keeps it open and changes nothing else.
    async fn start_flow_pairing() -> Result<(), FlowPairingCommandError>;
    /// Start pairing with `target`. Refused while another attempt runs; after
    /// [`FlowPairingPhase::Paired`] or [`FlowPairingPhase::Failed`] it starts
    /// a new attempt.
    async fn pair_flow_peer(target: FlowPairTarget) -> Result<(), FlowPairingCommandError>;
    /// The user confirmed that both computers show the same code, in
    /// [`FlowPairingPhase::ShowingCode`].
    async fn confirm_flow_pairing() -> Result<(), FlowPairingCommandError>;
    /// End the current attempt, telling the other computer the user
    /// cancelled, or dismiss its result. Pairing stays open and shows the
    /// nearby computers again.
    async fn cancel_flow_pairing() -> Result<(), FlowPairingCommandError>;
    /// Close pairing, cancelling an attempt in progress.
    async fn stop_flow_pairing();
    /// What the app switcher designer fills its preview from: the open windows,
    /// the app rows, and the icon file of each app named in `icon_ids` that is
    /// installed. Appended last so older clients keep their method numbers.
    async fn switcher_sources(icon_ids: Vec<String>) -> SwitcherSources;
    /// Click the tile at `slot` of row `row` on the click-mode switcher canvas:
    /// run what the tile does and take the canvas down. A tile that is no longer
    /// shown is ignored. Appended after `switcher_sources`.
    async fn switcher_pick(row: u16, slot: u16);
    /// Close the click-mode switcher canvas without choosing a tile. Appended
    /// after `switcher_sources`.
    async fn switcher_close();
    /// Show page `page` on the click-mode switcher canvas, keeping it open:
    /// the page tab was clicked. Ignored when no canvas is open. Appended
    /// after `switcher_close`.
    async fn switcher_page(page: u8);

    /// Long-poll the clipboard panel. Answers as soon as it differs from
    /// generation `since`, or unchanged after [`OBSERVE_HOLD`]. Pass `0` to
    /// read it at once. This and the methods after it are appended last.
    async fn observe_clipboard(since: Generation) -> ClipboardObservation;
    /// What the clipboard history is doing: counts and state, no contents.
    async fn clipboard_status() -> ClipboardRuntimeStatus;
    /// Search the history and return one page of previews. `mode` overrides
    /// the configured search mode.
    async fn clipboard_search(
        query: String,
        mode: Option<ClipSearchMode>,
        offset: u32,
        limit: u32,
    ) -> ClipboardPage;
    /// The full text or files of one item, for its preview.
    async fn clipboard_preview(id: ClipId) -> Option<ClipboardPreviewData>;
    /// Copy an item and close the panel. `plain` overrides whether formatting
    /// is dropped.
    async fn clipboard_choose(id: ClipId, plain: Option<bool>) -> Result<(), ClipboardError>;
    /// Copy an item, close the panel and paste into the app it was opened
    /// over. Only copies when pasting is unsafe or not allowed.
    async fn clipboard_paste(
        id: ClipId,
        plain: Option<bool>,
    ) -> Result<PasteOutcome, ClipboardError>;
    /// Pin or unpin an item; `None` toggles. Answers its pin letter, or the
    /// outer `None` when there is no such item.
    async fn clipboard_pin(id: ClipId, pinned: Option<bool>) -> Option<Option<char>>;
    /// Give an item a title; `None` or blank removes it. Answers whether the
    /// item exists.
    async fn clipboard_rename(id: ClipId, title: Option<String>) -> bool;
    /// Delete one item. Answers whether it existed.
    async fn clipboard_delete(id: ClipId) -> bool;
    /// Clear the history and answer how many items went.
    async fn clipboard_clear(scope: ClearScope) -> u32;
    /// Pause or resume recording.
    async fn clipboard_set_paused(paused: bool);
    /// Skip the next copy, or stop skipping it.
    async fn clipboard_set_ignore_next(ignore: bool);
    /// Stop recording copies from the app an item came from, and save that
    /// choice. Answers the app's id, or `None` when nothing changed.
    async fn clipboard_ignore_app_of(id: ClipId) -> Option<String>;
    /// Open the panel over the app in front, or close it.
    async fn clipboard_toggle_panel();
    /// Close the panel; `origin` is where it stood, for the next opening.
    async fn clipboard_close(origin: Option<(i32, i32)>);
    /// Read the pasteboard permission again.
    async fn clipboard_refresh_permission() -> PasteboardPermission;
    /// Import the history of Maccy and answer how many items came in: from
    /// Maccy's own container, or from `store`, a directory holding a copy of
    /// its `Storage.sqlite` that a client with access to Maccy's data staged.
    async fn clipboard_import_maccy(
        store: Option<std::path::PathBuf>,
    ) -> Result<u32, MaccyImportError>;
    /// Run a clipboard action from the App Switcher's Clipboard section.
    async fn switcher_clipboard_action(
        action: SwitcherClipboardAction,
    ) -> Result<(), ClipboardError>;

    /// Long-poll the native Workspaces subsystem. Answers as soon as it differs
    /// from `since`, or unchanged after [`OBSERVE_HOLD`]. Pass `0` to read at once.
    async fn observe_workspaces(since: Generation) -> WorkspaceObservation;
    /// Run a workspace action from the App Switcher's Workspaces section.
    async fn switcher_workspace_action(
        action: SwitcherWorkspaceAction,
    ) -> Result<(), openlogi_workspaces_core::wire::WorkspaceError>;
    /// Snapshot of current Workspace subsystem status (profiles, displays, SkyLight).
    async fn workspace_status() -> Box<openlogi_workspaces_core::wire::WorkspaceSnapshot>;
    /// Enumerate live Spaces per display in Mission Control order.
    async fn workspace_spaces() -> Result<
        Vec<openlogi_workspaces_core::model::DisplaySpaces>,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;
    /// Enumerate live open windows (AX titles + frames + Spaces).
    async fn workspace_windows_list() -> Result<
        Vec<openlogi_workspaces_core::restore::LiveWindow>,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;
    /// List compact summaries of all saved Workspace profiles.
    async fn workspace_profiles_list() -> Result<
        Vec<openlogi_workspaces_core::profile::WorkspaceProfileSummary>,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;
    /// Fetch one full saved Workspace profile by UUID.
    async fn workspace_profile_get(
        id: uuid::Uuid,
    ) -> Result<
        Box<openlogi_workspaces_core::profile::WorkspaceProfile>,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;
    /// Save or update a Workspace profile on disk.
    async fn workspace_profile_save(
        profile: Box<openlogi_workspaces_core::profile::WorkspaceProfile>,
    ) -> Result<(), openlogi_workspaces_core::wire::WorkspaceError>;
    /// Soft-delete a Workspace profile (moves it to trash for undo).
    async fn workspace_profile_delete(
        id: uuid::Uuid,
    ) -> Result<(), openlogi_workspaces_core::wire::WorkspaceError>;
    /// Restore a previously soft-deleted Workspace profile from trash.
    async fn workspace_profile_restore_deleted(
        id: uuid::Uuid,
    ) -> Result<
        Box<openlogi_workspaces_core::profile::WorkspaceProfile>,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;
    /// Capture live windows (optionally filtered by `selectors`) as a new profile.
    async fn workspace_profile_capture(
        name: String,
        selectors: Vec<openlogi_workspaces_core::wire::CaptureSelector>,
    ) -> Result<
        Box<openlogi_workspaces_core::profile::WorkspaceProfile>,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;
    /// Build a dry-run restore plan for `id` with `scope`.
    async fn workspace_profile_plan(
        id: uuid::Uuid,
        scope: openlogi_workspaces_core::restore::RestoreScope,
    ) -> Result<
        Box<openlogi_workspaces_core::restore::RestorePlan>,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;
    /// Execute (or dry-run) a Workspace profile restore.
    async fn workspace_profile_run(
        id: uuid::Uuid,
        scope: openlogi_workspaces_core::restore::RestoreScope,
        dry_run: bool,
    ) -> Result<
        Box<openlogi_workspaces_core::restore::RestoreReport>,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;
    /// Request cooperative cancellation of the currently running restore.
    async fn workspace_profile_cancel_run() -> bool;
    /// Compare a saved Workspace profile against live desktop state.
    async fn workspace_profile_verify(
        id: uuid::Uuid,
    ) -> Result<
        Box<openlogi_workspaces_core::wire::WorkspaceCompareReport>,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;
    /// Export a Workspace profile as pretty-printed JSON.
    async fn workspace_profile_export(
        id: uuid::Uuid,
    ) -> Result<String, openlogi_workspaces_core::wire::WorkspaceError>;
    /// Import a Workspace profile from JSON (native or legacy Windows Manager schema).
    async fn workspace_profile_import(
        json: String,
    ) -> Result<
        Box<openlogi_workspaces_core::profile::WorkspaceProfile>,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;
    /// Import profiles from a legacy Windows Manager Application Support directory.
    async fn workspace_import_legacy(
        dir: Option<std::path::PathBuf>,
    ) -> Result<u32, openlogi_workspaces_core::wire::WorkspaceError>;

    /// Long-poll the Snap-on-Drag HUD. Answers as soon as it differs from
    /// `since`, or unchanged after [`OBSERVE_HOLD`]. Pass `0` to read at once.
    async fn observe_snap_overlay(since: Generation) -> SnapOverlayObservation;

    /// Apply a [`WindowPlacement`](openlogi_core::workspaces::WindowPlacement)
    /// to a live window (`Frontmost`, `UnderPointer`, or explicit window id).
    async fn workspace_window_apply(
        target: openlogi_workspaces_core::wire::WindowTarget,
        placement: openlogi_core::workspaces::WindowPlacement,
    ) -> Result<openlogi_workspaces_core::model::Rect, openlogi_workspaces_core::wire::WorkspaceError>;

    /// Create one new macOS Desktop Space on `display_uuid` via Mission Control.
    /// Returns `Ok(true)` if added, `Ok(false)` if skipped (e.g. under Stage Manager).
    async fn workspace_desktop_add(
        display_uuid: String,
    ) -> Result<bool, openlogi_workspaces_core::wire::WorkspaceError>;

    /// Apply explicit live window frames in one batch, pushing an undo entry.
    async fn workspace_live_apply(
        placements: Vec<openlogi_workspaces_core::wire::LivePlacement>,
    ) -> Result<usize, openlogi_workspaces_core::wire::WorkspaceError>;

    /// Rank auto-layout suggestions for the arrangeable live windows on `display_uuid`.
    async fn workspace_live_suggestions(
        display_uuid: String,
    ) -> Result<
        Vec<openlogi_workspaces_core::arrange::ArrangeSuggestion>,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;

    /// Auto-layout arrangeable live windows on `display_uuid` using `preset`.
    async fn workspace_live_auto_layout(
        display_uuid: String,
        preset: openlogi_core::workspaces::AutoLayoutPreset,
    ) -> Result<usize, openlogi_workspaces_core::wire::WorkspaceError>;

    /// Undo the latest live window change (from Live Mode, HUD, or window menu).
    async fn workspace_live_undo() -> Result<usize, openlogi_workspaces_core::wire::WorkspaceError>;

    /// Dismiss any open Arrange HUD or pointer Window Menu overlay.
    async fn workspace_live_dismiss_overlays();

    /// List compact summaries of all saved Launch Shortcuts.
    async fn workspace_shortcuts_list() -> Result<
        Vec<openlogi_workspaces_core::shortcut::LaunchShortcutSummary>,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;

    /// Load a single full Launch Shortcut by UUID.
    async fn workspace_shortcut_get(
        id: uuid::Uuid,
    ) -> Result<
        openlogi_workspaces_core::shortcut::LaunchShortcut,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;

    /// Save or update a Launch Shortcut atomically on disk and refresh hotkeys.
    async fn workspace_shortcut_save(
        shortcut: openlogi_workspaces_core::shortcut::LaunchShortcut,
    ) -> Result<(), openlogi_workspaces_core::wire::WorkspaceError>;

    /// Move a saved Launch Shortcut to Trash and refresh hotkeys.
    async fn workspace_shortcut_delete(
        id: uuid::Uuid,
    ) -> Result<(), openlogi_workspaces_core::wire::WorkspaceError>;

    /// Run a saved Launch Shortcut against the current live displays/windows.
    async fn workspace_shortcut_run(
        id: uuid::Uuid,
    ) -> Result<
        openlogi_workspaces_core::shortcut::ShortcutRunReport,
        openlogi_workspaces_core::wire::WorkspaceError,
    >;

    /// Report that the pointer left every slot of the ring, so releasing the
    /// held trigger cancels instead of choosing the slot last reported by
    /// [`Agent::action_ring_hover`].
    async fn action_ring_unhover(session_id: u64) -> Result<(), ActionRingCommandError>;
}
