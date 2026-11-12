//! The stage: the overlay drawn at the layout's own size, with an editing layer
//! on top. Every rectangle comes from the layout's geometry; this file scales
//! it and adds the grid guides, handles, row controls and context menus.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _,
    SharedString, Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement as _,
    v_flex,
};
use openlogi_core::app::ForegroundApp;
use openlogi_core::switcher_layout::{
    CanvasView, Fit, Geometry, LayoutError, MAX_COLUMNS, MAX_ROW_HEIGHT, MAX_TILE_SPAN,
    MIN_COLUMNS, Membership, Reading, Rect, Row, RowFilter, RowKind, SwitcherLayout, Tile,
    TileContent, ViewEntry, ViewRow, Visibility, WidgetView, common_frame, fit, logical_px,
};
use openlogi_core::switcher_rows::RowApp;
use openlogi_ui::switcher_card::canvas_card;
use openlogi_ui::switcher_card::{Face, Selected, tile_face};
use openlogi_ui::switcher_palette::TileState;

use super::model::Selection;
use super::{Gesture, Notice, SwitcherDesignerView, row_title, tile_key};
use crate::ui::components::control_button;
use crate::ui::theme;

/// Room kept free around the overlay on the stage, in drawn px.
const MARGIN: f32 = 60.0;
/// Height of the window's toolbar, which the stage fits under.
const TOOLBAR_H: f32 = 52.0;
/// The tile sizes the designer offers, as `(columns, rows)`: the tile's context
/// menu and the inspector's size buttons both read this list.
pub(super) const TILE_SIZES: [(u8, u8); 7] =
    [(1, 1), (2, 1), (1, 2), (2, 2), (3, 1), (3, 2), (4, 2)];

/// The row visibility icons, from the lucide set the asset source bundles.
const EYE_ICON: &str = "icons/eye.svg";
const EYE_OFF_ICON: &str = "icons/eye-off.svg";
/// The lock glyph, from the lucide set the asset source bundles.
const LOCK_ICON: &str = "action-icons/lock.svg";
pub(super) const PLUS_ICON: &str = "action-icons/plus.svg";
pub(super) const MINUS_ICON: &str = "action-icons/minus.svg";

/// A lucide glyph from the bundled set, by asset path.
pub(super) fn lucide(path: &'static str) -> Icon {
    Icon::empty().path(path)
}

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
pub(super) fn overlay_fit(layout: &SwitcherLayout, pages: usize, cx: &gpui::App) -> Fit {
    let geometry = layout.geometry_paged(RowFilter::Enabled, pages);
    let (usable_w, usable_h) = usable(cx);
    fit(geometry.w, geometry.h, usable_w, usable_h)
}

/// Where each tile of the shown layout is drawn now, keyed by its row and its
/// position in that row, which is how the stage lays them out.
fn drawn_by_position(
    view: &SwitcherDesignerView,
    layout: &SwitcherLayout,
    geometry: &Geometry,
    now: Instant,
) -> BTreeMap<(u16, usize), Rect> {
    let keyed = view.drawn_rects(now);
    let mut rects = BTreeMap::new();
    for (row, rows) in layout.rows.iter().zip(geometry.rows.iter()) {
        for index in 0..rows.tiles.len() {
            if let Some(rect) = keyed.get(&(row.id, tile_key(row, index))) {
                rects.insert((row.id, index), *rect);
            }
        }
    }
    rects
}

/// What a drag shows on the stage: the grabbed item following the pointer, and an
/// outline on the cell it would land on if released now.
fn ghost_layer(
    view: &SwitcherDesignerView,
    layout: &SwitcherLayout,
    geometry: &Geometry,
    scale: f32,
) -> Vec<gpui::AnyElement> {
    let mut out = Vec::new();
    match view.gesture {
        Some(Gesture::Item {
            dragging: true,
            pointer,
            target,
            ..
        }) => {
            out.extend(floating_item(view, pointer, scale));
            if let Some(cell) = target {
                out.extend(target_outline(layout, geometry, cell, (1, 1), scale));
            }
        }
        Some(Gesture::Move {
            size,
            target: Some(cell),
            dragging: true,
            ..
        }) => out.extend(target_outline(layout, geometry, cell, size, scale)),
        _ => {}
    }
    out
}

/// The grabbed sidebar item, drawn with the same tile face the canvas uses, centred
/// on the pointer.
fn floating_item(
    view: &SwitcherDesignerView,
    pointer: (f32, f32),
    scale: f32,
) -> Option<gpui::AnyElement> {
    let entry = match view.dragged_item.clone()? {
        TileContent::App(id) => ViewEntry::App(RowApp {
            app: ForegroundApp {
                id,
                display_name: view.dragged_name.clone(),
            },
            open: false,
        }),
        TileContent::Action(action) => ViewEntry::Action(action),
        TileContent::Widget(widget) => ViewEntry::Widget(WidgetView {
            widget,
            reading: Reading::default(),
        }),
        TileContent::Slot => return None,
    };
    let title = match &entry {
        ViewEntry::Widget(view) => super::widget_title(&view.widget),
        _ => SharedString::default(),
    };
    let size = logical_px(view.draft().cell.px()) * scale;
    let (origin_x, origin_y) = view.stage_origin.get();
    let face = tile_face(&Face {
        entry: &entry,
        icons: &view.sources.icons,
        w: size,
        h: size,
        scale,
        labels: true,
        wide: false,
        selected: Selected::Yes,
        state: TileState::Rest,
        badge: None,
        title,
        note: SharedString::default(),
        palette: openlogi_ui::switcher_palette::Palette::of(view.model.appearance()),
    });
    Some(
        div()
            .absolute()
            .left(px(pointer.0 - origin_x - size / 2.0))
            .top(px(pointer.1 - origin_y - size / 2.0))
            .opacity(0.9)
            .child(face)
            .into_any_element(),
    )
}

