//! The drag-and-drop permission helper: a small panel that floats over System
//! Settings with the app to drop into its privacy list.
//!
//! The grants belong to the background agent, not to this process, so the panel
//! hands over the agent's own bundle and reads its answer over IPC. It moves on
//! to the next missing permission by itself and closes when none is left.
//! Full Disk Access, which macOS reports to no one, is guided on its own: the
//! panel stays until the user closes it.

use std::path::{Path, PathBuf};

use gpui::{
    App, AppContext as _, Bounds, Context, Empty, ExternalDragPayload, FileDragPaths,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, WindowBounds, WindowKind,
    WindowOptions, div, img, point, prelude::FluentBuilder as _, px, size,
};
use gpui_component::{
    Root, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use openlogi_ipc::AgentStatus;
use openlogi_permissions::{self as permissions, Permission};
use tracing::warn;

use super::WindowRegistry;
use crate::state::AppState;
use crate::ui::theme::{self, Typography as _};

/// The panel's size, in px.
const WIDTH: f32 = 480.0;
const HEIGHT: f32 = 178.0;
/// Room between the panel and the bottom of the screen's free area.
const BOTTOM_GAP: f32 = 28.0;

/// The permissions the agent needs, in the order they are asked for.
const STEPS: [Permission; 2] = [Permission::Accessibility, Permission::InputMonitoring];

/// Whether the agent holds `permission`.
fn granted(status: &AgentStatus, permission: Permission) -> bool {
    match permission {
        Permission::Accessibility => status.accessibility_granted,
        Permission::InputMonitoring => status.input_monitoring_granted,
        Permission::Bluetooth | Permission::Camera => true,
        // No status to read: the panel stays until it is closed.
        Permission::FullDiskAccess => false,
    }
}

/// The first permission the agent still needs.
pub(crate) fn first_missing(status: &AgentStatus) -> Option<Permission> {
    STEPS
        .into_iter()
        .find(|permission| !granted(status, *permission))
}

/// The agent's app bundle: the thing System Settings must list.
fn agent_bundle() -> Option<PathBuf> {
    bundle_of(&crate::services::ipc::agent_executable()?)
}

/// The innermost app bundle `executable` runs from.
fn bundle_of(executable: &Path) -> Option<PathBuf> {
    executable
        .ancestors()
        .find(|path| path.extension().is_some_and(|extension| extension == "app"))
        .map(Path::to_path_buf)
}

/// Open the System Settings pane of `permission`, with the helper over it.
pub(crate) fn guide(permission: Permission, cx: &mut App) {
    permissions::open_pane(permission);
    let Some(bundle) = agent_bundle() else {
        // A bare dev binary has no bundle to drop; the pane alone must do.
        return;
    };
    if let Some(open) = cx
        .default_global::<WindowRegistry>()
        .permission_helper
        .take()
    {
        let _ = open.update(cx, |_, window, _| window.remove_window());
    }
    let Some(display) = cx.primary_display() else {
        return;
    };
    let area = display.visible_bounds();
    let bounds = Bounds {
        origin: point(
            area.center().x - px(WIDTH / 2.0),
            area.bottom() - px(HEIGHT + BOTTOM_GAP),
        ),
        size: size(px(WIDTH), px(HEIGHT)),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        // A non-activating panel: System Settings stays in front and keeps the focus.
        kind: WindowKind::PopUp,
        focus: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..WindowOptions::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        theme::apply_from_settings(Some(window), cx);
        let view = cx.new(|cx| PermissionHelper::new(permission, bundle, window, cx));
        cx.new(|cx| Root::new(view, window, cx).bg(gpui::transparent_black()))
    });
    match opened {
        Ok(handle) => {
            cx.default_global::<WindowRegistry>().permission_helper = Some(handle);
        }
        Err(error) => warn!(%error, "could not open the permission helper"),
    }
}

/// The panel's contents.
struct PermissionHelper {
    permission: Permission,
    bundle: PathBuf,
    _state: Option<Subscription>,
}

