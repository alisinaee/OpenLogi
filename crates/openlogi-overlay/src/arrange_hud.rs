//! Floating Arrange HUD overlay showing numbered auto-layout suggestions
//! and translucent target outlines over the active display.

use std::sync::Arc;

use gpui::{
    App, AppContext as _, Bounds, Context, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, px, rgba,
};
use openlogi_core::workspaces::AutoLayoutPreset;
use openlogi_workspaces_core::arrange::ArrangeSuggestion;
use openlogi_workspaces_core::wire::ArrangeHudState;
use tokio::sync::mpsc::UnboundedSender;
use tracing::warn;

use crate::ipc::OverlayCommand;
use crate::platform;
use crate::workspace_snap::to_display_local;

/// Translucent floating overlay presenting [`ArrangeHudState`] suggestions.
pub struct ArrangeHudView {
    state: ArrangeHudState,
    selected_idx: usize,
    commands: UnboundedSender<OverlayCommand>,
}

impl ArrangeHudView {
    /// Construct an Arrange HUD view for `state`.
    #[must_use]
    pub const fn new(state: ArrangeHudState, commands: UnboundedSender<OverlayCommand>) -> Self {
        Self {
            state,
            selected_idx: 0,
            commands,
        }
    }

    /// Replace the rendered HUD snapshot in place.
    pub fn update_state(&mut self, state: ArrangeHudState, cx: &mut Context<Self>) {
        self.state = state;
        self.selected_idx = 0;
        cx.notify();
    }

    fn apply_index(&self, idx: usize) {
        if let Some(sug) = self.state.suggestions.get(idx) {
            let _ = self.commands.send(OverlayCommand::LiveAutoLayout {
                display_uuid: self.state.display_uuid.clone(),
                preset: sug.preset,
            });
        }
    }
}

fn preset_label_key(preset: AutoLayoutPreset) -> &'static str {
    match preset {
        AutoLayoutPreset::Columns => "workspaces.live.preset_columns",
        AutoLayoutPreset::Rows => "workspaces.live.preset_rows",
        AutoLayoutPreset::Grid => "workspaces.live.preset_grid",
        AutoLayoutPreset::MainAndStack => "workspaces.live.preset_main_stack",
        AutoLayoutPreset::CenterFocus => "workspaces.live.preset_center_focus",
    }
}