/// The outline of the cell a drag would land on, sized like the dragged tile.
fn target_outline(
    layout: &SwitcherLayout,
    geometry: &Geometry,
    (row, col, line): (u16, u8, u8),
    size: (u8, u8),
    scale: f32,
) -> Option<gpui::AnyElement> {
    let body = geometry
        .rows
        .iter()
        .find(|candidate| candidate.id == row)?
        .body;
    let (cell, gap) = (layout.cell.px(), layout.cell.gap());
    let step = cell + gap;
    let span = |count: u8| u32::from(count) * cell + u32::from(count.saturating_sub(1)) * gap;
    let (x, y) = (
        body.x + u32::from(col) * step,
        body.y + u32::from(line) * step,
    );
    Some(
        div()
            .absolute()
            .left(px(logical_px(x) * scale))
            .top(px(logical_px(y) * scale))
            .w(px(logical_px(span(size.0)) * scale))
            .h(px(logical_px(span(size.1)) * scale))
            .rounded(px(10.0 * scale.max(0.5)))
            .border_2()
            .border_color(theme::accent())
            .bg(theme::accent_tint())
            .into_any_element(),
    )
}

/// The stage element: the overlay, its editing layer, and the state hints.
#[expect(
    clippy::ignored_unit_patterns,
    reason = "the stage canvas only records its bounds; its paint step has no work"
)]
pub(super) fn stage(
    view: &SwitcherDesignerView,
    window: &Window,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let shown = view.preview_layout();
    let layout = &shown;
    let names = view.model.page_titles();
    let geometry = layout.geometry_paged(RowFilter::All, names.len());
    let current = view.model.current_page();
    let mut overlay = layout.view_for_designer_page(
        &view.sources,
        &names,
        u8::try_from(current).unwrap_or_default(),
    );
    overlay.appearance = view.model.appearance().clone();
    // Every page is drawn in the one frame, so the canvas does not jump between pages.
    let (frame_w, frame_h) = frame_of(view, layout, current);
    let now = Instant::now();
    let rects = drawn_by_position(view, layout, &geometry, now);
    let mut apps: BTreeMap<(u16, usize), String> = BTreeMap::new();
    for row in &mut overlay.rows {
        for (index, tile) in row.tiles.iter_mut().enumerate() {
            let key = (row.id, index);
            if let Some(rect) = rects.get(&key) {
                tile.rect = *rect;
            }
            let app = match &tile.entry {
                ViewEntry::Window(window) => Some(window.app.id.clone()),
                ViewEntry::App(app) => Some(app.app.id.clone()),
                ViewEntry::Action(_) | ViewEntry::EmptySlot | ViewEntry::Widget(_) => None,
            };
            if let Some(app) = app {
                apps.insert(key, app);
            }
        }
    }
    if view.is_animating(now) {
        window.request_animation_frame();
    }
    let viewport = window.viewport_size();
    let avail_w = (f32::from(viewport.width) - view.sidebar_w - 2.0 * MARGIN).max(120.0);
    let avail_h =
        (f32::from(viewport.height) - TOOLBAR_H - super::pages::STRIP_H - 2.0 * MARGIN).max(120.0);
    let scale = (avail_w / logical_px(frame_w))
        .min(avail_h / logical_px(frame_h))
        .min(1.0);
    let at = |v: u32| logical_px(v) * scale;
    let layers = row_layers(
        layout,
        &geometry,
        view.model.selection(),
        scale,
        &Placed {
            rects: &rects,
            apps: &apps,
            origin: &view.stage_origin,
        },
        cx,
    );

    let context_title = |row: &ViewRow| -> SharedString {
        let title = row_title(row);
        let apps: Vec<String> = layout
            .rows
            .iter()
            .find(|candidate| candidate.id == row.id)
            .map(|candidate| {
                candidate
                    .when
                    .iter()
                    .map(|id| super::sidebar::app_name(view, id))
                    .collect()
            })
            .unwrap_or_default();
        if apps.is_empty() {
            title
        } else {
            let only = tr!("switcher_designer.only_in", apps => apps.join(", "));
            SharedString::from(format!("{title} · {only}"))
        }
    };
    overlay.fit_into(frame_w, frame_h);
    // The page's own rows are laid out in `geometry`, which sits centred in the frame,
    // as `fit_into` centres the card: the layers below share that offset.
    let offset = frame_w.saturating_sub(geometry.w) / 2;
    let card = canvas_card(
        &overlay,
        scale,
        None,
        &context_title,
        &super::widget_title,
        &super::widget_note,
        &super::page_title,
    );
    // The stage reports where it sits on screen, so a drag from the sidebar knows
    // which cell the pointer is over.
    view.stage_scale.set(scale);
    let origin = view.stage_origin.clone();
    // The frame holds the card; the page's layers sit over it at the page's offset.
    let mut page = div()
        .absolute()
        .left(px(at(offset)))
        .top_0()
        .w(px(at(geometry.w)))
        .h(px(at(geometry.h)))
        .child(
            gpui::canvas(
                move |bounds, _, _| {
                    origin.set((f32::from(bounds.origin.x), f32::from(bounds.origin.y)));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
    for layer in layers {
        page = page.child(layer);
    }
    for ghost in ghost_layer(view, layout, &geometry, scale) {
        page = page.child(ghost);
    }
    let stage = div()
        .relative()
        .w(px(at(frame_w)))
        .h(px(at(frame_h)))
        .child(card)
        .child(page);

    let fit = overlay_fit(layout, view.model.page_names().len(), cx);
    // The stage scrolls both ways when the frame is larger than its area. Auto
    // margins centre it when it fits and never push its start out of reach.
    let mut column = v_flex().m_auto().items_center().child(stage);
    if !view.live {
        column = column.child(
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
    if let Some(notice) = &view.notice {
        column = column.child(notice_line(notice, cx));
    }
    if fit.capped {
        column = column.child(
            div()
                .mt_2()
                .text_size(px(11.0))
                .text_color(pal.text_danger)
                .child(tr!("switcher_designer.too_big").to_string()),
        );
    }
    v_flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .bg(pal.muted)
        .child(super::pages::page_strip(view, cx))
        .child(
            div()
                .id("designer-stage")
                .debug_selector(|| "designer-stage".into())
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_scrollbar()
                .child(column),
        )
}

/// The frame every page of the switcher is drawn in: the largest page over all
/// pages, with the page being edited as previewed.
fn frame_of(view: &SwitcherDesignerView, shown: &SwitcherLayout, current: usize) -> (u32, u32) {
    let names = view.model.page_titles();
    let views: Vec<CanvasView> = view
        .model
        .layouts()
        .iter()
        .enumerate()
        .map(|(index, page)| {
            let layout = if index == current { shown } else { page };
            layout.view_for_designer_page(
                &view.sources,
                &names,
                u8::try_from(index).unwrap_or_default(),
            )
        })
        .collect();
    common_frame(&views)
}

/// The line under the stage. A notice that reports a big edit offers Undo; a
/// refused edit only says why.
fn notice_line(notice: &Notice, cx: &mut Context<SwitcherDesignerView>) -> gpui::AnyElement {
    let pal = theme::palette(cx);
    let text = div()
        .text_size(px(12.0))
        .text_color(if notice.undo {
            pal.text_muted
        } else {
            pal.text_danger
        })
        .child(notice.text.clone());
    if !notice.undo {
        return text.mt_2().into_any_element();
    }
    h_flex()
        .mt_2()
        .gap_2()
        .items_center()
        .child(text)
        .child(
            control_button("notice-undo")
                .small()
                .label(tr!("switcher_designer.undo").to_string())
                .on_click(cx.listener(|this, _, _, cx| this.step_history(false, cx))),
        )
        .into_any_element()
}

/// The Figma-style grid of a row: one outline per cell of its body.
fn guide_layers(
    layout: &SwitcherLayout,
    row: &Row,
    body: Rect,
    scale: f32,
) -> Vec<gpui::AnyElement> {
    let at = |v: u32| logical_px(v) * scale;
    let step = layout.cell.px() + layout.cell.gap();
    let mut out: Vec<gpui::AnyElement> = Vec::new();
    // Automatic rows draw their own slots; guides are for lists, where cells are free to fill.
    if row.kind != RowKind::List {
        return out;
    }
    for line in 0..row.height {
        for col in 0..layout.columns {
            let covered = row.tiles.iter().any(|tile| {
                col >= tile.col
                    && col < tile.col + tile.w
                    && line >= tile.line
                    && line < tile.line + tile.h
            });
            if covered {
                continue;
            }
            let x = body.x + u32::from(col) * step;
            let y = body.y + u32::from(line) * step;
            out.push(
                div()
                    .absolute()
                    .left(px(at(x)))
                    .top(px(at(y)))
                    .w(px(at(layout.cell.px())))
                    .h(px(at(layout.cell.px())))
                    .rounded(px(6.0 * scale.max(0.5)))
                    .border_1()
                    .border_color(gpui::white().opacity(0.08))
                    .into_any_element(),
            );
        }
    }
    out
}

/// A list's drop targets: apps and actions dropped on its body, and the hint
/// shown while it is empty.
fn list_layers(
    row: &Row,
    body: Rect,
    scale: f32,
    cx: &mut Context<SwitcherDesignerView>,
) -> Vec<gpui::AnyElement> {
    let pal = theme::palette(cx);
    let at = |v: u32| logical_px(v) * scale;
    let mut out: Vec<gpui::AnyElement> = Vec::new();
    if row.kind != RowKind::List {
        return out;
    }
    if row.tiles.is_empty() {
        out.push(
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
    out
}

/// A row's title: selects the row, opens its menu on right-click, and carries
/// the button that shows or hides it.
fn title_layers(
    row: &Row,
    title: Option<Rect>,
    selection: Selection,
    weak: &WeakEntity<SwitcherDesignerView>,
    scale: f32,
    cx: &mut Context<SwitcherDesignerView>,
) -> Vec<gpui::AnyElement> {
    let row_id = row.id;
    let at = |v: u32| logical_px(v) * scale;
    let mut out: Vec<gpui::AnyElement> = Vec::new();
    let Some(title) = title else {
        return out;
    };
    let row_info = RowInfo::of(row);
    let enabled = row.enabled;
    // The band sets its own text colour, which the lock glyph inherits; without
    // it the glyph took no visible colour on the stage.
    let muted = theme::palette(cx).text_muted;
    out.push(
        h_flex()
            .id(gpui::ElementId::Name(format!("row-title-{row_id}").into()))
            .absolute()
            .left(px(at(title.x)))
            .top(px(at(title.y)))
            .w(px(at(title.w)))
            .h(px(at(title.h)))
            .cursor_pointer()
            .text_color(muted)
            .when(selection == Selection::Row(row_id), |this| {
                this.text_color(theme::accent())
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.select(Selection::Row(row_id), cx);
                }),
            )
            .context_menu(row_menu(weak.clone(), row_info))
            .child(div().flex_1().child(""))
            .when(row.locked, |this| {
                this.child(div().pr_1().child(lucide(LOCK_ICON).size(px(12.0))))
            })
            .child(
                div().pr_1().child(
                    // An eye icon, 16 px, centred in the 18 px band; its words are a tooltip.
                    Button::new(gpui::ElementId::Name(format!("row-toggle-{row_id}").into()))
                        .small()
                        .ghost()
                        .w(px(16.0))
                        .h(px(16.0))
                        .px_0()
                        .icon(lucide(if row.enabled { EYE_ICON } else { EYE_OFF_ICON }))
                        .tooltip(if row.enabled {
                            tr!("switcher_designer.hide_row").to_string()
                        } else {
                            tr!("switcher_designer.show_row").to_string()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let next = if enabled {
                                Visibility::Hidden
                            } else {
                                Visibility::Shown
                            };
                            let _ = this.edit(cx, |layout| layout.set_row_enabled(row_id, next));
                        })),
                ),
            )
            .into_any_element(),
    );
    out
}

/// Where the tiles are drawn now, and where the stage sits in the window.
#[derive(Clone, Copy)]
struct Placed<'a> {
    rects: &'a BTreeMap<(u16, usize), Rect>,
    apps: &'a BTreeMap<(u16, usize), String>,
    origin: &'a Rc<Cell<(f32, f32)>>,
}

/// Everything the editing layer draws, row by row: guides, drop targets, row
/// controls, tile hit areas and height handles.
fn row_layers(
    layout: &SwitcherLayout,
    geometry: &Geometry,
    selection: Selection,
    scale: f32,
    placed: &Placed<'_>,
    cx: &mut Context<SwitcherDesignerView>,
) -> Vec<gpui::AnyElement> {
    let Placed {
        rects,
        apps,
        origin: stage_origin,
    } = *placed;
    let pal = theme::palette(cx);
    let weak = cx.entity().downgrade();
    let at = |v: u32| logical_px(v) * scale;
    let step = layout.cell.px() + layout.cell.gap();
    let px_per_cell = scale * logical_px(step);
    let mut layers: Vec<gpui::AnyElement> = Vec::new();
    for (row, rows) in layout.rows.iter().zip(geometry.rows.iter()) {
        let row_id = row.id;
        let body = rows.body;
        layers.extend(guide_layers(layout, row, body, scale));
        layers.extend(list_layers(row, body, scale, cx));
        // A hidden row is veiled, but its tiles stay editable.
        if !row.enabled {
            layers.push(
                h_flex()
                    .absolute()
                    .left(px(at(body.x)))
                    .top(px(at(body.y)))
                    .w(px(at(body.w)))
                    .h(px(at(body.h)))
                    .justify_center()
                    .items_center()
                    .bg(pal.page.opacity(0.78))
                    .rounded(px(10.0 * scale.max(0.5)))
                    .text_size(px(11.0))
                    .text_color(pal.text_muted)
                    .child(tr!("switcher_designer.hidden").to_string())
                    .into_any_element(),
            );
        }
        layers.extend(title_layers(row, rows.title, selection, &weak, scale, cx));
        if row.locked {
            layers.push(locked_border(
                rows.title,
                body,
                scale,
                pal.text_muted.opacity(0.7),
            ));
        }
        layers.push(body_hit(row, body, layout, scale, stage_origin, &weak, cx));
        // Every tile gets a hit area: a row's own tiles edit on drag and have a
        // full menu; slots and items the automatic rows fill get the item menu.
        for (index, geometry_rect) in rows.tiles.iter().enumerate() {
            let key = (row_id, index);
            let rect = rects.get(&key).copied().unwrap_or(*geometry_rect);
            if let Some(tile) = row.tiles.get(index) {
                let max = (
                    MAX_TILE_SPAN.min(layout.columns.saturating_sub(tile.col)),
                    MAX_TILE_SPAN.min(MAX_ROW_HEIGHT.saturating_sub(tile.line)),
                );
                layers.push(tile_hit(
                    &TileHit {
                        rect,
                        scale,
                        px_per_cell,
                        row_id,
                        index,
                        tile,
                        max,
                        selected: selection == Selection::Tile(row_id, index),
                        locked: row.locked || tile.locked,
                    },
                    &weak,
                    cx,
                ));
            } else {
                layers.push(slot_hit(
                    rect,
                    scale,
                    row_id,
                    index,
                    apps.get(&key).cloned(),
                    weak.clone(),
                    cx,
                ));
            }
        }
        layers.push(height_handle(
            body,
            row,
            scale,
            px_per_cell,
            selection == Selection::Row(row_id),
            cx,
        ));
    }
    layers
}

/// The hit area of an item an automatic row shows, which has no tile of its own.
/// Right-click hides the app in this row or never shows it; an empty slot has
/// no app, so it has no menu.
fn slot_hit(
    rect: Rect,
    scale: f32,
    row_id: u16,
    index: usize,
    app: Option<String>,
    weak: WeakEntity<SwitcherDesignerView>,
    cx: &mut Context<SwitcherDesignerView>,
) -> gpui::AnyElement {
    let hit = div()
        .id(gpui::ElementId::Name(
            format!("slot-{row_id}-{index}").into(),
        ))
        .absolute()
        .left(px(logical_px(rect.x) * scale))
        .top(px(logical_px(rect.y) * scale))
        .w(px(logical_px(rect.w) * scale))
        .h(px(logical_px(rect.h) * scale))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| this.select(Selection::Row(row_id), cx)),
        );
    match app {
        // `occlude` keeps the row body's hit layer below from also seeing the
        // right-click, which would open its menu on top of this one.
        Some(app) => hit
            .occlude()
            .context_menu(item_menu(weak, row_id, app))
            .into_any_element(),
        None => hit.into_any_element(),
    }
}

/// The menu for an app an automatic row shows: hide it here, or never show it.
fn item_menu(
    weak: WeakEntity<SwitcherDesignerView>,
    row_id: u16,
    app: String,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |menu, _window, _cx| {
        let (weak_here, app_here) = (weak.clone(), app.clone());
        let menu = menu.item(
            PopupMenuItem::new(tr!("switcher_designer.hide_here").to_string()).on_click(
                move |_, _, cx| {
                    let _ = weak_here.update(cx, |this, cx| {
                        let _ = this.edit(cx, |layout| {
                            layout.set_blocked(row_id, &app_here, Membership::Listed)
                        });
                    });
                },
            ),
        );
        let app_never = app.clone();
        let weak_never = weak.clone();
        menu.item(
            PopupMenuItem::new(tr!("switcher_designer.never_show").to_string()).on_click(
                move |_, _, cx| {
                    let _ = weak_never.update(cx, |this, cx| {
                        let _ = this.edit(cx, |layout| {
                            layout.set_never_show(&app_never, Membership::Listed)
                        });
                    });
                },
            ),
        )
    }
}

/// The bottom-edge handle of a row: drag it to change the row's height.
fn height_handle(
    body: Rect,
    row: &Row,
    scale: f32,
    px_per_cell: f32,
    show_bar: bool,
    cx: &mut Context<SwitcherDesignerView>,
) -> gpui::AnyElement {
    let at = |v: u32| logical_px(v) * scale;
    let row_id = row.id;
    let row_base = row.height;
    let row_min = row.min_height();
    let handle_y = at(body.y + body.h) - 4.0;
    div()
        .absolute()
        .left(px(at(body.x)))
        .top(px(handle_y))
        .w(px(at(body.w)))
        .h(px(8.0))
        .cursor_row_resize()
        .when(show_bar, |handle| {
            handle.child(
                div()
                    .absolute()
                    .left(px(at(body.w) / 2.0 - 12.0))
                    .top(px(2.0))
                    .w(px(24.0))
                    .h(px(4.0))
                    .rounded(px(2.0))
                    .bg(theme::accent()),
            )
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.begin_gesture(
                    Gesture::Height {
                        row: row_id,
                        base: row_base,
                        preview: row_base,
                        min: row_min,
                        start_y: f32::from(event.position.y),
                        px_per_cell,
                    },
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .into_any_element()
}

/// What a tile's hit area needs to draw and to edit it.
struct TileHit<'a> {
    rect: Rect,
    scale: f32,
    px_per_cell: f32,
    row_id: u16,
    index: usize,
    tile: &'a Tile,
    /// The largest size the tile can grow to, in cells, from its position.
    max: (u8, u8),
    selected: bool,
    /// Whether the tile or its row is locked.
    locked: bool,
}

/// The bottom-right handle and the size label of a selected tile.
fn resize_handle_layers(
    hit: &TileHit<'_>,
    base: (u8, u8),
    cx: &mut Context<SwitcherDesignerView>,
) -> Vec<gpui::AnyElement> {
    let (row_id, index, scale) = (hit.row_id, hit.index, hit.scale);
    let width = logical_px(hit.rect.w) * scale;
    let height = logical_px(hit.rect.h) * scale;
    let accent = theme::accent();
    let pal = theme::palette(cx);
    let start_px = (hit.max.0, hit.max.1);
    let px_per_cell = hit.px_per_cell;
    let handle = div()
        .absolute()
        .left(px(width - 7.0))
        .top(px(height - 7.0))
        .w(px(14.0))
        .h(px(14.0))
        .rounded(px(3.0))
        .border_2()
        .border_color(accent)
        .bg(gpui::white())
        .cursor_nwse_resize()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.begin_gesture(
                    Gesture::Tile {
                        row: row_id,
                        index,
                        base,
                        preview: base,
                        max: start_px,
                        start: (f32::from(event.position.x), f32::from(event.position.y)),
                        px_per_cell,
                    },
                    cx,
                );
                cx.stop_propagation();
            }),
        );
    let label = div()
        .absolute()
        .left(px(0.0))
        .top(px(height + 6.0))
        .px_1()
        .rounded(px(4.0))
        .bg(accent)
        .text_size(px(11.0))
        .text_color(pal.text_primary)
        .child(format!("{}×{}", base.0, base.1));
    vec![handle.into_any_element(), label.into_any_element()]
}

/// The hit area of one of a row's own tiles: select on click, a corner handle
/// to resize when selected, and a context menu.
fn tile_hit(
    hit: &TileHit<'_>,
    weak: &WeakEntity<SwitcherDesignerView>,
    cx: &mut Context<SwitcherDesignerView>,
) -> gpui::AnyElement {
    let accent = theme::accent();
    let scale = hit.scale;
    let width = logical_px(hit.rect.w) * scale;
    let height = logical_px(hit.rect.h) * scale;
    let (row_id, index) = (hit.row_id, hit.index);
    let base = (hit.tile.w, hit.tile.h);
    let origin = (logical_px(hit.rect.x), logical_px(hit.rect.y));
    let mut tile = div()
        .id(gpui::ElementId::Name(
            format!("tile-{row_id}-{index}").into(),
        ))
        .absolute()
        .left(px(logical_px(hit.rect.x) * scale))
        .top(px(logical_px(hit.rect.y) * scale))
        .w(px(width))
        .h(px(height))
        .map(|this| {
            if hit.locked {
                this.cursor_default()
            } else {
                this.cursor_pointer()
            }
        })
        // Blocks the row body's hit layer below: every context menu opens on
        // the right-click of each hitbox under the pointer, so without this the
        // row menu opened after the tile menu.
        .occlude()
        .border_2()
        .rounded(px(10.0 * scale.max(0.5)))
        .border_color(if hit.selected {
            accent
        } else {
            gpui::transparent_black()
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                // A press starts a move: a click without travel just selects.
                this.begin_gesture(
                    Gesture::Move {
                        from_row: row_id,
                        index,
                        size: base,
                        origin,
                        start: (f32::from(event.position.x), f32::from(event.position.y)),
                        scale,
                        target: None,
                        dragging: false,
                        pressed_at: std::time::Instant::now(),
                    },
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .context_menu(tile_menu(
            weak.clone(),
            row_id,
            index,
            hit.tile.content.clone(),
            TileLimits {
                max: hit.max,
                size: base,
                locked: hit.tile.locked,
            },
        ));
    if hit.locked {
        tile = tile.child(lock_badge());
    }
    if hit.selected {
        tile = tile.children(resize_handle_layers(hit, base, cx));
    }
    tile.into_any_element()
}

/// What the tile menu needs to know about its tile.
#[derive(Clone, Copy)]
struct TileLimits {
    /// The largest size the tile can grow to, in cells, from its position.
    max: (u8, u8),
    /// The tile's size now, in cells.
    size: (u8, u8),
    locked: bool,
}

/// The tile menu: sizes that fit from the tile's position, a cell wider or
/// taller, lock, never show for apps, and remove.
fn tile_menu(
    weak: WeakEntity<SwitcherDesignerView>,
    row_id: u16,
    index: usize,
    content: TileContent,
    limits: TileLimits,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |mut menu, _window, _cx| {
        let TileLimits { max, size, locked } = limits;
        for (cols, rows) in TILE_SIZES {
            if cols > max.0 || rows > max.1 {
                continue;
            }
            menu = menu.item(
                PopupMenuItem::new(format!("{cols}×{rows}"))
                    .on_click(edit_with(&weak, move |layout| {
                        layout.resize_tile(row_id, index, cols, rows)
                    })),
            );
        }
        menu = menu.separator();
        let steps = [
            (
                "switcher_designer.wider",
                (size.0 + 1, size.1),
                size.0 < max.0,
            ),
            (
                "switcher_designer.narrower",
                (size.0.saturating_sub(1), size.1),
                size.0 > 1,
            ),
            (
                "switcher_designer.taller",
                (size.0, size.1 + 1),
                size.1 < max.1,
            ),
            (
                "switcher_designer.shorter",
                (size.0, size.1.saturating_sub(1)),
                size.1 > 1,
            ),
        ];
        for (key, (cols, rows), allowed) in steps {
            menu = menu.item(
                PopupMenuItem::new(tr!(key).to_string())
                    .disabled(!allowed)
                    .on_click(edit_with(&weak, move |layout| {
                        layout.resize_tile(row_id, index, cols, rows)
                    })),
            );
        }
        let (lock_key, lock_to) = if locked {
            ("switcher_designer.unlock", false)
        } else {
            ("switcher_designer.lock", true)
        };
        menu = menu.separator().item(
            PopupMenuItem::new(tr!(lock_key).to_string())
                .icon(lucide(LOCK_ICON))
                .on_click(edit_with(&weak, move |layout| {
                    layout.set_tile_locked(row_id, index, lock_to)
                })),
        );
        if let TileContent::App(app) = &content {
            let app = app.clone();
            menu = menu.item(
                PopupMenuItem::new(tr!("switcher_designer.never_show").to_string()).on_click(
                    edit_with(&weak, move |layout| {
                        layout.set_never_show(&app, Membership::Listed)
                    }),
                ),
            );
        }
        let weak = weak.clone();
        menu.item(
            PopupMenuItem::new(tr!("switcher_designer.remove").to_string()).on_click(
                move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        if this
                            .edit(cx, |layout| layout.remove_tile(row_id, index))
                            .is_ok()
                        {
                            this.select(Selection::None, cx);
                        }
                    });
                },
            ),
        )
    }
}

/// A menu click that applies one layout edit. A refused edit shows its notice.
fn edit_with(
    weak: &WeakEntity<SwitcherDesignerView>,
    edit: impl Fn(&mut SwitcherLayout) -> Result<(), LayoutError> + 'static,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
    let weak = weak.clone();
    move |_, _, cx| {
        let _ = weak.update(cx, |this, cx| {
            let _ = this.edit(cx, &edit);
        });
    }
}

/// The lock mark of a locked tile: a 12px glyph in a 16px circle, 4px in from
/// the top-right corner.
fn lock_badge() -> gpui::AnyElement {
    h_flex()
        .absolute()
        .top(px(4.0))
        .right(px(4.0))
        .size(px(16.0))
        .rounded_full()
        .justify_center()
        .items_center()
        .bg(gpui::black().opacity(0.55))
        .text_color(gpui::white())
        .child(lucide(LOCK_ICON).size(px(12.0)))
        .into_any_element()
}

/// The dashed outline of a locked row, around its title band and body.
fn locked_border(
    title: Option<Rect>,
    body: Rect,
    scale: f32,
    color: gpui::Hsla,
) -> gpui::AnyElement {
    let at = |v: u32| logical_px(v) * scale;
    let top = title.map_or(body.y, |title| title.y);
    div()
        .absolute()
        .left(px(at(body.x)))
        .top(px(at(top)))
        .w(px(at(body.w)))
        .h(px(at(body.y + body.h - top)))
        .border_1()
        .border_dashed()
        .border_color(color)
        .rounded(px(10.0 * scale.max(0.5)))
        .into_any_element()
}

/// A row body's hit layer, under the tiles: a right-click anywhere on the body
/// opens the row menu, even when titles are hidden. It remembers which line was
/// clicked, for the insert-line items.
fn body_hit(
    row: &Row,
    body: Rect,
    layout: &SwitcherLayout,
    scale: f32,
    stage_origin: &Rc<Cell<(f32, f32)>>,
    weak: &WeakEntity<SwitcherDesignerView>,
    cx: &mut Context<SwitcherDesignerView>,
) -> gpui::AnyElement {
    let at = |v: u32| logical_px(v) * scale;
    let row_id = row.id;
    let clicked = Rc::new(Cell::new(0_u8));
    let (origin, line_h) = (
        stage_origin.clone(),
        logical_px(layout.cell.px() + layout.cell.gap()),
    );
    let (body_top, last_line) = (logical_px(body.y), row.height.saturating_sub(1));
    let track = Rc::clone(&clicked);
    // The height grip appears while the pointer is over the body, so the drag
    // edge is discoverable. The handle layer keeps the actual drag.
    let group = SharedString::from(format!("row-body-group-{row_id}"));
    div()
        .id(gpui::ElementId::Name(format!("row-body-{row_id}").into()))
        .group(group.clone())
        .absolute()
        .left(px(at(body.x)))
        .top(px(at(body.y)))
        .w(px(at(body.w)))
        .h(px(at(body.h)))
        .when(!row.locked, |body_div| {
            body_div.child(
                div()
                    .absolute()
                    .left(px(at(body.w) / 2.0 - 12.0))
                    .top(px(at(body.h) - 2.0))
                    .w(px(24.0))
                    .h(px(4.0))
                    .rounded(px(2.0))
                    .bg(theme::accent())
                    .opacity(0.0)
                    .group_hover(group, |grip| grip.opacity(0.8)),
            )
        })
        .on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, _, _| {
            let y = (f32::from(event.position.y) - origin.get().1) / scale - body_top;
            // Truncation is the point: the line the pointer is in.
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "clamped to the row's lines first"
            )]
            let line = (y / line_h).floor().clamp(0.0, f32::from(last_line)) as u8;
            track.set(line);
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| this.select(Selection::Row(row_id), cx)),
        )
        .context_menu(row_body_menu(
            weak.clone(),
            BodyMenu::of(row, layout.columns),
            clicked,
        ))
        .into_any_element()
}

