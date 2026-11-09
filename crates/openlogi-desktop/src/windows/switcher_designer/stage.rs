//! The stage: the overlay drawn at the layout's own size, with an editing layer
//! on top. Every rectangle comes from the layout's geometry; this file only
//! scales it and adds the selection outlines and the drop targets.

use gpui::{
    Context, Hsla, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use openlogi_core::switcher_layout::{
    Fit, Geometry, Rect, RowFilter, RowKind, SwitcherLayout, fit, logical_px,
};
use openlogi_ui::switcher_card::canvas_card;

use super::model::Selection;
use super::sidebar::{DraggedAction, DraggedApp};
use super::{SwitcherDesignerView, row_title};
use crate::ui::theme;

/// Room kept free around the overlay on the stage, in drawn px.
const MARGIN: f32 = 60.0;
/// Height of the window's toolbar, which the stage fits under.
const TOOLBAR_H: f32 = 52.0;
/// Width of the sidebar, which the stage fits beside.
const SIDEBAR_W: f32 = 320.0;

/// The overlay's usable area on the window's display, in logical px.
pub(super) fn usable(cx: &gpui::App) -> (f32, f32) {
    cx.primary_display().map_or((1440.0, 900.0), |display| {
        let size = display.visible_bounds().size;
        (f32::from(size.width), f32::from(size.height))
    })
}

/// How the overlay is fitted on the display: its scale and whether the 80%
/// cap limited it. The designer and the overlay use the same rule.
#[must_use]
pub(super) fn overlay_fit(layout: &SwitcherLayout, cx: &gpui::App) -> Fit {
    let geometry = layout.geometry(RowFilter::Enabled);
    let (usable_w, usable_h) = usable(cx);
    fit(geometry.w, geometry.h, usable_w, usable_h)
}

/// The stage element: the overlay, its editing layer, and the state hints.
pub(super) fn stage(
    view: &SwitcherDesignerView,
    window: &Window,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let layout = view.draft();
    let geometry = layout.geometry(RowFilter::All);
    let overlay = layout.view_for_designer(&view.sources);
    let viewport = window.viewport_size();
    let avail_w = (f32::from(viewport.width) - SIDEBAR_W - 2.0 * MARGIN).max(120.0);
    let avail_h = (f32::from(viewport.height) - TOOLBAR_H - 2.0 * MARGIN).max(120.0);
    let scale = (avail_w / logical_px(geometry.w))
        .min(avail_h / logical_px(geometry.h))
        .min(1.0);
    let at = |v: u32| logical_px(v) * scale;
    let selection = view.model.selection();

    let layers = row_layers(layout, &geometry, selection, scale, cx);
    let card = canvas_card(&overlay, scale, &row_title);
    let width = at(geometry.w);
    let height = at(geometry.h);
    let mut stage = div().relative().w(px(width)).h(px(height)).child(card);
    for layer in layers {
        stage = stage.child(layer);
    }

    let fit = overlay_fit(layout, cx);
    let mut root = v_flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .justify_center()
        .bg(pal.page)
        .child(stage);
    if !view.live {
        root = root.child(
            div()
                .mt_2()
                .px_2()
                .py_1()
                .rounded(px(999.0))
                .bg(pal.control)
                .text_size(px(11.0))
                .text_color(pal.text_muted)
                .child(tr!("switcher_designer.sample_data").to_string()),
        );
    }
    if fit.capped {
        root = root.child(
            div()
                .mt_2()
                .text_size(px(11.0))
                .text_color(pal.text_danger)
                .child(tr!("switcher_designer.too_big").to_string()),
        );
    }
    root
}

/// The editing layer of every row: drop targets, empty-list hints, row titles and tile hit areas.
fn row_layers(
    layout: &SwitcherLayout,
    geometry: &Geometry,
    selection: Selection,
    scale: f32,
    cx: &mut Context<SwitcherDesignerView>,
) -> Vec<gpui::AnyElement> {
    let pal = theme::palette(cx);
    let at = |v: u32| logical_px(v) * scale;
    let mut layers: Vec<gpui::AnyElement> = Vec::new();
    for (row, rows) in layout.rows.iter().zip(geometry.rows.iter()) {
        let row_id = row.id;
        let body = rows.body;
        // Drop target for apps: a list row takes an app dropped on its body.
        if row.kind == RowKind::List {
            layers.push(
                div()
                    .absolute()
                    .left(px(at(body.x)))
                    .top(px(at(body.y)))
                    .w(px(at(body.w)))
                    .h(px(at(body.h)))
                    .drag_over::<DraggedApp>(|style, _, _, _| style.bg(theme::accent_tint()))
                    .on_drop(cx.listener(move |this, dragged: &DraggedApp, _, cx| {
                        this.place_app(row_id, dragged.id.clone(), cx);
                    }))
                    .drag_over::<DraggedAction>(|style, _, _, _| style.bg(theme::accent_tint()))
                    .on_drop(cx.listener(move |this, dragged: &DraggedAction, _, cx| {
                        this.place_action(row_id, dragged.entry.clone(), cx);
                    }))
                    .into_any_element(),
            );
            if row.tiles.is_empty() {
                layers.push(
                    h_flex()
                        .absolute()
                        .left(px(at(body.x)))
                        .top(px(at(body.y)))
                        .w(px(at(body.w)))
                        .h(px(at(body.h)))
                        .justify_center()
                        .items_center()
                        .border_1()
                        .border_color(pal.border)
                        .rounded(px(10.0 * scale.max(0.5)))
                        .text_size(px(12.0))
                        .text_color(pal.text_muted)
                        .child(tr!("switcher_designer.drop_here").to_string())
                        .into_any_element(),
                );
            }
        }
        // Row title: selects the row.
        if let Some(title) = rows.title {
            layers.push(
                div()
                    .absolute()
                    .left(px(at(title.x)))
                    .top(px(at(title.y)))
                    .w(px(at(title.w)))
                    .h(px(at(title.h)))
                    .cursor_pointer()
                    .when_selected_row(selection, row_id)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.select(Selection::Row(row_id), cx);
                        }),
                    )
                    .into_any_element(),
            );
        }
        // Tiles: the first `row.tiles.len()` are the row's own, the rest are fill slots.
        for (index, rect) in rows.tiles.iter().enumerate() {
            if index < row.tiles.len() {
                layers.push(tile_hit(
                    *rect,
                    scale,
                    Selection::Tile(row_id, index),
                    selection,
                    cx,
                ));
            }
        }
    }
    layers
}

