//! The agent's macOS AppKit loop, menu-bar item, and login-session observer.
//!
//! The always-on agent hosts the menu bar (the GUI is on-demand). The item
//! carries GUI-directed actions ("Show Main Window", Settings, About, Check for
//! Updates) and "Quit OpenLogi"; the GitHub/help links live in the GUI's own
//! menu bar, not here. Clicks fire on the main thread's AppKit run loop.
//!
//! GUI-directed actions open [`DeeplinkCommand`] `openlogi://` URLs which macOS
//! delivers to the GUI via Apple Events — works for both cold start (app
//! launched then URL delivered) and warm reactivation (URL delivered to the
//! running app).
//!
//! The device-I/O gate itself lives in `activity_macos`; this file only
//! forwards the `NSWorkspace` session edges (fast user switching) to it and
//! sequences the launch hold around `finishLaunching`.
//!
//! macOS-only. AppKit objects are `Retained<T>` (no #99-style leaks); the run
//! loop owns the main thread for the agent's lifetime.

#![expect(
    unsafe_code,
    reason = "objc2 calls: super-init, action targets, and selector-based workspace notifications"
)]

use std::cell::RefCell;
use std::sync::Arc;

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSImage, NSMenuItem, NSRunningApplication,
    NSStatusItem, NSWorkspace, NSWorkspaceSessionDidBecomeActiveNotification,
    NSWorkspaceSessionDidResignActiveNotification,
};
use objc2_foundation::{NSNotification, NSString};
use openlogi_agent_core::clipboard::ClipboardManager;
use openlogi_agent_core::observable::ObservableState;
use openlogi_core::brand::{self, DeeplinkCommand};
use openlogi_core::clipboard::ClearScope;
use openlogi_core::config::AppIcon;
use openlogi_hid::DeviceIoSignal;
use openlogi_workspaces_core::profile::WorkspaceProfileSummary;
use openlogi_workspaces_core::restore::RestoreScope;
use openlogi_workspaces_core::shortcut::LaunchShortcutSummary;
use tracing::{info, warn};
use uuid::Uuid;

use crate::activity_macos::{self, ActivityGate};
use crate::clipboard;
use crate::shutdown::{self, ShutdownRequestSender};
use crate::status_item;

/// The installed menu-bar item plus the action target its menu items weakly
/// reference — everything a later config reload needs to restyle the icon or
/// rebuild the menu in a new language.
struct TrayState {
    item: Retained<NSStatusItem>,
    target: Retained<MenuTarget>,
}

thread_local! {
    /// The installed tray state, kept where a later config reload can find it.
    /// A `thread_local` rather than a global: everything that touches it runs
    /// on the main thread, which is the same thread that installed it, so the
    /// affinity AppKit demands is the affinity the storage already has.
    static TRAY: RefCell<Option<TrayState>> = const { RefCell::new(None) };
    /// The clipboard items' state, once the agent is armed.
    static CLIPBOARD: RefCell<Option<ClipboardMenu>> = const { RefCell::new(None) };
    /// The workspaces items' state, once the agent is armed.
    static WORKSPACES: RefCell<Option<WorkspacesMenu>> = const { RefCell::new(None) };
    /// Where menu actions hand process termination to the async lifecycle.
    /// Kept separately because the AppKit loop still exists when the status
    /// item is hidden by preference.
    static SHUTDOWN_TX: RefCell<Option<ShutdownRequestSender>> = const { RefCell::new(None) };
}

/// The menu-bar glyph for `icon`: a monochrome template the system tints for
/// the current menu bar, not the app icon itself — which is why these are
/// hand-drawn silhouettes rather than renders of the Icon Composer documents.
const fn glyph(icon: AppIcon) -> &'static [u8] {
    match icon {
        AppIcon::Openlogi => include_bytes!("../assets/tray-icon@2x.png"),
        AppIcon::Prism => include_bytes!("../assets/tray-icon-prism@2x.png"),
    }
}

