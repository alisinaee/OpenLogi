//! Full inline Zone Layout Editor: preset gallery, interactive zone map,
//! Vertical/Horizontal split, Delete Zone, and Gap controls.

use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, rgba,
};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use openlogi_workspaces_core::layout::{LayoutPreset, SplitAxis, ZoneLayout};
use openlogi_workspaces_core::model::Rect;
use uuid::Uuid;

use super::WorkspacesView;
use crate::ui::theme::{Palette, Typography as _};

#[expect(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    reason = "renders the interactive zone layout editor, preset strip, and split/gap controls in f32 UI pixels"
)]
pub(super) fn render_layout_editor(
    view: &WorkspacesView,
    pal: &Palette,
    canvas_w: f64,
    canvas_h: f64,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let presets = [
        ("Halves", LayoutPreset::Halves),
        ("Thirds", LayoutPreset::Thirds),
        ("2/3 Left", LayoutPreset::TwoThirdsLeft),
        ("2/3 Right", LayoutPreset::TwoThirdsRight),
        ("Quarters", LayoutPreset::Quarters),
        ("Focus", LayoutPreset::FocusCenter),
    ];
    let mut preset_bar = h_flex().gap_1().flex_wrap().items_center().child(
        div()
            .text_caption()
            .text_color(pal.text_muted)
            .child("Presets:"),
    );
    for (idx, (label, preset)) in presets.into_iter().enumerate() {
        preset_bar = preset_bar.child(
            Button::new(("preset", idx))
                .outline()
                .small()
                .label(label)
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.active_layout = ZoneLayout::from_preset(
                        Uuid::nil(),
                        preset,
                        label,
                        None,
                        v.active_layout.gap,
                    );
                    v.selected_zone_id = v.active_layout.zones.first().map(|z| z.id);
                    cx.notify();
                })),
        );
    }

    let map_w = (canvas_w - 64.0).clamp(380.0, 780.0);
    let map_h = (canvas_h - 190.0).clamp(240.0, 480.0);
    let preview_bounds = Rect::new(0.0, 0.0, map_w, map_h);
    let mut preview = div()
        .relative()
        .w(px(map_w as f32))
        .h(px(map_h as f32))
        .rounded(px(12.0))
        .border_1()
        .border_color(pal.border)
        .bg(pal.panel);

    for z in &view.active_layout.zones {
        let r = z.rect.to_rect(preview_bounds, view.active_layout.gap);
        let zid = z.id;
        let selected = view.selected_zone_id == Some(zid);
        preview = preview.child(
            div()
                .id(("zone-cell", zid.as_u128() as usize))
                .absolute()
                .left(px(r.x as f32))
                .top(px(r.y as f32))
                .w(px(r.width as f32))
                .h(px(r.height as f32))
                .rounded(px(8.0))
                .border_2()
                .border_color(if selected {
                    rgba(0x3b82_f6ff).into()
                } else {
                    pal.border
                })
                .bg(if selected { pal.control } else { pal.page })
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.selected_zone_id = Some(zid);
                    cx.notify();
                }))
                .child(div().text_body().child(format!("Zone {}", z.index + 1)))
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(format!(
                            "{:.0}% × {:.0}%",
                            z.rect.width * 100.0,
                            z.rect.height * 100.0
                        )),
                ),
        );
    }

    let controls = h_flex()
        .gap_2()
        .items_center()
        .p_2()
        .rounded(px(10.0))
        .border_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .child(
            Button::new("zone-split-v")
                .outline()
                .small()
                .label("Split Left | Right")
                .on_click(cx.listener(|v, _, _, cx| {
                    if let Some(zid) = v.selected_zone_id {
                        v.active_layout.split_zone(zid, SplitAxis::Vertical, 0.5);
                        cx.notify();
                    }
                })),
        )
        .child(
            Button::new("zone-split-h")
                .outline()
                .small()
                .label("Split Top / Bottom")
                .on_click(cx.listener(|v, _, _, cx| {
                    if let Some(zid) = v.selected_zone_id {
                        v.active_layout.split_zone(zid, SplitAxis::Horizontal, 0.5);
                        cx.notify();
                    }
                })),
        )
        .child(
            Button::new("zone-delete")
                .ghost()
                .small()
                .label("Delete Zone")
                .on_click(cx.listener(|v, _, _, cx| {
                    if v.active_layout.zones.len() > 1
                        && let Some(zid) = v.selected_zone_id
                    {
                        v.active_layout.zones.retain(|z| z.id != zid);
                        for (i, z) in v.active_layout.zones.iter_mut().enumerate() {
                            z.index = u16::try_from(i).unwrap_or(u16::MAX);
                        }
                        v.selected_zone_id = v.active_layout.zones.first().map(|z| z.id);
                        cx.notify();
                    }
                })),
        )
        .child(
            div()
                .pl_2()
                .text_caption()
                .text_color(pal.text_muted)
                .child(format!("Gap: {:.0}pt", view.active_layout.gap)),
        )
        .child(
            Button::new("zone-gap-dec")
                .outline()
                .xsmall()
                .label("-")
                .on_click(cx.listener(|v, _, _, cx| {
                    v.active_layout.gap = (v.active_layout.gap - 4.0).max(0.0);
                    cx.notify();
                })),
        )
        .child(
            Button::new("zone-gap-inc")
                .outline()
                .xsmall()
                .label("+")
                .on_click(cx.listener(|v, _, _, cx| {
                    v.active_layout.gap = (v.active_layout.gap + 4.0).min(40.0);
                    cx.notify();
                })),
        );

    v_flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .p_4()
        .gap_3()
        .bg(pal.page)
        .child(preset_bar)
        .child(preview)
        .child(controls)
}