impl PermissionHelper {
    fn new(
        permission: Permission,
        bundle: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = AppState::try_global(cx).map(|state| {
            cx.observe_in(&state, window, |this, _, window, cx| {
                this.follow(window, cx);
            })
        });
        Self {
            permission,
            bundle,
            _state: state,
        }
    }

    /// Go to the next missing permission once this one is granted, or close.
    /// While the agent restarts to pick a grant up, there is no answer to follow.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(status) = AppState::try_global(cx)
            .map(|state| state.read(cx))
            .and_then(AppState::agent_status)
        else {
            return;
        };
        if !granted(status, self.permission) {
            return;
        }
        match first_missing(status) {
            Some(next) => {
                self.permission = next;
                permissions::open_pane(next);
                cx.notify();
            }
            None => window.remove_window(),
        }
    }
}

/// The dragged value: the bundle handed to System Settings.
#[derive(Clone)]
struct DraggedApp(PathBuf);

impl Render for PermissionHelper {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = theme::palette(cx);
        let pane: SharedString = match self.permission {
            Permission::InputMonitoring => tr!("permissions.input_monitoring"),
            Permission::FullDiskAccess => tr!("permissions.full_disk_access"),
            _ => tr!("permissions.accessibility"),
        };
        let name: SharedString = self
            .bundle
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into();
        let step = STEPS
            .iter()
            .position(|step| *step == self.permission)
            .map(|index| index + 1);
        let note = match step {
            Some(step) => tr!("permissions.helper_step", step => step, count => STEPS.len()),
            None => tr!("permissions.helper_full_disk_access"),
        };
        let dragged = DraggedApp(self.bundle.clone());
        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .rounded(px(16.0))
            .border_1()
            .border_color(pal.border)
            .bg(pal.page)
            .text_color(pal.text_primary)
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(
                        div()
                            .text_title()
                            .text_color(theme::accent())
                            .child("\u{2191}"),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_body().child(tr!(
                                "permissions.helper_drag",
                                app => name,
                                pane => pane
                            )))
                            .child(div().text_caption().text_color(pal.text_muted).child(note)),
                    )
                    .child(
                        Button::new("permission-helper-close")
                            .small()
                            .ghost()
                            .label("\u{00d7}")
                            .accessibility_label(tr!("flow.pair_close"))
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(
                h_flex()
                    .id("permission-helper-app")
                    .debug_selector(|| "permission-helper-app".into())
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .px_3()
                    .items_center()
                    .rounded(px(12.0))
                    .border_1()
                    .border_dashed()
                    .border_color(theme::accent())
                    .bg(theme::accent_tint())
                    .cursor_grab()
                    .on_drag(dragged, |_, _, _, cx| cx.new(|_| Empty))
                    .external_drag_payload(|app: &DraggedApp, _, _| {
                        Some(ExternalDragPayload::Files(FileDragPaths::new([(
                            app.0.clone(),
                            true,
                        )])))
                    })
                    .child(img(crate::app_assets::LOGO).size(px(44.0)))
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(div().text_body().child(name.clone()))
                            .child(
                                div()
                                    .text_caption()
                                    .text_color(pal.text_muted)
                                    .child(tr!("permissions.helper_drag_hint")),
                            ),
                    )
                    .when(cx.has_active_drag(), |tile| tile.opacity(0.45)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn the_panel_draws_the_app_to_drag(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        cx.update(theme::register_builtin_themes);
        let (_, cx) = cx.add_window_view(|window, cx| {
            PermissionHelper::new(
                Permission::InputMonitoring,
                PathBuf::from("/A/OpenLogi Agent.app"),
                window,
                cx,
            )
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(gpui::VisualTestContext::debug_bounds(cx, "permission-helper-app").is_some());
    }

    #[test]
    fn the_innermost_bundle_is_the_one_to_drop() {
        let inner = "/A/OpenLogi.app/Contents/Library/LoginItems/OpenLogi Agent.app";
        assert_eq!(
            bundle_of(Path::new(&format!("{inner}/Contents/MacOS/openlogi-agent"))),
            Some(PathBuf::from(inner))
        );
        assert_eq!(bundle_of(Path::new("/target/debug/openlogi-agent")), None);
    }
}
