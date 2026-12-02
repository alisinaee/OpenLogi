//! Pointer-anchored Live Window Action Menu overlay constructed from
//! [`openlogi_workspaces_core::menu`] so menu structure matches Studio Live Mode.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Bounds, Context, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, ParentElement as _, Render, Styled as _, Window, WindowBackgroundAppearance,
    WindowBounds, WindowKind, WindowOptions, div, px, rgba,
};
use openlogi_core::workspaces::{DesktopTarget, DisplayRole, SizeTarget, WindowPlacement};
use openlogi_workspaces_core::menu::{
    self, MenuCommand, MenuContext, MenuDisplayInfo, MenuEntry, MenuTarget,
};
use openlogi_workspaces_core::wire::{WindowMenuState, WindowTarget};
use tokio::sync::mpsc::UnboundedSender;
use tracing::warn;

use crate::ipc::OverlayCommand;
use crate::platform;

const MENU_WIDTH: f32 = 236.0;
const MENU_HEIGHT_EST: f32 = 340.0;

/// Floating pointer-anchored Quick Window Menu view.
pub struct WindowMenuView {
    state: WindowMenuState,
    entries: Vec<MenuEntry>,
    commands: UnboundedSender<OverlayCommand>,
}

impl WindowMenuView {
    /// Build a menu view from `state`.
    #[must_use]
    pub fn new(state: WindowMenuState, commands: UnboundedSender<OverlayCommand>) -> Self {
        let entries = build_entries(&state);
        Self {
            state,
            entries,
            commands,
        }
    }

    /// Replace the rendered menu state in place.
    pub fn update_state(&mut self, state: WindowMenuState, cx: &mut Context<Self>) {
        self.entries = build_entries(&state);
        self.state = state;
        cx.notify();
    }
}

/// Construct menu entries from the single owner [`menu::build`].
#[must_use]
pub(crate) fn build_entries(state: &WindowMenuState) -> Vec<MenuEntry> {
    let WindowTarget::Window { pid, window_id } = state.target else {
        return Vec::new();
    };
    let ctx = MenuContext {
        displays: state
            .displays
            .iter()
            .map(|(uuid, name)| MenuDisplayInfo {
                uuid: uuid.clone(),
                name: name.clone(),
                desktop_count: 1,
            })
            .collect(),
        size_presets: state.size_presets.clone(),
        window: Some(openlogi_workspaces_core::menu::MenuWindowInfo {
            id: uuid::Uuid::nil(),
            display_uuid: state.display_uuid.clone(),
            desktop_number: None,
            all_desktops: false,
            is_full_screen: state.is_full_screen,
            is_minimized: state.is_minimized,
            locked: false,
            title_match: openlogi_workspaces_core::profile::TitleMatch::Any,
            has_document_path: false,
            restore: true,
            is_active_stage: None,
            zone_name: None,
            matched_preset_id: None,
            is_front: true,
            is_back: false,
        }),
        ..MenuContext::default()
    };
    menu::build(MenuTarget::LiveWindow { pid, window_id }, &ctx)
}

fn entry_label(entry: &MenuEntry) -> String {
    match (&entry.label_key, &entry.dynamic_label) {
        (&"", Some(dyn_lbl)) => dyn_lbl.clone(),
        (&key, Some(dyn_lbl)) if !key.is_empty() => {
            rust_i18n::t!(key, number = dyn_lbl.as_str(), name = dyn_lbl.as_str()).to_string()
        }
        (&key, None) if !key.is_empty() => rust_i18n::t!(key).to_string(),
        _ => String::new(),
    }
}

fn dispatch_entry(cmd: &MenuCommand, sender: &UnboundedSender<OverlayCommand>) {
    match cmd {
        MenuCommand::LiveApplySize {
            pid,
            window_id,
            preset_id,
        } => {
            let _ = sender.send(OverlayCommand::WindowApply {
                target: WindowTarget::Window {
                    pid: *pid,
                    window_id: *window_id,
                },
                placement: WindowPlacement {
                    display: DisplayRole::Current,
                    desktop: DesktopTarget::Current,
                    size: SizeTarget::Preset(*preset_id),
                },
            });
        }
        MenuCommand::LiveMoveToDisplay {
            pid,
            window_id,
            display_uuid,
        } => {
            let _ = sender.send(OverlayCommand::WindowApply {
                target: WindowTarget::Window {
                    pid: *pid,
                    window_id: *window_id,
                },
                placement: WindowPlacement {
                    display: DisplayRole::Specific {
                        uuid: display_uuid.clone(),
                        name: display_uuid.clone(),
                    },
                    desktop: DesktopTarget::Current,
                    size: SizeTarget::KeepCurrent,
                },
            });
        }
        MenuCommand::LiveMoveToDesktop {
            pid,
            window_id,
            desktop,
        } => {
            let _ = sender.send(OverlayCommand::WindowApply {
                target: WindowTarget::Window {
                    pid: *pid,
                    window_id: *window_id,
                },
                placement: WindowPlacement {
                    display: DisplayRole::Current,
                    desktop: *desktop,
                    size: SizeTarget::KeepCurrent,
                },
            });
        }
        MenuCommand::LiveToggleFullScreen { pid, window_id } => {
            let _ = sender.send(OverlayCommand::WindowApply {
                target: WindowTarget::Window {
                    pid: *pid,
                    window_id: *window_id,
                },
                placement: WindowPlacement {
                    display: DisplayRole::Current,
                    desktop: DesktopTarget::Current,
                    size: SizeTarget::Preset(openlogi_core::workspaces::PRESET_FULL_SCREEN_ID),
                },
            });
        }
        MenuCommand::LiveArrangeDisplay {
            display_uuid,
            preset,
        } => {
            let _ = sender.send(OverlayCommand::LiveAutoLayout {
                display_uuid: display_uuid.clone(),
                preset: *preset,
            });
        }
        _ => {
            let _ = sender.send(OverlayCommand::LiveDismissOverlays);
        }
    }
}