/// Point the menu-bar item at `icon`'s glyph, so picking an app icon changes
/// every surface that shows one rather than all but this.
///
/// Callable from anywhere: the work hops to the main queue, where AppKit lives
/// and where the status item was installed. A no-op when the item is hidden or
/// the loop never started.
pub fn set_icon(icon: AppIcon) {
    DispatchQueue::main().exec_async(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        TRAY.with_borrow(|state| {
            if let Some(state) = state.as_ref() {
                status_item::set_png_icon(&state.item, mtm, glyph(icon), "OpenLogi");
            }
        });
    });
}

/// Rebuild the menu-bar menu with the current locale's titles, after a config
/// reload switched the interface language. Same shape as [`set_icon`]: the
/// work hops to the main queue, and a hidden item is a no-op.
pub fn relocalize() {
    DispatchQueue::main().exec_async(|| {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        TRAY.with_borrow(|state| {
            if let Some(state) = state.as_ref() {
                // The status item retains the menu; the fresh one replaces the
                // old wholesale so titles, order, and key equivalents cannot
                // drift from `build_menu`.
                let menu = build_menu(mtm, &state.target);
                state.item.setMenu(Some(&menu));
            }
        });
    });
}

/// Show or hide the menu-bar item to match the "Show in menu bar" setting,
/// after a config reload — so the toggle applies without an agent restart.
/// Same shape as [`set_icon`]: the work hops to the main queue. Installing
/// an already-shown item or removing a hidden one is a no-op.
pub fn set_visible(show: bool, app_icon: AppIcon) {
    DispatchQueue::main().exec_async(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let installed = TRAY.with_borrow(Option::is_some);
        if show && !installed {
            install_status_item(mtm, app_icon);
        } else if !show && let Some(state) = TRAY.take() {
            status_item::remove_status_item(&state.item);
            info!("menu-bar item removed");
        }
    });
}

/// Run `work` with the observable state, once the agent is armed.
fn with_clipboard(work: impl FnOnce(&Arc<ObservableState>)) {
    CLIPBOARD.with_borrow(|state| {
        if let Some(state) = state {
            work(&state.observable);
        }
    });
}

/// What the menu shows of the clipboard history.
struct ClipboardMenu {
    observable: Arc<ObservableState>,
    enabled: bool,
    paused: bool,
    ignoring_next: bool,
}

/// Keep the menu's clipboard items in step with the history, for the life of
/// the process. Must be called inside a Tokio runtime.
pub fn follow_clipboard(observable: Arc<ObservableState>) {
    tokio::spawn(async move {
        let mut revisions = observable.clipboard().subscribe();
        let mut shown = None;
        loop {
            if let Some(status) =
                clipboard::blocking(&observable, ClipboardManager::menu_state).await
                && shown != Some(status)
            {
                shown = Some(status);
                let (enabled, paused, ignoring_next) = status;
                let observable = Arc::clone(&observable);
                DispatchQueue::main().exec_async(move || {
                    CLIPBOARD.set(Some(ClipboardMenu {
                        observable,
                        enabled,
                        paused,
                        ignoring_next,
                    }));
                });
                relocalize();
            }
            if revisions.changed().await.is_err() {
                return;
            }
        }
    });
}

/// What the menu shows of the Workspaces subsystem (Accessibility status + saved profiles).
struct WorkspacesMenu {
    observable: Arc<ObservableState>,
    accessibility_granted: bool,
    profiles: Vec<WorkspaceProfileSummary>,
    shortcuts: Vec<LaunchShortcutSummary>,
    last_restored: Option<Uuid>,
    capturing_in_3s: bool,
}

/// Keep the menu's Workspaces items (Accessibility status + saved profiles) in
/// step with live changes. Must be called inside a Tokio runtime.
pub fn follow_workspaces(observable: Arc<ObservableState>) {
    tokio::spawn(async move {
        let mut generation = 0_u64;
        loop {
            let obs = observable.workspaces().observe(generation).await;
            let changed = obs.generation != generation;
            generation = obs.generation;
            if changed {
                let acc = obs.snapshot.accessibility_granted;
                let profiles = obs.snapshot.profiles.clone();
                let shortcuts = obs.snapshot.shortcuts.clone();
                let last_restored = obs.snapshot.last_restored_profile;
                let obs_clone = Arc::clone(&observable);
                DispatchQueue::main().exec_async(move || {
                    let prev_countdown =
                        WORKSPACES.with_borrow(|s| s.as_ref().is_some_and(|w| w.capturing_in_3s));
                    WORKSPACES.set(Some(WorkspacesMenu {
                        observable: obs_clone,
                        accessibility_granted: acc,
                        profiles,
                        shortcuts,
                        last_restored,
                        capturing_in_3s: prev_countdown,
                    }));
                });
                relocalize();
            }
        }
    });
}