/// The hit area of one of the row's own tiles, outlined when selected.
fn tile_hit(
    rect: Rect,
    scale: f32,
    target: Selection,
    selection: Selection,
    cx: &mut Context<SwitcherDesignerView>,
) -> gpui::AnyElement {
    let selected = selection == target;
    let accent: Hsla = theme::accent();
    let mut tile = div()
        .absolute()
        .left(px(logical_px(rect.x) * scale))
        .top(px(logical_px(rect.y) * scale))
        .w(px(logical_px(rect.w) * scale))
        .h(px(logical_px(rect.h) * scale))
        .cursor_pointer()
        .border_2()
        .rounded(px(10.0 * scale.max(0.5)))
        .border_color(if selected {
            accent
        } else {
            Hsla::transparent_black()
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| this.select(target, cx)),
        );
    if !selected {
        tile = tile.hover(|style| style.border_color(accent.opacity(0.5)));
    }
    tile.into_any_element()
}

/// Extension used by the row-title hit area to outline a selected row.
trait SelectedRow {
    fn when_selected_row(self, selection: Selection, row_id: u16) -> Self;
}

impl SelectedRow for gpui::Div {
    fn when_selected_row(self, selection: Selection, row_id: u16) -> Self {
        if selection == Selection::Row(row_id) {
            self.text_color(theme::accent())
        } else {
            self
        }
    }
}
