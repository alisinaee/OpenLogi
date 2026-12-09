//! Full inline Zone Layout Editor: preset gallery, interactive zone map,
//! grid steppers, merge / split / delete, app-to-zone assignment, and gap.

use gpui::{
    ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px, rgba,
};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use openlogi_workspaces_core::layout::{LayoutPreset, SplitAxis, ZoneLayout};
use openlogi_workspaces_core::model::Rect;
use openlogi_workspaces_core::profile::WorkspaceProfile;
use uuid::Uuid;

use super::WorkspacesView;
use super::layout_zones::{
    MergeError, app_key, grid_dims, grid_layout, merge_bounds, merge_zones, reindex, step_grid_dim,
    zone_name,
};
use crate::ui::theme::{Palette, Typography as _};

/// The localized name of a built-in preset, shared by the layout menus and the applied-layout banner.
pub(super) fn preset_label(preset: LayoutPreset) -> SharedString {
    match preset {
        LayoutPreset::Halves => tr!("workspaces.layout.preset_halves"),
        LayoutPreset::Thirds => tr!("workspaces.layout.preset_thirds"),
        LayoutPreset::TwoThirdsLeft => tr!("workspaces.layout.preset_two_thirds_left"),
        LayoutPreset::TwoThirdsRight => tr!("workspaces.layout.preset_two_thirds_right"),
        LayoutPreset::Quarters => tr!("workspaces.layout.preset_quarters"),
        LayoutPreset::FocusCenter => tr!("workspaces.layout.preset_focus"),
    }
}

/// Which dimension a grid stepper changes.
#[derive(Clone, Copy)]
enum GridAxis {
    Rows,
    Columns,
}

/// Replace the zone selection, keeping the last id as the primary zone.
fn set_selection(view: &mut WorkspacesView, ids: Vec<Uuid>) {
    view.selected_zone_id = ids.last().copied();
    view.zone_selection = ids;
}

/// Plain click selects one zone; shift-click toggles it in or out of the selection.
fn click_zone(view: &mut WorkspacesView, zid: Uuid, additive: bool) {
    let mut ids = if additive {
        view.zone_selection.clone()
    } else {
        Vec::new()
    };
    if let Some(pos) = ids.iter().position(|id| *id == zid) {
        if additive {
            ids.remove(pos);
        }
    } else {
        ids.push(zid);
    }
    set_selection(view, ids);
}

/// Regenerate the active layout as an even grid after a stepper change.
fn step_grid(view: &mut WorkspacesView, axis: GridAxis, delta: i16) {
    // A non-grid layout (merged zones, an uneven preset) restarts from one cell.
    let (rows, cols) = grid_dims(&view.active_layout).unwrap_or((1, 1));
    let (rows, cols) = match axis {
        GridAxis::Rows => (step_grid_dim(rows, delta), cols),
        GridAxis::Columns => (rows, step_grid_dim(cols, delta)),
    };
    view.active_layout = grid_layout(rows, cols, view.active_layout.gap);
    let first = view.active_layout.zones.first().map(|z| z.id);
    set_selection(view, first.into_iter().collect());
}

/// Tag the first window of `key` in the active profile with the selected zone,
/// moving it onto the zone's rectangle on the active display. Goes through the
/// draft, so it is undoable like any other edit.
fn assign_app_to_zone(view: &mut WorkspacesView, key: String, cx: &mut Context<WorkspacesView>) {
    let Some(zid) = view.selected_zone_id else {
        return;
    };
    let Some(zone) = view
        .active_layout
        .zones
        .iter()
        .find(|z| z.id == zid)
        .cloned()
    else {
        return;
    };
    let gap = view.active_layout.gap;
    let target = view.active_monitor_uuid.clone();
    let name = zone_name(&zone);
    let zone_rect = zone.rect;
    view.mutate_draft(
        move |p: &mut WorkspaceProfile| {
            let disp = target
                .as_deref()
                .and_then(|u| p.displays.iter().find(|d| d.uuid.eq_ignore_ascii_case(u)))
                .or_else(|| p.displays.first())
                .cloned();
            let Some(disp) = disp else {
                return;
            };
            let idx = p
                .windows
                .iter()
                .position(|w| {
                    app_key(&w.app) == key && w.display_uuid.eq_ignore_ascii_case(&disp.uuid)
                })
                .or_else(|| p.windows.iter().position(|w| app_key(&w.app) == key));
            let Some(idx) = idx else {
                return;
            };
            let frame = zone_rect.to_rect(disp.visible_frame, gap);
            let win = &mut p.windows[idx];
            win.zone_name = Some(name);
            win.display_uuid.clone_from(&disp.uuid);
            super::apply_frame_with_relative(win, frame, disp.visible_frame);
        },
        cx,
    );
    cx.notify();
}