/// Run `work` with the workspaces observable state, once the agent is armed.
fn with_workspaces(work: impl FnOnce(&WorkspacesMenu)) {
    WORKSPACES.with_borrow(|state| {
        if let Some(state) = state {
            work(state);
        }
    });
}

#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive match or pipeline over its cases; each step is short and splitting would only move them apart"
)]
fn add_workspace_items(menu: &objc2_app_kit::NSMenu, mtm: MainThreadMarker, target: &MenuTarget) {
    WORKSPACES.with_borrow(|state| {
        let Some(ws) = state.as_ref() else {
            return;
        };

        // Accessibility status row (mirrors Windows Manager's top status row).
        if ws.accessibility_granted {
            let acc_item = status_item::new_info_item(mtm, "Accessibility access allowed");
            status_item::set_sf_symbol(&acc_item, "checkmark.circle.fill");
            menu.addItem(&acc_item);
        } else {
            let acc_item = status_item::new_action_item(
                mtm,
                "Accessibility access needed — Open Setup…",
                sel!(openSetup:),
                target,
                "",
            );
            status_item::set_sf_symbol(&acc_item, "exclamationmark.triangle.fill");
            menu.addItem(&acc_item);
        }
        status_item::add_separator(menu, mtm);

        // Saved Workspace profiles (1-click restore straight from the menu bar).
        if ws.profiles.is_empty() {
            let empty = status_item::new_info_item(mtm, "No saved workspace profiles yet");
            menu.addItem(&empty);
        } else {
            for (idx, prof) in ws.profiles.iter().enumerate() {
                let disp_count = prof.display_count.max(1);
                let shortcut_suffix = prof.hotkey.as_ref().map_or_else(String::new, |combo| {
                    format!("   {}", combo.compact_macos_label())
                });
                let title = format!(
                    "Run {}  ({}w · {}m){shortcut_suffix}",
                    prof.name, prof.window_count, disp_count
                );
                let tag = isize::try_from(idx).unwrap_or(isize::MAX);
                let item = status_item::new_tagged_action_item(
                    mtm,
                    &title,
                    sel!(runWorkspaceProfile:),
                    target,
                    tag,
                );
                status_item::set_sf_symbol(&item, "play.fill");
                if ws.last_restored == Some(prof.id) {
                    item.setState(objc2_app_kit::NSControlStateValueOn);
                }
                if !ws.accessibility_granted {
                    item.setEnabled(false);
                }
                menu.addItem(&item);
            }
        }
        if !ws.shortcuts.is_empty() {
            status_item::add_separator(menu, mtm);
            for (idx, sc) in ws.shortcuts.iter().enumerate() {
                let shortcut_suffix = sc.hotkey.as_ref().map_or_else(String::new, |combo| {
                    format!("   {}", combo.compact_macos_label())
                });
                let title = format!("Run {}{shortcut_suffix}", sc.name);
                let tag = isize::try_from(idx).unwrap_or(isize::MAX);
                let item = status_item::new_tagged_action_item(
                    mtm,
                    &title,
                    sel!(runWorkspaceShortcut:),
                    target,
                    tag,
                );
                status_item::set_sf_symbol(&item, "bolt.fill");
                if !ws.accessibility_granted {
                    item.setEnabled(false);
                }
                menu.addItem(&item);
            }
        }
        status_item::add_separator(menu, mtm);

        // Capture actions matching Windows Manager's menu bar exactly:
        // 1. Capture Current Workspace…
        // 2. Choose What to Save…
        // 3. Capture in 3 Seconds
        let cap_now = status_item::new_action_item(
            mtm,
            "Capture Current Workspace…",
            sel!(captureCurrentWorkspace:),
            target,
            "",
        );
        status_item::set_sf_symbol(&cap_now, "camera.viewfinder");
        cap_now.setEnabled(ws.accessibility_granted);
        menu.addItem(&cap_now);

        let cap_choose = status_item::new_action_item(
            mtm,
            "Choose What to Save…",
            sel!(chooseWhatToSave:),
            target,
            "",
        );
        status_item::set_sf_symbol(&cap_choose, "checklist");
        cap_choose.setEnabled(ws.accessibility_granted);
        menu.addItem(&cap_choose);

        let cap_3s_label = if ws.capturing_in_3s {
            "Capturing in 3 Seconds…"
        } else {
            "Capture in 3 Seconds"
        };
        let cap_3s = status_item::new_action_item(
            mtm,
            cap_3s_label,
            sel!(captureInThreeSeconds:),
            target,
            "",
        );
        status_item::set_sf_symbol(&cap_3s, "timer");
        cap_3s.setEnabled(ws.accessibility_granted && !ws.capturing_in_3s);
        menu.addItem(&cap_3s);
        status_item::add_separator(menu, mtm);

        // Open Profile Studio + Setup…
        let open_studio = status_item::new_action_item(
            mtm,
            "Open Workspaces Studio",
            sel!(openWorkspacesStudio:),
            target,
            "",
        );
        status_item::set_sf_symbol(&open_studio, "rectangle.3.group");
        menu.addItem(&open_studio);

        let setup = status_item::new_action_item(mtm, "Setup…", sel!(openSetup:), target, "");
        status_item::set_sf_symbol(&setup, "sparkles");
        menu.addItem(&setup);
        status_item::add_separator(menu, mtm);
    });
}

