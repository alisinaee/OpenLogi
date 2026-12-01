//! `openlogi://` command dispatch.
//!
//! The agent's tray and external apps drive the GUI through the URL scheme
//! rather than IPC, so every command here has to work both cold (macOS
//! launches the app, then delivers the URL) and warm (delivered to the running
//! app).

use openlogi_core::brand::DeeplinkCommand;

use crate::app;
use crate::windows;

/// Run one `openlogi://` command.
pub fn dispatch(command: &DeeplinkCommand, cx: &mut gpui::App) {
    use DeeplinkCommand as Cmd;
    match command {
        // Flag the IPC client before quitting, or its unreachable→spawn
        // reflex can resurrect the agent mid-teardown (observed live).
        Cmd::Quit => {
            crate::services::ipc::mark_suite_quitting();
            cx.quit();
        }
        // Always route Show through `main_window::open`: it re-focuses (and
        // deminiaturizes) an existing window or opens a fresh one, so the tray's
        // "Show Main Window" works whether or not a window is already up.
        Cmd::Show => windows::main_window::open(cx),
        // The aux windows are standalone; open the main window first as the
        // session anchor (no-op when one is already open) so closing the aux
        // window doesn't leave the app windowless — and quitting — by surprise.
        Cmd::OpenSettings => {
            windows::main_window::ensure(cx);
            windows::settings::open(cx);
        }
        Cmd::OpenAbout => {
            windows::main_window::ensure(cx);
            windows::settings::open_at(windows::settings::SettingsPage::About, cx);
        }
        Cmd::CheckForUpdates => {
            windows::main_window::ensure(cx);
            app::menu::check_for_updates(cx);
        }
        Cmd::OpenWorkspaces => {
            windows::main_window::open_section(app::MainSection::Workspaces, cx);
        }
        Cmd::RunWorkspace {
            profile,
            monitor,
            desktop,
            app,
        } => {
            let (profile, monitor, desktop, app) =
                (profile.clone(), monitor.clone(), *desktop, app.clone());
            windows::main_window::with_workspaces_view(
                move |ws, cx| ws.run_from_link(profile, monitor, desktop, app, cx),
                cx,
            );
        }
        Cmd::CaptureWorkspace { name } => {
            let name = name.clone();
            windows::main_window::with_workspaces_view(
                move |ws, cx| {
                    if let Some(name) = name {
                        ws.capture_with_selectors(name, Vec::new(), cx);
                    } else {
                        ws.open_named_capture(cx);
                    }
                },
                cx,
            );
        }
        Cmd::ChooseWorkspaceCapture => {
            windows::main_window::with_workspaces_view(
                crate::features::workspaces::WorkspacesView::open_selective_capture,
                cx,
            );
        }
        Cmd::OpenWorkspaceProfile { id } => {
            let parsed = uuid::Uuid::parse_str(id).ok();
            windows::main_window::with_workspaces_view(
                move |ws, cx| {
                    ws.refresh_from_agent(cx);
                    if let Some(uuid) = parsed {
                        ws.select_profile(uuid, cx);
                    }
                },
                cx,
            );
        }
        Cmd::RunWorkspaceShortcut { id } => {
            let parsed = uuid::Uuid::parse_str(id).ok();
            windows::main_window::with_workspaces_view(
                move |ws, cx| {
                    ws.refresh_from_agent(cx);
                    if let Some(uuid) = parsed {
                        ws.run_shortcut_by_id(uuid, cx);
                    }
                },
                cx,
            );
        }
        Cmd::OpenSetup => {
            windows::main_window::ensure(cx);
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            windows::settings::open_at(windows::settings::SettingsPage::Permissions, cx);
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            windows::settings::open_at(windows::settings::SettingsPage::General, cx);
        }
        Cmd::OpenSwitcher => {
            windows::main_window::open_section(app::MainSection::Switcher, cx);
        }
        Cmd::OpenClipboard => {
            windows::main_window::open_section(app::MainSection::Clipboard, cx);
        }
    }
}