fn preset_bar(cx: &mut Context<WorkspacesView>) -> impl IntoElement {
    let presets = [
        LayoutPreset::Halves,
        LayoutPreset::Thirds,
        LayoutPreset::TwoThirdsLeft,
        LayoutPreset::TwoThirdsRight,
        LayoutPreset::Quarters,
        LayoutPreset::FocusCenter,
    ];
    let mut bar = h_flex()
        .gap_1()
        .flex_wrap()
        .items_center()
        .child(div().text_caption().child(tr!("workspaces.layout.presets")));
    for (idx, preset) in presets.into_iter().enumerate() {
        bar = bar.child(
            Button::new(("preset", idx))
                .outline()
                .small()
                .label(preset_label(preset))
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.active_layout = ZoneLayout::from_preset(
                        Uuid::nil(),
                        preset,
                        preset_label(preset).to_string(),
                        None,
                        v.active_layout.gap,
                    );
                    let first = v.active_layout.zones.first().map(|z| z.id);
                    set_selection(v, first.into_iter().collect());
                    cx.notify();
                })),
        );
    }
    bar
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "zone rectangles are converted to f32 UI pixels"
)]
fn zone_map(
    view: &WorkspacesView,
    pal: &Palette,
    map_w: f64,
    map_h: f64,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let bounds = Rect::new(0.0, 0.0, map_w, map_h);
    let mut preview = div()
        .relative()
        .w(px(map_w as f32))
        .h(px(map_h as f32))
        .rounded(px(12.0))
        .border_1()
        .border_color(pal.border)
        .bg(pal.panel);
    for z in &view.active_layout.zones {
        let r = z.rect.to_rect(bounds, view.active_layout.gap);
        let zid = z.id;
        let selected = view.zone_selection.contains(&zid);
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
                .on_click(cx.listener(move |v, ev: &ClickEvent, _, cx| {
                    click_zone(v, zid, ev.modifiers().shift);
                    cx.notify();
                }))
                .child(div().text_body().child(
                    tr!("workspaces.layout.zone_number", number => (z.index + 1).to_string()),
                ))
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
    preview
}

fn grid_stepper(
    pal: &Palette,
    axis: GridAxis,
    value: Option<u16>,
    label: SharedString,
    ids: (&'static str, &'static str),
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    h_flex()
        .gap_1()
        .items_center()
        .child(div().text_caption().text_color(pal.text_muted).child(label))
        .child(
            Button::new(ids.0)
                .outline()
                .xsmall()
                .label("-")
                .on_click(cx.listener(move |v, _, _, cx| {
                    step_grid(v, axis, -1);
                    cx.notify();
                })),
        )
        .child(
            div()
                .min_w(px(16.0))
                .text_center()
                .child(value.map_or_else(|| "–".to_owned(), |v| v.to_string())),
        )
        .child(
            Button::new(ids.1)
                .outline()
                .xsmall()
                .label("+")
                .on_click(cx.listener(move |v, _, _, cx| {
                    step_grid(v, axis, 1);
                    cx.notify();
                })),
        )
}

fn assign_row(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let mut row = h_flex().gap_2().flex_wrap().items_center().child(
        div()
            .text_caption()
            .text_color(pal.text_muted)
            .child(tr!("workspaces.layout.assign_app")),
    );
    if view.selected_zone_id.is_none() {
        return row.child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.layout.assign_needs_zone")),
        );
    }
    let apps = assignable_apps(view.active_profile());
    if apps.is_empty() {
        return row.child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.layout.assign_needs_apps")),
        );
    }
    for (idx, (key, name)) in apps.into_iter().enumerate() {
        row = row.child(
            Button::new(("assign-app", idx))
                .outline()
                .xsmall()
                .label(name)
                .on_click(cx.listener(move |v, _, _, cx| {
                    assign_app_to_zone(v, key.clone(), cx);
                })),
        );
    }
    row
}