/// Add the clipboard items, when the history is on.
fn add_clipboard_items(menu: &objc2_app_kit::NSMenu, mtm: MainThreadMarker, target: &MenuTarget) {
    CLIPBOARD.with_borrow(|state| {
        let Some(state) = state.as_ref().filter(|state| state.enabled) else {
            return;
        };
        let items = [
            ("clipboard.menu_history", sel!(clipboardHistory:), false),
            ("clipboard.menu_pause", sel!(clipboardPause:), state.paused),
            (
                "clipboard.menu_ignore_next",
                sel!(clipboardIgnoreNext:),
                state.ignoring_next,
            ),
            ("clipboard.menu_clear", sel!(clipboardClear:), false),
        ];
        for (key, action, checked) in items {
            let item = status_item::new_action_item(mtm, &rust_i18n::t!(key), action, target, "");
            if checked {
                item.setState(objc2_app_kit::NSControlStateValueOn);
            }
            menu.addItem(&item);
        }
        status_item::add_separator(menu, mtm);
    });
}

struct SessionTargetIvars {
    gate: Arc<ActivityGate>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and `SessionTarget`
    // does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = SessionTargetIvars]
    #[name = "OpenLogiAgentWorkspaceSessionTarget"]
    struct SessionTarget;

    impl SessionTarget {
        #[unsafe(method(workspaceSessionDidResignActive:))]
        fn workspace_session_did_resign_active(&self, _notification: &NSNotification) {
            self.ivars().gate.set_on_console(false);
        }

        #[unsafe(method(workspaceSessionDidBecomeActive:))]
        fn workspace_session_did_become_active(&self, _notification: &NSNotification) {
            self.ivars().gate.set_on_console(true);
        }
    }
);

impl SessionTarget {
    fn new(gate: Arc<ActivityGate>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(SessionTargetIvars { gate });
        // SAFETY: `init` initializes our freshly allocated NSObject subclass.
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and `MenuTarget` does
    // not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OpenLogiAgentMenuTarget"]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(openOpenLogi:))]
        fn open_openlogi(&self, _sender: Option<&AnyObject>) {
            open_command(&DeeplinkCommand::Show);
        }

        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            open_command(&DeeplinkCommand::OpenSettings);
        }