/// Show, update, or close the pointer-anchored Quick Window Menu.
pub(crate) fn present(
    cx: &mut App,
    state: Option<WindowMenuState>,
    commands: &UnboundedSender<OverlayCommand>,
) {
    let existing = cx
        .windows()
        .into_iter()
        .find_map(|handle| handle.downcast::<WindowMenuView>());
    let Some(state) = state else {
        if let Some(handle) = existing {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        return;
    };
    if let Some(handle) = existing {
        let _ = handle.update(cx, |view, _, cx| view.update_state(state, cx));
        return;
    }
    let display = platform::cursor_display(cx)
        .and_then(|id| cx.displays().into_iter().find(|d| d.id() == id))
        .or_else(|| cx.displays().into_iter().next());
    let Some(display) = display else {
        return;
    };
    let db = display.bounds();
    let max_x = (f32::from(db.size.width) - MENU_WIDTH - 12.0).max(12.0);
    let max_y = (f32::from(db.size.height) - MENU_HEIGHT_EST - 12.0).max(12.0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "pointer pixel coordinates fit safely in f32 bounds"
    )]
    let local_x = ((state.pointer.x - state.display_frame.x) as f32).clamp(12.0, max_x);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "pointer pixel coordinates fit safely in f32 bounds"
    )]
    let local_y = ((state.pointer.y - state.display_frame.y) as f32).clamp(12.0, max_y);
    let bounds = Bounds::new(
        gpui::point(
            px(f32::from(db.origin.x) + local_x),
            px(f32::from(db.origin.y) + local_y),
        ),
        gpui::size(px(MENU_WIDTH), px(MENU_HEIGHT_EST)),
    );
    let options = WindowOptions {
        titlebar: None,
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("openlogi-window-menu".to_string()),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id: Some(display.id()),
        ..WindowOptions::default()
    };
    let sender = commands.clone();
    match cx.open_window(options, |_, cx| {
        cx.new(|_| WindowMenuView::new(state, sender))
    }) {
        Ok(handle) => {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
        Err(error) => warn!(%error, "could not open the pointer Window Menu"),
    }
}

impl Render for WindowMenuView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut flat: Vec<MenuEntry> = Vec::new();
        for e in &self.entries {
            if matches!(e.command, MenuCommand::Submenu) {
                for c in &e.children {
                    flat.push(c.clone());
                }
            } else if !matches!(e.command, MenuCommand::Separator) {
                flat.push(e.clone());
            }
        }

        let header = format!(
            "{}{}",
            self.state.app_name,
            self.state
                .window_title
                .as_deref()
                .map_or_else(String::new, |t| format!(" · {t}"))
        );

        let mut list = div()
            .size_full()
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .rounded(px(10.0))
            .bg(rgba(0x1617_1ff4))
            .border_1()
            .border_color(rgba(0x3638_46ff))
            .on_key_down(cx.listener(|v, ev: &KeyDownEvent, _, _| {
                if ev.keystroke.key == "escape" {
                    let _ = v.commands.send(OverlayCommand::LiveDismissOverlays);
                }
            }))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(rgba(0x2a2c_38ff))
                    .text_size(px(11.0))
                    .text_color(rgba(0x9da3_b8ff))
                    .truncate()
                    .child(header),
            );

        for (idx, entry) in flat.into_iter().take(12).enumerate() {
            let lbl = entry_label(&entry);
            let cmd = entry.command.clone();
            let sender = self.commands.clone();
            let shortcut = entry
                .shortcut
                .as_ref()
                .map(openlogi_core::binding::KeyCombo::rendered_label);
            list = list.child(
                div()
                    .id(("ws-ptr-menu-item", idx))
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_between()
                    .hover(|el| el.bg(rgba(0x5c6b_f044)))
                    .text_size(px(12.0))
                    .text_color(rgba(0xffff_ffff))
                    .on_mouse_down(MouseButton::Left, move |_, _, _| {
                        dispatch_entry(&cmd, &sender);
                    })
                    .child(div().truncate().child(lbl))
                    .when_some(shortcut, |el, s| {
                        el.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgba(0x9da3_b8ff))
                                .child(s),
                        )
                    }),
            );
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openlogi_core::workspaces::default_window_size_presets;
    use openlogi_workspaces_core::model::{Point, Rect};

    #[test]
    fn window_menu_builds_size_preset_entries_and_emits_window_apply() {
        let state = WindowMenuState {
            target: WindowTarget::Window {
                pid: 55,
                window_id: 99,
            },
            pointer: Point::new(400.0, 300.0),
            display_uuid: "MAIN".to_owned(),
            display_frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
            app_name: "TextEdit".to_owned(),
            window_title: Some("Notes.txt".to_owned()),
            is_full_screen: false,
            is_minimized: false,
            displays: vec![("MAIN".to_owned(), "Main".to_owned())],
            size_presets: default_window_size_presets(),
        };
        let entries = build_entries(&state);
        assert!(!entries.is_empty());
        let first_size = &entries[0].children[0];
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        dispatch_entry(&first_size.command, &tx);
        assert!(matches!(
            rx.try_recv(),
            Ok(OverlayCommand::WindowApply {
                target: WindowTarget::Window {
                    pid: 55,
                    window_id: 99
                },
                ..
            })
        ));
    }
}
