//! Window size presets editor (`Settings -> Workspaces -> Window sizes`) and
//! gallery-ready [`SizePresetMiniPreview`] widget.

use std::collections::BTreeSet;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div, px, rgba,
};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{IconName, h_flex, v_flex};
use openlogi_core::workspaces::{
    Anchor9, PRESET_ALMOST_MAXIMIZE_ID, PRESET_BOTTOM_HALF_ID, PRESET_BOTTOM_LEFT_QUARTER_ID,
    PRESET_BOTTOM_RIGHT_QUARTER_ID, PRESET_CENTER_ID, PRESET_CENTER_THIRD_ID,
    PRESET_FULL_SCREEN_ID, PRESET_LEFT_HALF_ID, PRESET_LEFT_THIRD_ID, PRESET_LEFT_TWO_THIRDS_ID,
    PRESET_MAXIMIZE_ID, PRESET_RIGHT_HALF_ID, PRESET_RIGHT_THIRD_ID, PRESET_RIGHT_TWO_THIRDS_ID,
    PRESET_TOP_HALF_ID, PRESET_TOP_LEFT_QUARTER_ID, PRESET_TOP_RIGHT_QUARTER_ID, WindowGaps,
    WindowSizeKind, WindowSizePreset, default_window_size_presets,
};
use openlogi_workspaces_core::model::Rect;
use openlogi_workspaces_core::placement::resolve_preset_kind;
use uuid::Uuid;

use super::super::{
    AppState, Axis, Button, ButtonVariants as _, SettingField, SettingGroup, SettingItem,
    Sizable as _,
};
use super::WorkspacesSettingsPanel;
use crate::ui::theme::{self, Palette, Typography as _};

/// Compact visual preview showing a [`WindowSizePreset`] inside a miniature 44×28 screen card.
#[derive(IntoElement)]
pub(crate) struct SizePresetMiniPreview {
    kind: WindowSizeKind,
}

impl SizePresetMiniPreview {
    /// Construct a miniature monitor preview for `kind`.
    #[must_use]
    pub(crate) const fn new(kind: WindowSizeKind) -> Self {
        Self { kind }
    }
}

impl RenderOnce for SizePresetMiniPreview {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal: Palette = theme::palette(cx);
        let screen = Rect::new(0.0, 0.0, 42.0, 26.0);
        let cur = Rect::new(8.0, 5.0, 26.0, 16.0);
        let rect = resolve_preset_kind(&self.kind, screen, WindowGaps::default(), cur, None);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "clamped miniature preview dimensions fit cleanly in f32 pixels"
        )]
        let (rx, ry, rw, rh) = (
            rect.x.clamp(1.0, 39.0) as f32,
            rect.y.clamp(1.0, 23.0) as f32,
            rect.width.clamp(5.0, 40.0) as f32,
            rect.height.clamp(4.0, 24.0) as f32,
        );
        let fill = if matches!(self.kind, WindowSizeKind::NativeFullScreen) {
            rgba(0x22c5_5e44)
        } else {
            rgba(0x6373_e855)
        };
        let stroke = if matches!(self.kind, WindowSizeKind::NativeFullScreen) {
            rgba(0x22c5_5eff)
        } else {
            rgba(0x7c8a_ffff)
        };

        div()
            .relative()
            .flex_none()
            .w(px(44.0))
            .h(px(28.0))
            .rounded(px(4.0))
            .bg(pal.page)
            .border_1()
            .border_color(pal.border)
            .child(
                div()
                    .absolute()
                    .left(px(rx + 1.0))
                    .top(px(ry + 1.0))
                    .w(px((rw - 2.0).max(4.0)))
                    .h(px((rh - 2.0).max(3.0)))
                    .rounded(px(2.0))
                    .bg(fill)
                    .border_1()
                    .border_color(stroke),
            )
    }
}

/// Kind selection inside the inline "Add custom window size" form.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum NewPresetMode {
    #[default]
    Relative,
    Anchored,
    Maximize,
    CenterKeepSize,
}

pub(super) struct NewPresetDraft {
    title: Entity<InputState>,
    mode: NewPresetMode,
    x_pct: u16,
    y_pct: u16,
    w_pct: u16,
    h_pct: u16,
    anchor: Anchor9,
}