        #[unsafe(method(openAbout:))]
        fn open_about(&self, _sender: Option<&AnyObject>) {
            open_command(&DeeplinkCommand::OpenAbout);
        }

        #[unsafe(method(checkForUpdates:))]
        fn check_for_updates(&self, _sender: Option<&AnyObject>) {
            open_command(&DeeplinkCommand::CheckForUpdates);
        }

        #[unsafe(method(clipboardHistory:))]
        fn clipboard_history(&self, _sender: Option<&AnyObject>) {
            with_clipboard(clipboard::toggle_panel);
        }

        #[unsafe(method(clipboardPause:))]
        fn clipboard_pause(&self, _sender: Option<&AnyObject>) {
            with_clipboard(|observable| {
                clipboard::detached(observable, |manager| {
                    let _ = manager.toggle_paused();
                });
            });
        }

        #[unsafe(method(clipboardIgnoreNext:))]
        fn clipboard_ignore_next(&self, _sender: Option<&AnyObject>) {
            with_clipboard(|observable| {
                clipboard::detached(observable, |manager| {
                    let ignoring = manager.status().ignore_next_copy;
                    manager.set_ignore_next_copy(!ignoring);
                });
            });
        }

        #[unsafe(method(clipboardClear:))]
        fn clipboard_clear(&self, _sender: Option<&AnyObject>) {
            with_clipboard(|observable| {
                clipboard::detached(observable, |manager| {
                    let _ = manager.clear(ClearScope::UnpinnedOnly);
                });
            });
        }

        #[unsafe(method(openWorkspacesStudio:))]
        fn open_workspaces_studio(&self, _sender: Option<&AnyObject>) {
            open_command(&DeeplinkCommand::OpenWorkspaces);
        }

        #[unsafe(method(openSetup:))]
        fn open_setup(&self, _sender: Option<&AnyObject>) {
            open_command(&DeeplinkCommand::OpenSetup);
        }

        #[unsafe(method(captureCurrentWorkspace:))]
        fn capture_current_workspace(&self, _sender: Option<&AnyObject>) {
            open_command(&DeeplinkCommand::CaptureWorkspace { name: None });
        }

        #[unsafe(method(chooseWhatToSave:))]
        fn choose_what_to_save(&self, _sender: Option<&AnyObject>) {
            open_command(&DeeplinkCommand::ChooseWorkspaceCapture);
        }

        #[unsafe(method(captureInThreeSeconds:))]
        fn capture_in_three_seconds(&self, _sender: Option<&AnyObject>) {
            trigger_delayed_capture_3s();
        }

        #[unsafe(method(runWorkspaceProfile:))]
        fn run_workspace_profile(&self, sender: Option<&AnyObject>) {
            let Some(sender) = sender else {
                return;
            };
            let Some(item) = sender.downcast_ref::<NSMenuItem>() else {
                return;
            };
            let Ok(idx) = usize::try_from(item.tag()) else {
                return;
            };
            with_workspaces(|ws| {
                if let Some(prof) = ws.profiles.get(idx) {
                    let id = prof.id;
                    let obs = Arc::clone(&ws.observable);
                    let _ = std::thread::Builder::new()
                        .name("tray-ws-run".into())
                        .spawn(move || {
                            if let Ok(rt) = openlogi_core::worker::runtime() {
                                let _ = rt.block_on(obs.workspaces().profile_run(
                                    id,
                                    RestoreScope::whole(),
                                    false,
                                ));
                            }
                        });
                }
            });
        }

        #[unsafe(method(runWorkspaceShortcut:))]
        fn run_workspace_shortcut(&self, sender: Option<&AnyObject>) {
            let Some(sender) = sender else {
                return;
            };
            let Some(item) = sender.downcast_ref::<NSMenuItem>() else {
                return;
            };
            let Ok(idx) = usize::try_from(item.tag()) else {
                return;
            };
            with_workspaces(|ws| {
                if let Some(sc) = ws.shortcuts.get(idx) {
                    let id = sc.id;
                    let obs = Arc::clone(&ws.observable);
                    let _ = std::thread::Builder::new()
                        .name("tray-sc-run".into())
                        .spawn(move || {
                            if let Ok(rt) = openlogi_core::worker::runtime() {
                                let cfg = openlogi_core::config::Config::load_or_default()
                                    .unwrap_or_default()
                                    .app_settings
                                    .workspaces;
                                let _ = rt.block_on(obs.workspaces().shortcut_run(
                                    id,
                                    cfg.gaps,
                                    cfg.size_presets,
                                ));
                            }
                        });
                }
            });
        }