/// What the row body menu needs to know about its row.
#[derive(Clone, Copy)]
struct BodyMenu {
    id: u16,
    /// What the show or hide item switches the row to.
    next: Visibility,
    locked: bool,
    list: bool,
    height: u8,
    columns: u8,
    /// Whether no tile touches the bottom line.
    bottom_empty: bool,
}

impl BodyMenu {
    fn of(row: &Row, columns: u8) -> Self {
        let bottom = row.height.saturating_sub(1);
        Self {
            id: row.id,
            next: if row.enabled {
                Visibility::Hidden
            } else {
                Visibility::Shown
            },
            locked: row.locked,
            list: row.kind == RowKind::List,
            height: row.height,
            columns,
            bottom_empty: !row
                .tiles
                .iter()
                .any(|tile| tile.line <= bottom && bottom < tile.line + tile.h),
        }
    }
}

/// The menu of a row body: lines, columns, lock, visibility and delete. Items that
/// do not apply stay in the menu, disabled.
fn row_body_menu(
    weak: WeakEntity<SwitcherDesignerView>,
    row: BodyMenu,
    clicked: Rc<Cell<u8>>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |menu, _window, _cx| {
        let id = row.id;
        let can_add = row.list && row.height < MAX_ROW_HEIGHT;
        let item = |key: &'static str, enabled: bool| {
            PopupMenuItem::new(tr!(key).to_string()).disabled(!enabled)
        };
        let (above, below) = (Rc::clone(&clicked), Rc::clone(&clicked));
        let height = row.height;
        let (lock_key, lock_to) = if row.locked {
            ("switcher_designer.unlock_row", false)
        } else {
            ("switcher_designer.lock_row", true)
        };
        let next = row.next;
        let hide_key = if next == Visibility::Hidden {
            "switcher_designer.hide_row"
        } else {
            "switcher_designer.show_row"
        };
        let columns = row.columns;
        menu.item(
            item("switcher_designer.add_line", can_add)
                .icon(lucide(PLUS_ICON))
                .on_click(edit_with(&weak, move |layout| {
                    layout.insert_line(id, height)
                })),
        )
        .item(
            item(
                "switcher_designer.remove_line",
                row.list && row.height > 1 && row.bottom_empty,
            )
            .icon(lucide(MINUS_ICON))
            .on_click(edit_with(&weak, move |layout| {
                layout.remove_line(id, height.saturating_sub(1))
            })),
        )
        .item(
            item("switcher_designer.insert_line_above", can_add)
                .on_click(edit_with(&weak, move |layout| {
                    layout.insert_line(id, above.get())
                })),
        )
        .item(
            item("switcher_designer.insert_line_below", can_add)
                .on_click(edit_with(&weak, move |layout| {
                    layout.insert_line(id, below.get().saturating_add(1))
                })),
        )
        .separator()
        .item(
            item("switcher_designer.add_column", columns < MAX_COLUMNS)
                .icon(lucide(PLUS_ICON))
                .on_click(edit_with(&weak, move |layout| {
                    layout.set_columns(columns.saturating_add(1))
                })),
        )
        .item(
            item("switcher_designer.remove_column", columns > MIN_COLUMNS)
                .icon(lucide(MINUS_ICON))
                .on_click(edit_with(&weak, move |layout| {
                    layout.set_columns(columns.saturating_sub(1))
                })),
        )
        .separator()
        .item(
            item(lock_key, true)
                .icon(lucide(LOCK_ICON))
                .on_click(edit_with(&weak, move |layout| {
                    layout.set_row_locked(id, lock_to)
                })),
        )
        .item(
            item(hide_key, true).on_click(edit_with(&weak, move |layout| {
                layout.set_row_enabled(id, next)
            })),
        )
        .item(item("switcher_designer.delete_list", row.list).on_click({
            let weak = weak.clone();
            move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.edit(cx, |layout| layout.remove_row(id)).is_ok() {
                        this.select(Selection::None, cx);
                    }
                });
            }
        }))
    }
}