impl NewPresetDraft {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("settings.workspaces.size_title_placeholder"))
        });
        Self {
            title,
            mode: NewPresetMode::Relative,
            x_pct: 0,
            y_pct: 0,
            w_pct: 50,
            h_pct: 100,
            anchor: Anchor9::TopLeft,
        }
    }

    fn build_kind(&self) -> WindowSizeKind {
        match self.mode {
            NewPresetMode::Relative => WindowSizeKind::RelativeRect {
                x_milli: self.x_pct.min(90).saturating_mul(10),
                y_milli: self.y_pct.min(90).saturating_mul(10),
                w_milli: self.w_pct.clamp(10, 100).saturating_mul(10),
                h_milli: self.h_pct.clamp(10, 100).saturating_mul(10),
            },
            NewPresetMode::Anchored => WindowSizeKind::Anchored {
                w_milli: self.w_pct.clamp(10, 100).saturating_mul(10),
                h_milli: self.h_pct.clamp(10, 100).saturating_mul(10),
                anchor: self.anchor,
            },
            NewPresetMode::Maximize => WindowSizeKind::Maximize,
            NewPresetMode::CenterKeepSize => WindowSizeKind::CenterKeepSize,
        }
    }
}

fn built_in_preset_ids() -> BTreeSet<Uuid> {
    BTreeSet::from([
        PRESET_LEFT_HALF_ID,
        PRESET_RIGHT_HALF_ID,
        PRESET_TOP_HALF_ID,
        PRESET_BOTTOM_HALF_ID,
        PRESET_LEFT_THIRD_ID,
        PRESET_CENTER_THIRD_ID,
        PRESET_RIGHT_THIRD_ID,
        PRESET_LEFT_TWO_THIRDS_ID,
        PRESET_RIGHT_TWO_THIRDS_ID,
        PRESET_TOP_LEFT_QUARTER_ID,
        PRESET_TOP_RIGHT_QUARTER_ID,
        PRESET_BOTTOM_LEFT_QUARTER_ID,
        PRESET_BOTTOM_RIGHT_QUARTER_ID,
        PRESET_MAXIMIZE_ID,
        PRESET_ALMOST_MAXIMIZE_ID,
        PRESET_CENTER_ID,
        PRESET_FULL_SCREEN_ID,
    ])
}

fn recipe_summary(kind: &WindowSizeKind) -> String {
    match kind {
        WindowSizeKind::Maximize => tr!("settings.workspaces.size_mode_maximize").to_string(),
        WindowSizeKind::CenterKeepSize => tr!("settings.workspaces.size_mode_center").to_string(),
        WindowSizeKind::NativeFullScreen => tr!("workspaces.canvas.full_screen").to_string(),
        WindowSizeKind::Anchored { anchor, .. } => {
            let box_rect = resolve_preset_kind(
                kind,
                Rect::new(0.0, 0.0, 100.0, 100.0),
                WindowGaps::default(),
                Rect::new(25.0, 25.0, 50.0, 50.0),
                None,
            );
            format!(
                "{box_w:.0}% × {box_h:.0}% ({anchor:?})",
                box_w = box_rect.width,
                box_h = box_rect.height
            )
        }
        WindowSizeKind::RelativeRect { .. } => {
            let box_rect = resolve_preset_kind(
                kind,
                Rect::new(0.0, 0.0, 100.0, 100.0),
                WindowGaps::default(),
                Rect::new(25.0, 25.0, 50.0, 50.0),
                None,
            );
            format!(
                "{:.0}% × {:.0}% @ {:.0}%, {:.0}%",
                box_rect.width, box_rect.height, box_rect.x, box_rect.y
            )
        }
    }
}

/// Settings group listing editable [`WindowSizePreset`] recipes with mini previews and hotkeys.
pub(super) fn window_sizes_group(panel: Entity<WorkspacesSettingsPanel>) -> SettingGroup {
    SettingGroup::new()
        .title(tr!("settings.workspaces.sizes_title"))
        .item(
            SettingItem::new(
                tr!("settings.workspaces.sizes_manage"),
                SettingField::render(move |_, window, cx| window_sizes_panel(&panel, window, cx)),
            )
            .description(tr!("settings.workspaces.sizes_desc"))
            .layout(Axis::Vertical),
        )
}