        #[unsafe(method(reportBug:))]
        fn report_bug(&self, _sender: Option<&AnyObject>) {
            open_url("https://github.com/openlogi/openlogi/issues/new");
        }

        #[unsafe(method(quitOpenLogi:))]
        fn quit_openlogi(&self, _sender: Option<&AnyObject>) {
            quit_agent();
        }
    }
);

impl MenuTarget {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: `init` initializes our freshly-allocated NSObject subclass and
        // returns it (the two-phase construction objc2's `define_class!` uses).
        unsafe { msg_send![super(this), init] }
    }
}

fn trigger_delayed_capture_3s() {
    let observable = WORKSPACES.with_borrow_mut(|slot| {
        let ws = slot.as_mut()?;
        if ws.capturing_in_3s {
            return None;
        }
        ws.capturing_in_3s = true;
        Some((Arc::clone(&ws.observable), ws.profiles.len() + 1))
    });
    let Some((observable, next_num)) = observable else {
        return;
    };
    relocalize();
    let _ = std::thread::Builder::new()
        .name("tray-ws-capture-3s".into())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            let name = format!("Workspace {next_num}");
            let created = observable.workspaces().profile_capture(name, &[]);
            DispatchQueue::main().exec_async(move || {
                WORKSPACES.with_borrow_mut(|slot| {
                    if let Some(ws) = slot.as_mut() {
                        ws.capturing_in_3s = false;
                    }
                });
                relocalize();
                if let Ok(prof) = created {
                    open_command(&DeeplinkCommand::OpenWorkspaceProfile {
                        id: prof.id.to_string(),
                    });
                }
            });
        });
}

fn open_url(url: &str) {
    match opener::open(url) {
        Ok(()) => info!(url, "menu-bar — opening URL"),
        Err(e) => warn!(error = %e, url, "could not open URL from menu bar"),
    }
}

/// Route a GUI-directed [`DeeplinkCommand`] through the `openlogi://` scheme.
/// macOS launches the GUI (cold start) or hands the URL to the running app.
fn open_command(command: &DeeplinkCommand) {
    open_url(&command.to_url());
}

/// Menu-bar Quit: take a running GUI with us, then hand process termination to
/// the lifecycle that owns firmware capture and the input hook.
///
/// Kept out of `define_class!` so the lint set actually sees the exit — clippy
/// does not look inside macro expansions.
fn quit_agent() -> ! {
    // Tell a *running* GUI to quit too, but don't let `open` cold-launch one
    // just to immediately quit it (it would flash a window — and on first run
    // the update-consent prompt — before exiting). The gate keeps the target
    // warm in the common case, so the blocking `.output()` (which guarantees
    // Apple-Event delivery) returns at once; a GUI that races to exit after the
    // check was quitting anyway.
    if gui_is_running() {
        let _ = std::process::Command::new("open")
            .arg(DeeplinkCommand::Quit.to_url())
            .output();
    }
    crate::overlay::evict_on_quit();
    info!("menu-bar Quit — requesting graceful agent shutdown");
    let requests = SHUTDOWN_TX.with_borrow(Clone::clone);
    shutdown::request_tray_quit(requests.as_ref(), 0)
}

/// Whether an OpenLogi GUI process is currently running (prod or dev bundle).
/// Used to avoid cold-launching the GUI from the Quit handler just to quit it.
fn gui_is_running() -> bool {
    // Release and dev; the agent's own id is `brand::AGENT_ID`, so neither
    // matches the agent itself.
    let dev = brand::dev_id(brand::APP_ID);
    [brand::APP_ID, dev.as_str()].iter().any(|id| {
        let running =
            NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(id));
        !running.is_empty()
    })
}