/// Show, update, or hide the floating Arrange HUD window according to `state`.
pub(crate) fn present(
    cx: &mut App,
    state: Option<ArrangeHudState>,
    commands: &UnboundedSender<OverlayCommand>,
) {
    let existing = cx
        .windows()
        .into_iter()
        .find_map(|handle| handle.downcast::<ArrangeHudView>());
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
    let options = window_options(display.id(), display.bounds());
    let sender = commands.clone();
    match cx.open_window(options, |_, cx| {
        cx.new(|_| ArrangeHudView::new(state, sender))
    }) {
        Ok(handle) => {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
        Err(error) => warn!(%error, "could not open the Arrange HUD window"),
    }
}

fn window_options(display_id: gpui::DisplayId, bounds: Bounds<gpui::Pixels>) -> WindowOptions {
    WindowOptions {
        titlebar: None,
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("openlogi-arrange-hud".to_string()),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id: Some(display_id),
        ..WindowOptions::default()
    }
}

impl Render for ArrangeHudView {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "display-local UI pixel geometry fits safely in f32"
    )]
    #[expect(
        clippy::too_many_lines,
        reason = "one GPUI render or dispatch unit whose builder chain reads top to bottom; splitting it would scatter shared captures"
    )]
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active: Option<&ArrangeSuggestion> = self.state.suggestions.get(self.selected_idx);
        let cmd_esc = self.commands.clone();

        let mut root = div()
            .relative()
            .size_full()
            .bg(rgba(0x090a_0e44))
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                let _ = cmd_esc.send(OverlayCommand::LiveDismissOverlays);
            })
            .on_key_down(cx.listener(|v, ev: &KeyDownEvent, _, _| {
                let key = ev.keystroke.key.as_str();
                if key == "escape" {
                    let _ = v.commands.send(OverlayCommand::LiveDismissOverlays);
                } else if let Ok(n) = key.parse::<usize>()
                    && n >= 1
                {
                    v.apply_index(n - 1);
                }
            }));

        if let Some(sug) = active {
            for (_, frame) in &sug.frames {
                let local = to_display_local(*frame, self.state.display_frame);
                root = root.child(
                    div()
                        .absolute()
                        .left(px(local.x as f32))
                        .top(px(local.y as f32))
                        .w(px(local.width as f32))
                        .h(px(local.height as f32))
                        .rounded(px(10.0))
                        .border_2()
                        .border_color(rgba(0x7c8a_ffee))
                        .bg(rgba(0x5c6b_f036)),
                );
            }
        }

        let pills: Vec<gpui::AnyElement> = self
            .state
            .suggestions
            .iter()
            .take(5)
            .enumerate()
            .map(|(idx, sug)| {
                let is_sel = idx == self.selected_idx;
                let preset = sug.preset;
                let disp_uuid = self.state.display_uuid.clone();
                let sender = Arc::new(self.commands.clone());
                let label = format!("{}  {}", idx + 1, rust_i18n::t!(preset_label_key(preset)));
                div()
                    .id(("arrange-hud-pill", idx))
                    .px_3()
                    .py_1p5()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if is_sel {
                        rgba(0x5c6b_f0ff)
                    } else {
                        rgba(0x1f21_2eff)
                    })
                    .border_1()
                    .border_color(if is_sel {
                        rgba(0x8c9a_ffff)
                    } else {
                        rgba(0x3638_46ff)
                    })
                    .text_size(px(12.0))
                    .text_color(rgba(0xffff_ffff))
                    .on_hover(cx.listener(move |v, entered: &bool, _, cx| {
                        if *entered {
                            v.selected_idx = idx;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        let _ = sender.send(OverlayCommand::LiveAutoLayout {
                            display_uuid: disp_uuid.clone(),
                            preset,
                        });
                    })
                    .child(label)
                    .into_any_element()
            })
            .collect();

        let sender_undo = Arc::new(self.commands.clone());
        root.child(
            div()
                .absolute()
                .bottom(px(36.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .p_2()
                        .rounded(px(12.0))
                        .bg(rgba(0x1415_1df0))
                        .border_1()
                        .border_color(rgba(0x3638_46ff))
                        .children(pills)
                        .child(
                            div()
                                .id("arrange-hud-undo")
                                .px_3()
                                .py_1p5()
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .bg(rgba(0x1f21_2eff))
                                .border_1()
                                .border_color(rgba(0x3638_46ff))
                                .text_size(px(12.0))
                                .text_color(rgba(0xffff_ffff))
                                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                    cx.stop_propagation();
                                    let _ = sender_undo.send(OverlayCommand::LiveUndo);
                                })
                                .child(rust_i18n::t!("workspaces.live.undo")),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openlogi_workspaces_core::arrange::WindowKey;
    use openlogi_workspaces_core::model::Rect;

    #[test]
    fn arrange_hud_maps_secondary_display_frames_and_labels() {
        let state = ArrangeHudState {
            display_uuid: "EXT".to_owned(),
            display_frame: Rect::new(1600.0, 0.0, 1920.0, 1080.0),
            suggestions: vec![ArrangeSuggestion {
                preset: AutoLayoutPreset::Columns,
                frames: vec![(
                    WindowKey {
                        pid: 10,
                        window_id: 20,
                    },
                    Rect::new(1600.0, 25.0, 960.0, 1055.0),
                )],
                fits: true,
            }],
        };
        let local = to_display_local(state.suggestions[0].frames[0].1, state.display_frame);
        assert!(local.x.abs() < 0.01);
        assert!((local.width - 960.0).abs() < 0.01);
        assert_eq!(
            preset_label_key(state.suggestions[0].preset),
            "workspaces.live.preset_columns"
        );
    }
}