#[expect(
    clippy::too_many_lines,
    reason = "renders the Window sizes preset table, inline hotkey recorders, and custom preset creator"
)]
fn window_sizes_panel(
    panel: &Entity<WorkspacesSettingsPanel>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Div {
    let draft = window.use_keyed_state("ws-size-preset-draft", cx, NewPresetDraft::new);
    let title_input = draft.read(cx).title.clone();
    crate::ui::components::localize_placeholder(
        &title_input,
        tr!("settings.workspaces.size_title_placeholder"),
        window,
        cx,
    );

    let presets = AppState::global(cx)
        .read(cx)
        .workspace_settings()
        .size_presets
        .clone();
    let built_ins = built_in_preset_ids();
    let recording_preset = panel.read(cx).recording_preset;
    let pal = theme::palette(cx);

    let mut col = v_flex().w_full().gap_2();

    for (idx, preset) in presets.iter().enumerate() {
        let id = preset.id;
        let is_built_in = built_ins.contains(&id);
        let is_recording = recording_preset == Some(id);
        let panel_rec = panel.clone();
        let total = presets.len();

        let lbl: SharedString = if is_recording {
            tr!("clipboard.hotkey_recording")
        } else {
            match &preset.hotkey {
                Some(combo) => SharedString::from(combo.rendered_label()),
                None => tr!("settings.workspaces.record_shortcut"),
            }
        };
        let shortcut_el = Button::new(("size-preset-hotkey", idx))
            .outline()
            .xsmall()
            .label(lbl)
            .on_click(move |_, window, cx| {
                panel_rec.update(cx, |this, cx| {
                    this.start_recording_preset(id, window, cx);
                });
            });

        let row = h_flex()
            .w_full()
            .px_2p5()
            .py_1p5()
            .gap_2p5()
            .items_center()
            .justify_between()
            .rounded(px(8.0))
            .bg(pal.control)
            .border_1()
            .border_color(pal.border)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2p5()
                    .items_center()
                    .child(SizePresetMiniPreview::new(preset.kind))
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap_0()
                            .child(
                                div()
                                    .text_body()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child(preset.title.clone()),
                            )
                            .child(
                                div()
                                    .text_caption()
                                    .text_color(pal.text_muted)
                                    .truncate()
                                    .child(recipe_summary(&preset.kind)),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_1p5()
                    .items_center()
                    .child(shortcut_el)
                    .when(preset.hotkey.is_some(), |r| {
                        r.child(
                            Button::new(("size-preset-clear-hk", idx))
                                .ghost()
                                .xsmall()
                                .label("×")
                                .on_click(move |_, _, cx| {
                                    AppState::global(cx).update(cx, |state, cx| {
                                        state
                                            .commit_workspace_settings(|ws| {
                                                if let Some(p) =
                                                    ws.size_presets.iter_mut().find(|p| p.id == id)
                                                {
                                                    p.hotkey = None;
                                                }
                                            })
                                            .emit(cx);
                                    });
                                }),
                        )
                    })
                    .child(
                        Switch::new(("size-preset-menu-vis", idx))
                            .checked(preset.show_in_menus)
                            .tooltip(tr!("settings.workspaces.size_show_in_menus"))
                            .on_click(move |checked, _, cx| {
                                let val = *checked;
                                AppState::global(cx).update(cx, |state, cx| {
                                    state
                                        .commit_workspace_settings(|ws| {
                                            if let Some(p) =
                                                ws.size_presets.iter_mut().find(|p| p.id == id)
                                            {
                                                p.show_in_menus = val;
                                            }
                                        })
                                        .emit(cx);
                                });
                            }),
                    )
                    .when(idx > 0, |r| {
                        r.child(
                            Button::new(("size-preset-up", idx))
                                .ghost()
                                .xsmall()
                                .label("↑")
                                .on_click(move |_, _, cx| {
                                    AppState::global(cx).update(cx, |state, cx| {
                                        state
                                            .commit_workspace_settings(|ws| {
                                                if idx < ws.size_presets.len() && idx > 0 {
                                                    ws.size_presets.swap(idx, idx - 1);
                                                }
                                            })
                                            .emit(cx);
                                    });
                                }),
                        )
                    })
                    .when(idx + 1 < total, |r| {
                        r.child(
                            Button::new(("size-preset-down", idx))
                                .ghost()
                                .xsmall()
                                .label("↓")
                                .on_click(move |_, _, cx| {
                                    AppState::global(cx).update(cx, |state, cx| {
                                        state
                                            .commit_workspace_settings(|ws| {
                                                if idx + 1 < ws.size_presets.len() {
                                                    ws.size_presets.swap(idx, idx + 1);
                                                }
                                            })
                                            .emit(cx);
                                    });
                                }),
                        )
                    })
                    .when(!is_built_in, |r| {
                        r.child(
                            Button::new(("size-preset-del", idx))
                                .ghost()
                                .xsmall()
                                .icon(IconName::Delete)
                                .on_click(move |_, _, cx| {
                                    AppState::global(cx).update(cx, |state, cx| {
                                        state
                                            .commit_workspace_settings(|ws| {
                                                ws.size_presets.retain(|p| p.id != id);
                                            })
                                            .emit(cx);
                                    });
                                }),
                        )
                    }),
            );
        col = col.child(row);
    }

    // Inline "+ Add custom size" card + Reset defaults button.
    let draft_state = draft.read(cx);
    let preview_kind = draft_state.build_kind();
    let mode = draft_state.mode;
    let w_pct = draft_state.w_pct;
    let h_pct = draft_state.h_pct;
    let x_pct = draft_state.x_pct;
    let y_pct = draft_state.y_pct;
    let anchor = draft_state.anchor;

    let pct_stepper =
        |id: &'static str, val: u16, min: u16, max: u16, on_step: fn(&mut NewPresetDraft, i16)| {
            let d_minus = draft.clone();
            let d_plus = draft.clone();
            h_flex()
                .gap_0p5()
                .items_center()
                .child(
                    Button::new((id, 0_usize))
                        .outline()
                        .xsmall()
                        .label("−")
                        .on_click(move |_, _, cx| {
                            d_minus.update(cx, |d, cx| {
                                on_step(d, -10);
                                cx.notify();
                            });
                        }),
                )
                .child(
                    div()
                        .px_1p5()
                        .text_caption()
                        .text_color(pal.text_primary)
                        .child(format!("{val}%")),
                )
                .child(
                    Button::new((id, 1_usize))
                        .outline()
                        .xsmall()
                        .label("+")
                        .on_click(move |_, _, cx| {
                            d_plus.update(cx, |d, cx| {
                                if val < max || val > min {
                                    on_step(d, 10);
                                }
                                cx.notify();
                            });
                        }),
                )
        };

    let d_add = draft.clone();
    let add_card = v_flex()
        .w_full()
        .p_2p5()
        .gap_2()
        .rounded(px(8.0))
        .bg(pal.page)
        .border_1()
        .border_color(pal.border)
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(SizePresetMiniPreview::new(preview_kind))
                .child(div().flex_1().child(Input::new(&title_input).small()))
                .child(
                    Button::new("size-preset-add-btn")
                        .primary()
                        .small()
                        .label(tr!("settings.workspaces.size_add"))
                        .on_click(move |_, _, cx| {
                            let d = d_add.read(cx);
                            let raw_title = d.title.read(cx).value().trim().to_owned();
                            let kind = d.build_kind();
                            let title = if raw_title.is_empty() {
                                recipe_summary(&kind)
                            } else {
                                raw_title
                            };
                            let new_preset = WindowSizePreset {
                                id: Uuid::new_v4(),
                                title,
                                kind,
                                target_display: None,
                                hotkey: None,
                                show_in_menus: true,
                            };
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.size_presets.push(new_preset);
                                    })
                                    .emit(cx);
                            });
                        }),
                ),
        )
        .child(
            h_flex().gap_1().flex_wrap().children(
                [
                    (
                        NewPresetMode::Relative,
                        tr!("settings.workspaces.size_mode_relative"),
                    ),
                    (
                        NewPresetMode::Anchored,
                        tr!("settings.workspaces.size_mode_anchored"),
                    ),
                    (
                        NewPresetMode::Maximize,
                        tr!("settings.workspaces.size_mode_maximize"),
                    ),
                    (
                        NewPresetMode::CenterKeepSize,
                        tr!("settings.workspaces.size_mode_center"),
                    ),
                ]
                .into_iter()
                .enumerate()
                .map(|(mi, (m, lbl))| {
                    let d = draft.clone();
                    Button::new(("size-mode-pick", mi))
                        .xsmall()
                        .when(mode == m, Button::primary)
                        .when(mode != m, Button::outline)
                        .label(lbl)
                        .on_click(move |_, _, cx| {
                            d.update(cx, |this, cx| {
                                this.mode = m;
                                cx.notify();
                            });
                        })
                }),
            ),
        )
        .when(
            matches!(mode, NewPresetMode::Relative | NewPresetMode::Anchored),
            |c| {
                c.child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .items_center()
                        .child(div().text_caption().text_color(pal.text_muted).child("W"))
                        .child(pct_stepper("sp-w", w_pct, 10, 100, |d, delta| {
                            let next = i32::from(d.w_pct) + i32::from(delta);
                            d.w_pct = u16::try_from(next.clamp(10, 100)).unwrap_or(50);
                        }))
                        .child(div().text_caption().text_color(pal.text_muted).child("H"))
                        .child(pct_stepper("sp-h", h_pct, 10, 100, |d, delta| {
                            let next = i32::from(d.h_pct) + i32::from(delta);
                            d.h_pct = u16::try_from(next.clamp(10, 100)).unwrap_or(100);
                        }))
                        .when(mode == NewPresetMode::Relative, |r| {
                            r.child(div().text_caption().text_color(pal.text_muted).child("X"))
                                .child(pct_stepper("sp-x", x_pct, 0, 90, |d, delta| {
                                    let next = i32::from(d.x_pct) + i32::from(delta);
                                    d.x_pct = u16::try_from(next.clamp(0, 90)).unwrap_or(0);
                                }))
                                .child(div().text_caption().text_color(pal.text_muted).child("Y"))
                                .child(pct_stepper("sp-y", y_pct, 0, 90, |d, delta| {
                                    let next = i32::from(d.y_pct) + i32::from(delta);
                                    d.y_pct = u16::try_from(next.clamp(0, 90)).unwrap_or(0);
                                }))
                        })
                        .when(mode == NewPresetMode::Anchored, |r| {
                            let anchors = [
                                (Anchor9::TopLeft, "↖"),
                                (Anchor9::Top, "↑"),
                                (Anchor9::TopRight, "↗"),
                                (Anchor9::Left, "←"),
                                (Anchor9::Center, "•"),
                                (Anchor9::Right, "→"),
                                (Anchor9::BottomLeft, "↙"),
                                (Anchor9::Bottom, "↓"),
                                (Anchor9::BottomRight, "↘"),
                            ];
                            r.children(anchors.into_iter().enumerate().map(|(ai, (a, sym))| {
                                let d = draft.clone();
                                Button::new(("sp-anchor", ai))
                                    .xsmall()
                                    .when(anchor == a, Button::primary)
                                    .when(anchor != a, Button::outline)
                                    .label(sym)
                                    .on_click(move |_, _, cx| {
                                        d.update(cx, |this, cx| {
                                            this.anchor = a;
                                            cx.notify();
                                        });
                                    })
                            }))
                        }),
                )
            },
        );

    col.child(add_card).child(
        h_flex().w_full().justify_end().child(
            Button::new("size-presets-reset")
                .ghost()
                .xsmall()
                .label(tr!("settings.workspaces.sizes_reset"))
                .on_click(|_, _, cx| {
                    AppState::global(cx).update(cx, |state, cx| {
                        state
                            .commit_workspace_settings(|ws| {
                                ws.size_presets = default_window_size_presets();
                            })
                            .emit(cx);
                    });
                }),
        ),
    )
}