/// Run the agent's AppKit main loop: an `Accessory` `NSApplication` (no Dock
/// icon) optionally hosting the menu-bar status item. Must be called on the
/// process's main thread; blocks for the agent's lifetime (the agent exits via
/// Quit).
///
/// `show_in_menu_bar` honors the user's preference: when `false`, the same
/// Accessory loop runs with no status item (the agent stays fully headless; the
/// tokio core still does all the work). A later config reload flips it live
/// through [`set_visible`].
/// `device_io_signal` is the hardware gate; it opens only while the Mac is in
/// a full wake and this login session owns the console (`activity_macos`).
pub fn run_app_loop(
    show_in_menu_bar: bool,
    app_icon: AppIcon,
    device_io_signal: DeviceIoSignal,
    shutdown_tx: ShutdownRequestSender,
) -> ! {
    SHUTDOWN_TX.with_borrow_mut(|slot| *slot = Some(shutdown_tx));
    let Some(mtm) = MainThreadMarker::new() else {
        warn!("agent AppKit loop not started off the main thread — exiting");
        let requests = SHUTDOWN_TX.with_borrow(Clone::clone);
        shutdown::request_tray_quit(requests.as_ref(), 1);
    };
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let gate = ActivityGate::new(device_io_signal);
    let _session = install_session_observer(Arc::clone(&gate));
    // Before `run()`: AppKit remaps the probes for the keyboard layout only
    // once the loop has turned with them in the main menu.
    openlogi_inject::prepare_menu_shortcuts(mtm);
    // `TRAY` keeps the status item (which retains its menu) and the target
    // the menu items only weakly reference alive past `run()`.
    if show_in_menu_bar {
        install_status_item(mtm, app_icon);
    }

    // AppKit documents that an app launched into an inactive session receives
    // `NSWorkspaceSessionDidResignActiveNotification` between its will- and
    // did-finish-launching notifications. Finish that lifecycle while the
    // launch hold still keeps the hardware gate closed, then read both levels
    // — the console from CoreGraphics, the power state from powerd, which
    // also starts the transition stream — before releasing the hold. Every
    // one of those is a level, so the order they land in cannot matter.
    app.finishLaunching();
    let _power = activity_macos::connect(&gate);
    gate.set_on_console(activity_macos::session_is_on_console());
    gate.finish_startup();
    info!(show_in_menu_bar, "agent AppKit loop started");

    app.run();
    info!("agent AppKit loop ended — requesting graceful core shutdown");
    let requests = SHUTDOWN_TX.with_borrow(Clone::clone);
    shutdown::request_tray_quit(requests.as_ref(), 0);
}

/// Forward the login session's console edges to the gate. These are the fast
/// user switching notifications; sleep and wake are deliberately not observed
/// here — powerd reports them as levels (`activity_macos`).
fn install_session_observer(gate: Arc<ActivityGate>) -> Retained<SessionTarget> {
    let target = SessionTarget::new(gate);
    let workspace = NSWorkspace::sharedWorkspace();
    let center = workspace.notificationCenter();
    // SAFETY: AppKit exports each name as an immutable process-lifetime constant.
    let session_inactive = unsafe { NSWorkspaceSessionDidResignActiveNotification };
    // SAFETY: AppKit exports each name as an immutable process-lifetime constant.
    let session_active = unsafe { NSWorkspaceSessionDidBecomeActiveNotification };
    // SAFETY: Both selectors take exactly one `NSNotification` argument, and
    // the caller retains the target for the AppKit loop's lifetime.
    unsafe {
        center.addObserver_selector_name_object(
            &target,
            sel!(workspaceSessionDidResignActive:),
            Some(session_inactive),
            Some(&workspace),
        );
        center.addObserver_selector_name_object(
            &target,
            sel!(workspaceSessionDidBecomeActive:),
            Some(session_active),
            Some(&workspace),
        );
    }
    target
}