/// Distinct apps in `profile`, keyed as [`app_key`] and labelled with their name.
fn assignable_apps(profile: Option<&WorkspaceProfile>) -> Vec<(String, SharedString)> {
    let mut out: Vec<(String, SharedString)> = Vec::new();
    for w in profile.iter().flat_map(|p| p.windows.iter()) {
        let key = app_key(&w.app);
        if !out.iter().any(|(k, _)| *k == key) {
            out.push((key, SharedString::from(w.app.name.clone())));
        }
    }
    out
}

/// Split, merge, delete and gap controls under the zone map.
fn zone_controls(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let merge = merge_bounds(&view.active_layout, &view.zone_selection);
    let merge_tip = match merge {
        Ok(_) => tr!("workspaces.layout.merge_hint"),
        Err(MergeError::TooFew) => tr!("workspaces.layout.merge_needs_two"),
        Err(MergeError::NotRectangle) => tr!("workspaces.layout.merge_not_rectangle"),
    };
    h_flex()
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
                .label(tr!("workspaces.layout.split_vertical"))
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
                .label(tr!("workspaces.layout.split_horizontal"))
                .on_click(cx.listener(|v, _, _, cx| {
                    if let Some(zid) = v.selected_zone_id {
                        v.active_layout.split_zone(zid, SplitAxis::Horizontal, 0.5);
                        cx.notify();
                    }
                })),
        )
        .child(
            Button::new("zone-merge")
                .outline()
                .small()
                .disabled(merge.is_err())
                .tooltip(merge_tip)
                .label(tr!("workspaces.layout.merge"))
                .on_click(cx.listener(|v, _, _, cx| {
                    let ids = v.zone_selection.clone();
                    if let Ok(keep) = merge_zones(&mut v.active_layout, &ids) {
                        set_selection(v, vec![keep]);
                        cx.notify();
                    }
                })),
        )
        .child(
            Button::new("zone-delete")
                .ghost()
                .small()
                .label(tr!("workspaces.layout.delete_zone"))
                .on_click(cx.listener(|v, _, _, cx| {
                    if v.active_layout.zones.len() > 1
                        && let Some(zid) = v.selected_zone_id
                    {
                        v.active_layout.zones.retain(|z| z.id != zid);
                        reindex(&mut v.active_layout);
                        let first = v.active_layout.zones.first().map(|z| z.id);
                        set_selection(v, first.into_iter().collect());
                        cx.notify();
                    }
                })),
        )
        .child(
            div()
                .pl_2()
                .text_caption()
                .text_color(pal.text_muted)
                .child(
                    tr!("workspaces.layout.gap", value => format!("{:.0}", view.active_layout.gap)),
                ),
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
        )
}

pub(super) fn render_layout_editor(
    view: &WorkspacesView,
    pal: &Palette,
    canvas_w: f64,
    canvas_h: f64,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let map_w = (canvas_w - 64.0).clamp(380.0, 780.0);
    let map_h = (canvas_h - 250.0).clamp(200.0, 480.0);
    let dims = grid_dims(&view.active_layout);

    let grid_bar = h_flex()
        .gap_3()
        .items_center()
        .child(grid_stepper(
            pal,
            GridAxis::Rows,
            dims.map(|(rows, _)| rows),
            tr!("workspaces.layout.rows"),
            ("grid-rows-dec", "grid-rows-inc"),
            cx,
        ))
        .child(grid_stepper(
            pal,
            GridAxis::Columns,
            dims.map(|(_, cols)| cols),
            tr!("workspaces.layout.columns"),
            ("grid-cols-dec", "grid-cols-inc"),
            cx,
        ));

    v_flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .p_4()
        .gap_3()
        .bg(pal.page)
        .child(preset_bar(cx))
        .child(grid_bar)
        .child(zone_map(view, pal, map_w, map_h, cx))
        .child(zone_controls(view, pal, cx))
        .child(assign_row(view, pal, cx))
}