/// What a row's menu needs: its id, visibility, height and limits.
#[derive(Clone, Copy)]
struct RowInfo {
    id: u16,
    enabled: bool,
    height: u8,
    min: u8,
    list: bool,
}

impl RowInfo {
    fn of(row: &Row) -> Self {
        Self {
            id: row.id,
            enabled: row.enabled,
            height: row.height,
            min: row.min_height(),
            list: row.kind == RowKind::List,
        }
    }
}

/// The row menu: show or hide, grow or shrink by a cell, and delete.
fn row_menu(
    weak: WeakEntity<SwitcherDesignerView>,
    row: RowInfo,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |menu, _window, _cx| {
        let id = row.id;
        let weak_toggle = weak.clone();
        let next = if row.enabled {
            Visibility::Hidden
        } else {
            Visibility::Shown
        };
        let label = if row.enabled {
            tr!("switcher_designer.hide_row").to_string()
        } else {
            tr!("switcher_designer.show_row").to_string()
        };
        let mut menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = weak_toggle.update(cx, |this, cx| {
                let _ = this.edit(cx, |layout| layout.set_row_enabled(id, next));
            });
        }));
        let weak_colour = weak.clone();
        menu = menu.item(
            PopupMenuItem::new(tr!("switcher_designer.colour_all_in_row").to_string()).on_click(
                move |_, _, cx| {
                    let _ = weak_colour.update(cx, |this, cx| {
                        this.colour_row_from_selection(id, cx);
                    });
                },
            ),
        );
        if row.height < MAX_ROW_HEIGHT {
            let weak_taller = weak.clone();
            let taller = row.height + 1;
            menu = menu.item(
                PopupMenuItem::new(tr!("switcher_designer.taller").to_string()).on_click(
                    move |_, _, cx| {
                        let _ = weak_taller.update(cx, |this, cx| {
                            let _ = this.edit(cx, |layout| layout.set_row_height(id, taller));
                        });
                    },
                ),
            );
        }
        if row.height > row.min {
            let weak_shorter = weak.clone();
            let shorter = row.height - 1;
            menu = menu.item(
                PopupMenuItem::new(tr!("switcher_designer.shorter").to_string()).on_click(
                    move |_, _, cx| {
                        let _ = weak_shorter.update(cx, |this, cx| {
                            let _ = this.edit(cx, |layout| layout.set_row_height(id, shorter));
                        });
                    },
                ),
            );
        }
        if row.list {
            let weak_delete = weak.clone();
            menu = menu.item(
                PopupMenuItem::new(tr!("switcher_designer.delete_row").to_string()).on_click(
                    move |_, _, cx| {
                        let _ = weak_delete.update(cx, |this, cx| {
                            let _ = this.edit(cx, |layout| layout.remove_row(id));
                            this.select(Selection::None, cx);
                        });
                    },
                ),
            );
        }
        menu
    }
}