/// Build and install the menu-bar status item into [`TRAY`], which keeps it
/// (and, through it, its menu) and the action target the menu items weakly
/// reference alive until [`set_visible`] removes it.
fn install_status_item(mtm: MainThreadMarker, app_icon: AppIcon) {
    let target = MenuTarget::new(mtm);
    let status_item = status_item::create_status_item();
    status_item::set_png_icon(&status_item, mtm, glyph(app_icon), "OpenLogi");
    let menu = build_menu(mtm, &target);
    status_item.setMenu(Some(&menu));
    TRAY.set(Some(TrayState {
        item: status_item,
        target,
    }));

    info!("menu-bar item installed");
}

/// Build the tray menu with the current locale's titles. The one constructor
/// for both the install and a [`relocalize`] rebuild, so the two cannot drift.
fn build_menu(mtm: MainThreadMarker, target: &MenuTarget) -> Retained<objc2_app_kit::NSMenu> {
    let menu = status_item::new_menu(mtm);

    add_workspace_items(&menu, mtm, target);

    let show = status_item::new_action_item(
        mtm,
        &rust_i18n::t!("app.show_main_window"),
        sel!(openOpenLogi:),
        target,
        "m",
    );
    menu.addItem(&show);
    status_item::add_separator(&menu, mtm);
    add_clipboard_items(&menu, mtm, target);

    let settings = status_item::new_action_item(
        mtm,
        &rust_i18n::t!("app.settings_dialog"),
        sel!(openSettings:),
        target,
        ",",
    );
    status_item::set_sf_symbol(&settings, "gearshape");
    menu.addItem(&settings);
    let bug = status_item::new_action_item(mtm, "Report a Bug…", sel!(reportBug:), target, "");
    status_item::set_sf_symbol(&bug, "ladybug");
    menu.addItem(&bug);
    let about = status_item::new_action_item(
        mtm,
        &rust_i18n::t!("about.about_openlogi"),
        sel!(openAbout:),
        target,
        "",
    );
    menu.addItem(&about);
    let updates = status_item::new_action_item(
        mtm,
        &rust_i18n::t!("updates.check_for_updates_dialog"),
        sel!(checkForUpdates:),
        target,
        "u",
    );
    menu.addItem(&updates);
    status_item::add_separator(&menu, mtm);

    let quit = status_item::new_action_item(
        mtm,
        &rust_i18n::t!("app.quit_openlogi"),
        sel!(quitOpenLogi:),
        target,
        "q",
    );
    if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str("xmark.square"),
        Some(&NSString::from_str(&rust_i18n::t!("app.quit_openlogi"))),
    ) {
        image.setTemplate(true);
        quit.setImage(Some(&image));
    }
    menu.addItem(&quit);
    menu
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity_macos::PowerState;
    use openlogi_hid::device_io_channel;

    #[test]
    fn a_session_switch_closes_the_gate_and_the_switch_back_reopens_it() {
        let (signal, io) = device_io_channel();
        let gate = ActivityGate::new(signal);
        let target = install_session_observer(Arc::clone(&gate));
        gate.set_power(PowerState::FullWake);
        gate.set_on_console(true);
        gate.finish_startup();
        assert!(io.allows_io());

        let workspace = NSWorkspace::sharedWorkspace();
        let center = workspace.notificationCenter();
        // SAFETY: AppKit exports the name as an immutable process-lifetime constant.
        let session_inactive = unsafe { NSWorkspaceSessionDidResignActiveNotification };
        // SAFETY: `workspace` is live, matches the registration filter, and
        // notification delivery completes synchronously.
        unsafe { center.postNotificationName_object(session_inactive, Some(&workspace)) };
        assert!(!io.allows_io());

        // SAFETY: AppKit exports the name as an immutable process-lifetime constant.
        let session_active = unsafe { NSWorkspaceSessionDidBecomeActiveNotification };
        // SAFETY: `workspace` is live, matches the registration filter, and
        // notification delivery completes synchronously.
        unsafe { center.postNotificationName_object(session_active, Some(&workspace)) };
        assert!(io.allows_io());

        // SAFETY: This is the same live target registered with `center` above.
        unsafe { center.removeObserver(&target) };
    }
}
