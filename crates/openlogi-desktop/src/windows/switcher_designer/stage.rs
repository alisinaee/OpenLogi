//! The stage: the docked page strip above a centered, scrollable studio canvas
//! drawing the real overlay card with a quiet editing layer on top.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    Anchor, AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
    v_flex,
};
use openlogi_core::app::ForegroundApp;
use openlogi_core::switcher_layout::{
    CardSize, Fit, Geometry, LayoutError, MAX_COLUMNS, MAX_ROW_HEIGHT, MAX_TILE_SPAN, MIN_COLUMNS,
    Material, Membership, Reading, Rect, Row, RowFilter, RowKind, SwitcherLayout, SwitcherSources,
    Tile, TileContent, TileTint, ViewEntry, ViewRow, Visibility, WidgetView, centre_shown,
    centres_shown, fit, logical_px,
};
use openlogi_core::switcher_rows::RowApp;
use openlogi_ui::switcher_card::{Face, Selected, canvas_card, tile_face};

use super::model::Selection;
use super::{
    Gesture, HistoryStep, Notice, NoticeKind, StageBackdrop, StageMode, SwitcherDesignerView,
    TILE_SIZES, row_title, tile_key,
};
use crate::ui::theme::{self, Typography as _};

/// Room kept free around the overlay on the stage, in drawn px.
const MARGIN: f32 = 32.0;
/// Height of the window's toolbar, which the stage fits under.
const TOOLBAR_H: f32 = 52.0;

/// Bundled icon paths used across the designer chrome.
const LOCK_ICON: &str = "action-icons/lock.svg";
const EYE_ICON: &str = "icons/eye.svg";
const EYE_OFF_ICON: &str = "icons/eye-off.svg";
const MORE_ICON: &str = "icons/ellipsis.svg";
pub(super) const PLUS_ICON: &str = "action-icons/plus.svg";
pub(super) const MINUS_ICON: &str = "action-icons/minus.svg";

/// A lucide glyph from the bundled asset sources, by asset path.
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

/// How the overlay is fitted on the display: its scale and whether the
/// screen's size limited it. The designer and the overlay use the same rule.
#[must_use]
pub(super) fn overlay_fit(geometry: &Geometry, cx: &gpui::App) -> Fit {
    let (usable_w, usable_h) = usable(cx);
    fit(geometry.w, geometry.h, usable_w, usable_h)
}

/// The free slots of every automatic row, by row and position.
fn empty_slots(
    view: &SwitcherDesignerView,
    layout: &SwitcherLayout,
) -> std::collections::BTreeSet<(u16, usize)> {
    layout
        .view_for_designer_page(&view.sources, view.model.page_names(), 0)
        .rows
        .iter()
        .flat_map(|row| {
            row.tiles
                .iter()
                .enumerate()
                .filter(|(_, tile)| matches!(tile.entry, ViewEntry::EmptySlot))
                .map(|(index, _)| (row.id, index))
        })
        .collect()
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
    // A row that centres what it shows does so here too, as in the overlay. Its
    // free slots have no place of their own then. While a drag is on, rows with
    // tiles of their own stay on the cells it lands on.
    let lifted = view.gesture.is_some_and(|gesture| gesture.is_lifted());
    let empty = empty_slots(view, layout);
    for (row, rows) in layout.rows.iter().zip(geometry.rows.iter()) {
        if !centres_shown(row) || (lifted && !row.tiles.is_empty()) {
            continue;
        }
        let mut shown: Vec<&mut Rect> = Vec::new();
        for ((id, index), rect) in &mut rects {
            if *id != row.id {
                continue;
            }
            if empty.contains(&(*id, *index)) {
                (rect.w, rect.h) = (0, 0);
            } else {
                shown.push(rect);
            }
        }
        if shown.is_empty() {
            continue;
        }
        centre_shown(row, rows.body, &mut shown);
    }
    rects
}

/// The held tile, drawn above the whole window with the same face the canvas uses.
pub(super) fn floating_tile(view: &SwitcherDesignerView, now: Instant) -> Option<AnyElement> {
    let [x, y, w, h] = view.held_rect(now)?;
    let (entry, tint) = held_entry(view)?;
    let title = match &entry {
        ViewEntry::Widget(view) => super::widget_title(&view.widget),
        _ => SharedString::default(),
    };
    let scale = view.stage_scale.get();
    let (origin_x, origin_y) = view.stage_origin.get();
    let palette = openlogi_ui::switcher_palette::Palette::of(&view.preview_appearance());
    let face = tile_face(&Face {
        entry: &entry,
        icons: &view.sources.icons,
        w: w * scale,
        h: h * scale,
        scale,
        labels: view.draft().labels == Visibility::Shown,
        wide: w >= 1.8 * h,
        selected: Selected::No,
        badge: None,
        title,
        note: SharedString::default(),
        palette: openlogi_ui::switcher_card::tile_palette(
            &palette,
            &entry,
            &view.sources.icons,
            tint,
        ),
        tint,
        status: None,
    });
    Some(
        div()
            .absolute()
            .left(px(origin_x + x * scale))
            .top(px(origin_y + y * scale))
            .rounded(px(14.0 * scale.max(0.5)))
            .shadow_xl()
            .child(face)
            .into_any_element(),
    )
}

/// What the held tile shows, and its tint.
fn held_entry(view: &SwitcherDesignerView) -> Option<(ViewEntry, Option<TileTint>)> {
    if let Some(Gesture::Move {
        from_row, index, ..
    }) = view.gesture
    {
        return view
            .draft()
            .view_for_designer_page(&view.sources, view.model.page_names(), 0)
            .rows
            .into_iter()
            .find(|row| row.id == from_row)?
            .tiles
            .into_iter()
            .nth(index)
            .map(|tile| (tile.entry, tile.tint));
    }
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
    Some((entry, None))
}

/// The outline of the place a drag would land, sliding from cell to cell.
fn landing_outline(rect: Rect, scale: f32) -> AnyElement {
    div()
        .absolute()
        .left(px(logical_px(rect.x) * scale))
        .top(px(logical_px(rect.y) * scale))
        .w(px(logical_px(rect.w) * scale))
        .h(px(logical_px(rect.h) * scale))
        .rounded(px(10.0 * scale.max(0.5)))
        .border_2()
        .border_color(theme::accent())
        .bg(theme::accent_tint())
        .into_any_element()
}

/// Atmospheric canvas background matching the user's chosen [`StageBackdrop`].
fn stage_backdrop_layers(backdrop: StageBackdrop, cx: &gpui::App) -> Vec<AnyElement> {
    let t = cx.theme();
    match backdrop {
        StageBackdrop::Studio => Vec::new(),
        StageBackdrop::Light => vec![
            div()
                .absolute()
                .inset_0()
                .bg(gpui::white().opacity(0.92))
                .child(div().absolute().inset_0().bg(t.info.opacity(0.06)))
                .into_any_element(),
        ],
        StageBackdrop::Wallpaper => vec![
            div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .bg(t.secondary)
                .child(
                    div()
                        .absolute()
                        .left(px(-80.0))
                        .top(px(-90.0))
                        .w(px(520.0))
                        .h(px(420.0))
                        .rounded_full()
                        .bg(t.primary.opacity(0.32)),
                )
                .child(
                    div()
                        .absolute()
                        .right(px(-60.0))
                        .bottom(px(-80.0))
                        .w(px(540.0))
                        .h(px(440.0))
                        .rounded_full()
                        .bg(t.info.opacity(0.28)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(220.0))
                        .bottom(px(20.0))
                        .w(px(380.0))
                        .h(px(300.0))
                        .rounded_full()
                        .bg(t.success.opacity(0.22)),
                )
                .into_any_element(),
        ],
    }
}

/// The workspace column: the docked page strip at the top, and the centered,
/// scrollable studio canvas below it with a floating bottom notice bar.
pub(super) fn stage(
    view: &SwitcherDesignerView,
    window: &Window,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let shown = view.preview_layout();
    let fit = overlay_fit(&view.page_geometry(&shown, RowFilter::Enabled), cx);
    let card_stage = match view.stage_mode {
        StageMode::Edit => build_stage_card(view, &shown, window, cx),
        StageMode::Preview => build_preview_card(view, &shown, window, cx),
    };
    let banner = match view.stage_mode {
        StageMode::Preview => Some(preview_banner(pal, cx)),
        StageMode::Edit => stage_banner(view.notice.as_ref(), fit.capped, pal, cx),
    };

    v_flex()
        .debug_selector(|| "designer-workspace".into())
        .flex_1()
        .min_w_0()
        .min_h_0()
        .bg(pal.muted)
        .child(super::pages::page_strip(view, cx))
        .child(
            div()
                .relative()
                .flex_1()
                .w_full()
                .min_h_0()
                .children(stage_backdrop_layers(view.stage_backdrop, cx))
                .child(
                    div()
                        .id("designer-stage-scroll")
                        .size_full()
                        .overflow_scrollbar()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if this.stage_mode == StageMode::Edit
                                    && this.model.selection() != Selection::None
                                {
                                    this.select(Selection::None, cx);
                                }
                            }),
                        )
                        .child(
                            v_flex()
                                .id("designer-stage-backdrop")
                                .relative()
                                .min_w_full()
                                .min_h_full()
                                .p(px(MARGIN))
                                .items_center()
                                .justify_center()
                                .child(
                                    // Behind `card_stage` so `.occlude()` on the card blocks this
                                    // hitbox; `ContextMenu` inserts its hitbox after its children,
                                    // so placing `.context_menu` on the parent would sit in front.
                                    div()
                                        .id("designer-backdrop-hit")
                                        .absolute()
                                        .inset_0()
                                        .context_menu({
                                            let weak = cx.entity().downgrade();
                                            move |menu, _, cx| {
                                                add_row_items(menu, &weak, &missing_rows(&weak, cx))
                                            }
                                        }),
                                )
                                .child(div().occlude().child(card_stage)),
                        ),
                )
                .children(banner),
        )
}

/// Pure live overlay preview: only enabled rows and filled tiles (zero editing
/// handles or grid guides), with live pointer hover feedback on tiles and tabs.
fn build_preview_card(
    view: &SwitcherDesignerView,
    layout: &SwitcherLayout,
    window: &Window,
    cx: &mut Context<SwitcherDesignerView>,
) -> AnyElement {
    let appearance = view.preview_appearance();
    // When a per-app row (or a tile inside one) is selected, preview the card
    // as if that app were frontmost so the user can test their per-app row live.
    // The override is only decided here; the sources are cloned solely when it
    // applies, instead of on every render.
    let frontmost_override = if let Selection::Row(row_id) | Selection::Tile(row_id, _) =
        view.model.selection()
        && let Some(first_app) = layout
            .rows
            .iter()
            .find(|r| r.id == row_id)
            .and_then(|r| r.when.first())
    {
        Some(first_app.clone())
    } else if view
        .sources
        .frontmost
        .as_ref()
        .is_none_or(|front| !layout.rows.iter().any(|r| r.when.contains(front)))
        && let Some(first_app) = layout.rows.iter().find_map(|r| r.when.first())
    {
        Some(first_app.clone())
    } else {
        None
    };
    let overridden;
    let preview_sources: &SwitcherSources = match frontmost_override {
        Some(front) => {
            let mut sources = view.sources.clone();
            sources.frontmost = Some(front);
            overridden = sources;
            &overridden
        }
        None => &view.sources,
    };
    let effective_layout = layout.for_overlay(preview_sources);
    let geometry = view.page_geometry(&effective_layout, RowFilter::Enabled);
    let mut overlay = layout.view_page(
        preview_sources,
        view.model.page_names(),
        u8::try_from(view.model.current_page()).unwrap_or_default(),
    );
    overlay.expand_to(CardSize {
        w: geometry.w,
        h: geometry.h,
    });
    overlay.appearance = appearance.clone();
    overlay.cursor = view.preview_hover;
    overlay.tab_cursor = view.preview_tab_hover;

    let viewport = window.viewport_size();
    let avail_w = (f32::from(viewport.width) - view.sidebar_w - 2.0 * MARGIN).max(160.0);
    let avail_h =
        (f32::from(viewport.height) - TOOLBAR_H - super::pages::STRIP_H - 2.0 * MARGIN).max(160.0);
    let scale = (avail_w / logical_px(overlay.w.max(1)))
        .min(avail_h / logical_px(overlay.h.max(1)))
        .min(1.0);
    let at = |v: u32| logical_px(v) * scale;

    let card = canvas_card(
        &overlay,
        scale,
        &row_title,
        &super::widget_title,
        &super::widget_note,
        &super::page_title,
    );
    let p = openlogi_ui::switcher_palette::Palette::of(&appearance);
    let card_radius = 20.0 * scale * p.radius_scale;
    let hits = preview_hover_targets(&overlay, scale, cx);

    let mut stage = div()
        .debug_selector(|| "designer-preview-card".into())
        .relative()
        .flex_none()
        .w(px(at(overlay.w)))
        .h(px(at(overlay.h)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    if appearance.material != Material::Solid && view.stage_backdrop == StageBackdrop::Studio {
        stage = stage.child(translucency_backdrop(
            at(overlay.w),
            at(overlay.h),
            card_radius,
            cx,
        ));
    }
    stage.child(card).children(hits).into_any_element()
}

/// Interactive hover/click hit targets over tiles and page tabs in Preview mode.
fn preview_hover_targets(
    overlay: &openlogi_core::switcher_layout::CanvasView,
    scale: f32,
    cx: &mut Context<SwitcherDesignerView>,
) -> Vec<AnyElement> {
    let at = |v: u32| px(logical_px(v) * scale);
    let mut out = Vec::new();
    for (index, rect) in overlay.tabs.iter().enumerate() {
        let Ok(page) = u8::try_from(index) else {
            continue;
        };
        out.push(
            div()
                .id(("preview-tab", index))
                .absolute()
                .left(at(rect.x))
                .top(at(rect.y))
                .w(at(rect.w))
                .h(at(rect.h))
                .cursor_pointer()
                .on_hover(cx.listener(move |this, hovered, _, cx| {
                    let next = match (*hovered, this.preview_tab_hover) {
                        (true, _) => Some(page),
                        (false, Some(tab)) if tab == page => None,
                        (false, other) => other,
                    };
                    if next != this.preview_tab_hover {
                        this.preview_tab_hover = next;
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.preview_hover = None;
                        this.show_page(index, cx);
                        cx.stop_propagation();
                    }),
                )
                .into_any_element(),
        );
    }
    for row in &overlay.rows {
        for (index, tile) in row.tiles.iter().enumerate() {
            if !tile.entry.is_selectable() {
                continue;
            }
            let Ok(slot) = u16::try_from(index) else {
                continue;
            };
            let key = (row.id, slot);
            out.push(
                div()
                    .id(("preview-tile", u32::from(row.id) << 16 | u32::from(slot)))
                    .absolute()
                    .left(at(tile.rect.x))
                    .top(at(tile.rect.y))
                    .w(at(tile.rect.w))
                    .h(at(tile.rect.h))
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, hovered, _, cx| {
                        let next = match (*hovered, this.preview_hover) {
                            (true, _) => Some(key),
                            (false, Some(cur)) if cur == key => None,
                            (false, other) => other,
                        };
                        if next != this.preview_hover {
                            this.preview_hover = next;
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
            );
        }
    }
    out
}

/// Floating bottom banner shown in Live Preview mode with a 1-click return to Edit.
fn preview_banner(pal: theme::Palette, cx: &mut Context<SwitcherDesignerView>) -> AnyElement {
    div()
        .absolute()
        .bottom(px(14.0))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            h_flex()
                .px_3()
                .py_1p5()
                .gap_2p5()
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(pal.border)
                .bg(pal.panel)
                .shadow_md()
                .child(div().size(px(6.0)).rounded_full().bg(theme::accent()))
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_primary)
                        .child(tr!("switcher_designer.preview_hint").to_string()),
                )
                .child(
                    Button::new("preview-exit")
                        .xsmall()
                        .outline()
                        .label(tr!("switcher_designer.mode_edit"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_stage_mode(StageMode::Edit, cx);
                        })),
                ),
        )
        .into_any_element()
}

/// Build the animated [`openlogi_core::switcher_layout::CanvasView`] and the
/// app-id lookup map for automatic-row slot menus.
fn stage_overlay_view(
    view: &SwitcherDesignerView,
    layout: &SwitcherLayout,
    geometry: &Geometry,
    appearance: &openlogi_core::switcher_layout::Appearance,
    rects: &BTreeMap<(u16, usize), Rect>,
) -> (
    openlogi_core::switcher_layout::CanvasView,
    BTreeMap<(u16, usize), String>,
) {
    let held = view.held_tile(layout);
    let mut overlay = layout.view_for_designer_page(
        &view.sources,
        view.model.page_names(),
        u8::try_from(view.model.current_page()).unwrap_or_default(),
    );
    overlay.expand_to(CardSize {
        w: geometry.w,
        h: geometry.h,
    });
    overlay.appearance = appearance.clone();
    let mut apps: BTreeMap<(u16, usize), String> = BTreeMap::new();
    for row in &mut overlay.rows {
        for (index, tile) in row.tiles.iter_mut().enumerate() {
            let key = (row.id, index);
            if let Some(rect) = rects.get(&key) {
                tile.rect = *rect;
            }
            // The held tile floats above the window; its place shows as empty.
            if held == Some(key) {
                tile.entry = ViewEntry::EmptySlot;
                tile.tint = None;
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
        row.tiles.retain(|tile| tile.rect.w > 0);
    }
    (overlay, apps)
}

/// Row title rendered by the preview card, suffixed with any "only in" app filter.
fn context_row_title(
    view: &SwitcherDesignerView,
    layout: &SwitcherLayout,
    row: &ViewRow,
) -> SharedString {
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
}

/// The overlay preview card plus all interactive editing layers.
#[expect(
    clippy::ignored_unit_patterns,
    reason = "the stage canvas only records its bounds; its paint step has no work"
)]
fn build_stage_card(
    view: &SwitcherDesignerView,
    layout: &SwitcherLayout,
    window: &Window,
    cx: &mut Context<SwitcherDesignerView>,
) -> AnyElement {
    let appearance = view.preview_appearance();
    let geometry = view.page_geometry(layout, RowFilter::All);
    let now = Instant::now();
    let rects = drawn_by_position(view, layout, &geometry, now);
    let (overlay, apps) = stage_overlay_view(view, layout, &geometry, &appearance, &rects);
    if view.is_animating(now) {
        window.request_animation_frame();
    }
    let viewport = window.viewport_size();
    let avail_w = (f32::from(viewport.width) - view.sidebar_w - 2.0 * MARGIN).max(160.0);
    let avail_h =
        (f32::from(viewport.height) - TOOLBAR_H - super::pages::STRIP_H - 2.0 * MARGIN).max(160.0);
    let scale = (avail_w / logical_px(geometry.w))
        .min(avail_h / logical_px(geometry.h))
        .min(1.0);
    let at = |v: u32| logical_px(v) * scale;
    let dragging_any = view.gesture.is_some_and(|gesture| gesture.is_lifted());
    // Positions shift under a drag, so the selection is not drawn until it ends.
    let selection = if dragging_any {
        Selection::None
    } else {
        view.model.selection()
    };
    let layers = row_layers(
        layout,
        &geometry,
        selection,
        scale,
        &Placed {
            rects: &rects,
            apps: &apps,
            origin: &view.stage_origin,
            dragging_any,
        },
        cx,
    );

    let title_fn = |row: &ViewRow| context_row_title(view, layout, row);
    let card = canvas_card(
        &overlay,
        scale,
        &title_fn,
        &super::widget_title,
        &super::widget_note,
        &super::page_title,
    );
    let p = openlogi_ui::switcher_palette::Palette::of(&appearance);
    let card_radius = 20.0 * scale * p.radius_scale;
    view.stage_scale.set(scale);
    let origin = view.stage_origin.clone();
    let mut stage = div()
        .relative()
        .flex_none()
        .w(px(at(geometry.w)))
        .h(px(at(geometry.h)))
        // Only the rows' own menus open over the card.
        .block_mouse_except_scroll()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
    if appearance.material != Material::Solid && view.stage_backdrop == StageBackdrop::Studio {
        stage = stage.child(translucency_backdrop(
            at(geometry.w),
            at(geometry.h),
            card_radius,
            cx,
        ));
    }
    stage = stage.child(card);
    for hit in page_tab_hits(&geometry, scale, cx) {
        stage = stage.child(hit);
    }
    for layer in layers {
        stage = stage.child(layer);
    }
    if let Some(rect) = view.landing_rect(now) {
        stage = stage.child(landing_outline(rect, scale));
    }
    stage.into_any_element()
}

/// Subtle tonal backdrop behind a Translucent or Frosted card so material and
/// opacity changes read immediately on the stage.
fn translucency_backdrop(w: f32, h: f32, radius: f32, cx: &gpui::App) -> AnyElement {
    let t = cx.theme();
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .overflow_hidden()
        .bg(t.secondary)
        .child(
            div()
                .absolute()
                .left(px(w * 0.08))
                .top(px(h * 0.10))
                .w(px(w * 0.44))
                .h(px(h * 0.62))
                .rounded_full()
                .bg(t.primary.opacity(0.24)),
        )
        .child(
            div()
                .absolute()
                .right(px(w * 0.08))
                .bottom(px(h * 0.08))
                .w(px(w * 0.48))
                .h(px(h * 0.58))
                .rounded_full()
                .bg(t.info.opacity(0.22)),
        )
        .child(
            div()
                .absolute()
                .left(px(w * 0.35))
                .bottom(px(h * 0.16))
                .w(px(w * 0.32))
                .h(px(h * 0.40))
                .rounded_full()
                .bg(t.success.opacity(0.18)),
        )
        .into_any_element()
}

/// Transparent click targets over the card's own page tabs, so clicking a tab
/// inside the preview switches pages directly.
fn page_tab_hits(
    geometry: &Geometry,
    scale: f32,
    cx: &mut Context<SwitcherDesignerView>,
) -> Vec<AnyElement> {
    let at = |v: u32| px(logical_px(v) * scale);
    geometry
        .tabs
        .iter()
        .enumerate()
        .map(|(index, rect)| {
            div()
                .id(("stage-card-tab", index))
                .absolute()
                .left(at(rect.x))
                .top(at(rect.y))
                .w(at(rect.w))
                .h(at(rect.h))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.show_page(index, cx);
                        cx.stop_propagation();
                    }),
                )
                .into_any_element()
        })
        .collect()
}

/// Floating bottom notice pill (errors, undoable reset/template confirmations,
/// or screen-cap warning), positioned so showing/hiding it never jumps the card.
fn stage_banner(
    notice: Option<&Notice>,
    capped: bool,
    pal: theme::Palette,
    cx: &mut Context<SwitcherDesignerView>,
) -> Option<AnyElement> {
    let content: AnyElement = if let Some(notice) = notice {
        let is_error = notice.kind == NoticeKind::Error;
        h_flex()
            .px_3()
            .py_1p5()
            .gap_2()
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(if is_error {
                pal.text_danger.opacity(0.4)
            } else {
                pal.border
            })
            .bg(pal.panel)
            .shadow_md()
            .child(
                div()
                    .text_caption()
                    .text_color(if is_error {
                        pal.text_danger
                    } else {
                        pal.text_primary
                    })
                    .child(notice.text.clone()),
            )
            .when(notice.kind == NoticeKind::Undoable, |pill| {
                pill.child(
                    Button::new("stage-notice-undo")
                        .xsmall()
                        .outline()
                        .label(tr!("switcher_designer.undo"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.step_history(HistoryStep::Undo, cx);
                        })),
                )
            })
            .into_any_element()
    } else if capped {
        h_flex()
            .px_3()
            .py_1()
            .rounded_full()
            .border_1()
            .border_color(pal.text_danger.opacity(0.4))
            .bg(pal.panel)
            .shadow_sm()
            .text_caption()
            .text_color(pal.text_danger)
            .child(tr!("switcher_designer.too_big").to_string())
            .into_any_element()
    } else {
        return None;
    };

    Some(
        div()
            .absolute()
            .bottom(px(14.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(content)
            .into_any_element(),
    )
}

/// Quiet cell guides for a list row: drawn for free cells once the list has
/// tiles (or while dragging), avoiding double-bordered clutter on empty lists.
fn guide_layers(
    layout: &SwitcherLayout,
    row: &Row,
    body: Rect,
    scale: f32,
    dragging_any: bool,
) -> Vec<AnyElement> {
    let at = |v: u32| logical_px(v) * scale;
    let step = layout.cell.px() + layout.cell.gap();
    let mut out: Vec<AnyElement> = Vec::new();
    if row.kind != RowKind::List || (row.tiles.is_empty() && !dragging_any) {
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
                    .rounded(px(8.0 * scale.max(0.5)))
                    .border_1()
                    .border_dashed()
                    .border_color(if dragging_any {
                        theme::accent().opacity(0.30)
                    } else {
                        gpui::white().opacity(0.035)
                    })
                    .into_any_element(),
            );
        }
    }
    out
}

/// An empty list row's single clean dashed drop zone.
fn list_layers(
    row: &Row,
    body: Rect,
    scale: f32,
    dragging_any: bool,
    cx: &mut Context<SwitcherDesignerView>,
) -> Vec<AnyElement> {
    let pal = theme::palette(cx);
    let at = |v: u32| logical_px(v) * scale;
    let mut out: Vec<AnyElement> = Vec::new();
    if row.kind != RowKind::List || !row.tiles.is_empty() || dragging_any {
        return out;
    }
    out.push(
        h_flex()
            .absolute()
            .left(px(at(body.x)))
            .top(px(at(body.y)))
            .w(px(at(body.w)))
            .h(px(at(body.h)))
            .gap_1p5()
            .justify_center()
            .items_center()
            .border_1()
            .border_dashed()
            .border_color(pal.border)
            .bg(pal.control.opacity(0.18))
            .rounded(px(10.0 * scale.max(0.5)))
            .text_caption()
            .text_color(pal.text_muted)
            .child(lucide(PLUS_ICON).size(px(12.0)))
            .child(tr!("switcher_designer.drop_here").to_string())
            .into_any_element(),
    );
    out
}

/// A row's title band overlay: selects the row on click, opens its menu on
/// right-click, and carries compact icon buttons (eye toggle + `⋯` actions)
/// sized to stay cleanly inside the title band.
fn title_layers(
    row: &Row,
    menu_info: BodyMenu,
    title: Option<Rect>,
    weak: &WeakEntity<SwitcherDesignerView>,
    scale: f32,
    cx: &mut Context<SwitcherDesignerView>,
) -> Vec<AnyElement> {
    let row_id = row.id;
    let row_index = menu_info.index;
    let at = |v: u32| logical_px(v) * scale;
    let mut out: Vec<AnyElement> = Vec::new();
    let Some(title) = title else {
        return out;
    };
    let enabled = row.enabled;
    let pal = theme::palette(cx);
    let toggle_tip = SharedString::from(if enabled {
        tr!("switcher_designer.hide_row").to_string()
    } else {
        tr!("switcher_designer.show_row").to_string()
    });
    let more_tip = SharedString::from(tr!("switcher_designer.row_actions").to_string());
    let clicked = Rc::new(Cell::new(0_u8));
    let band_h = at(title.h).max(16.0);
    let btn_sz = (band_h - 1.0).clamp(15.0, 20.0);
    let icon_sz = (btn_sz - 5.0).clamp(10.0, 13.0);

    out.push(
        h_flex()
            .id(gpui::ElementId::Name(format!("row-title-{row_id}").into()))
            .when(row_index == 0, |el| {
                el.debug_selector(|| "first-row-title".into())
            })
            .absolute()
            .left(px(at(title.x)))
            .top(px(at(title.y)))
            .w(px(at(title.w)))
            .h(px(band_h))
            .items_center()
            .gap_1()
            .text_color(pal.text_muted)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.select(Selection::Row(row_id), cx);
                    cx.stop_propagation();
                }),
            )
            .context_menu(row_body_menu(weak.clone(), menu_info, Rc::clone(&clicked)))
            .child(div().flex_1())
            .when(row.locked, |this| {
                this.child(
                    div()
                        .size(px(btn_sz))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(pal.text_muted)
                        .child(lucide(LOCK_ICON).size(px(icon_sz))),
                )
            })
            .child(
                div()
                    .id(gpui::ElementId::Name(format!("row-toggle-{row_id}").into()))
                    .when(row_index == 0, |el| {
                        el.debug_selector(|| "first-row-toggle".into())
                    })
                    .size(px(btn_sz))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(if enabled {
                        pal.text_muted
                    } else {
                        theme::accent()
                    })
                    .hover(|s| s.bg(pal.control_hover).text_color(pal.text_primary))
                    .tooltip(move |window, cx| Tooltip::new(toggle_tip.clone()).build(window, cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = if enabled {
                            Visibility::Hidden
                        } else {
                            Visibility::Shown
                        };
                        let _ = this.edit(cx, |layout| layout.set_row_enabled(row_id, next));
                    }))
                    .child(lucide(if enabled { EYE_ICON } else { EYE_OFF_ICON }).size(px(icon_sz))),
            )
            .child(
                Button::new(gpui::ElementId::Name(format!("row-more-{row_id}").into()))
                    .xsmall()
                    .ghost()
                    .w(px(btn_sz))
                    .h(px(btn_sz))
                    .p_0()
                    .icon(lucide(MORE_ICON).size(px(icon_sz)))
                    .accessibility_label(more_tip.clone())
                    .tooltip(more_tip)
                    .dropdown_menu_with_anchor(
                        Anchor::TopRight,
                        row_body_menu(weak.clone(), menu_info, clicked),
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
    dragging_any: bool,
}

/// Everything the editing layer draws, row by row: selection outline, guides,
/// drop targets, row controls, tile hit areas and height handles.
fn row_layers(
    layout: &SwitcherLayout,
    geometry: &Geometry,
    selection: Selection,
    scale: f32,
    placed: &Placed<'_>,
    cx: &mut Context<SwitcherDesignerView>,
) -> Vec<AnyElement> {
    let Placed {
        rects,
        apps,
        origin: stage_origin,
        dragging_any,
    } = *placed;
    let pal = theme::palette(cx);
    let weak = cx.entity().downgrade();
    let step = layout.cell.px() + layout.cell.gap();
    let px_per_cell = scale * logical_px(step);
    let row_count = layout.rows.len();
    let mut layers: Vec<AnyElement> = Vec::new();
    for (row_index, (row, rows)) in layout.rows.iter().zip(geometry.rows.iter()).enumerate() {
        let row_id = row.id;
        let body = rows.body;
        if selection == Selection::Row(row_id) {
            layers.push(selected_row_outline(rows.title, body, scale));
        }
        layers.extend(guide_layers(layout, row, body, scale, dragging_any));
        layers.extend(list_layers(row, body, scale, dragging_any, cx));
        if row.locked {
            layers.push(locked_border(
                rows.title,
                body,
                scale,
                pal.text_muted.opacity(0.65),
            ));
        }
        layers.push(body_hit(
            row,
            row_index,
            row_count,
            body,
            layout,
            scale,
            stage_origin,
            &weak,
            cx,
        ));
        // A hidden row is one target: a right-click anywhere on it is the row's menu.
        let shown_tiles = if row.enabled { rows.tiles.len() } else { 0 };
        for (index, geometry_rect) in rows.tiles.iter().take(shown_tiles).enumerate() {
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
        if !row.enabled {
            layers.push(hidden_row_veil(row_id, body, scale, pal, cx));
        }
        layers.extend(title_layers(
            row,
            BodyMenu::of(row, row_index, row_count, layout.columns),
            rows.title,
            &weak,
            scale,
            cx,
        ));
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

/// Crisp accent frame around the selected row so selection is unmistakable.
fn selected_row_outline(title: Option<Rect>, body: Rect, scale: f32) -> AnyElement {
    let at = |v: u32| logical_px(v) * scale;
    let pad = 4.0;
    let top = title.map_or(body.y, |title| title.y);
    div()
        .absolute()
        .left(px(at(body.x) - pad))
        .top(px(at(top) - pad))
        .w(px(at(body.w) + 2.0 * pad))
        .h(px(at(body.y + body.h - top) + 2.0 * pad))
        .rounded(px(12.0 * scale.max(0.5)))
        .border_2()
        .border_color(theme::accent())
        .bg(theme::accent_tint())
        .into_any_element()
}

/// Clean frosted scrim on a hidden row with a 1-click "Show row" pill so the
/// badge never visually clashes with dimmed tiles behind it.
fn hidden_row_veil(
    row_id: u16,
    body: Rect,
    scale: f32,
    pal: theme::Palette,
    cx: &mut Context<SwitcherDesignerView>,
) -> AnyElement {
    let at = |v: u32| logical_px(v) * scale;
    h_flex()
        .absolute()
        .left(px(at(body.x)))
        .top(px(at(body.y)))
        .w(px(at(body.w)))
        .h(px(at(body.h)))
        .justify_center()
        .items_center()
        .bg(pal.panel.opacity(0.88))
        .border_1()
        .border_dashed()
        .border_color(pal.border)
        .rounded(px(10.0 * scale.max(0.5)))
        .child(
            h_flex()
                .px_3()
                .py_1()
                .gap_2()
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(pal.border)
                .bg(pal.page)
                .shadow_sm()
                .child(
                    lucide(EYE_OFF_ICON)
                        .size(px(12.0))
                        .text_color(pal.text_muted),
                )
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("switcher_designer.hidden").to_string()),
                )
                .child(
                    Button::new(gpui::ElementId::Name(format!("row-unhide-{row_id}").into()))
                        .xsmall()
                        .outline()
                        .label(tr!("switcher_designer.show_row"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.edit(cx, |layout| {
                                layout.set_row_enabled(row_id, Visibility::Shown)
                            });
                        })),
                )
                .child(
                    Button::new(gpui::ElementId::Name(format!("row-remove-{row_id}").into()))
                        .xsmall()
                        .outline()
                        .label(tr!("switcher_designer.delete_row"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.delete_row(row_id, cx);
                        })),
                ),
        )
        .into_any_element()
}

/// The hit area of an item an automatic row shows, which has no tile of its own.
fn slot_hit(
    rect: Rect,
    scale: f32,
    row_id: u16,
    index: usize,
    app: Option<String>,
    weak: WeakEntity<SwitcherDesignerView>,
    cx: &mut Context<SwitcherDesignerView>,
) -> AnyElement {
    let hit = div()
        .id(gpui::ElementId::Name(
            format!("slot-{row_id}-{index}").into(),
        ))
        .absolute()
        .left(px(logical_px(rect.x) * scale))
        .top(px(logical_px(rect.y) * scale))
        .w(px(logical_px(rect.w) * scale))
        .h(px(logical_px(rect.h) * scale))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.select(Selection::Row(row_id), cx);
                cx.stop_propagation();
            }),
        );
    match app {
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
        .separator()
        .item(
            PopupMenuItem::new(tr!("switcher_designer.hide_row").to_string())
                .icon(lucide(EYE_OFF_ICON))
                .on_click(edit_with(&weak, move |layout| {
                    layout.set_row_enabled(row_id, Visibility::Hidden)
                })),
        )
        .item(delete_row_item(&weak, row_id))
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
) -> AnyElement {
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
                    .left(px(at(body.w) / 2.0 - 14.0))
                    .top(px(2.0))
                    .w(px(28.0))
                    .h(px(4.0))
                    .rounded_full()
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
) -> Vec<AnyElement> {
    let (row_id, index, scale) = (hit.row_id, hit.index, hit.scale);
    let width = logical_px(hit.rect.w) * scale;
    let height = logical_px(hit.rect.h) * scale;
    let accent = theme::accent();
    let start_px = (hit.max.0, hit.max.1);
    let px_per_cell = hit.px_per_cell;
    let handle = div()
        .absolute()
        .left(px(width - 7.0))
        .top(px(height - 7.0))
        .w(px(14.0))
        .h(px(14.0))
        .rounded_full()
        .border_2()
        .border_color(accent)
        .bg(cx.theme().background)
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
        .px_1p5()
        .py_0p5()
        .rounded(px(4.0))
        .bg(accent)
        .text_size(px(11.0))
        .text_color(cx.theme().primary_foreground)
        .child(format!("{}×{}", base.0, base.1));
    vec![handle.into_any_element(), label.into_any_element()]
}

/// The hit area of one of a row's own tiles: select on click, drag to
/// move, corner handle to resize when selected, and context menu.
fn tile_hit(
    hit: &TileHit<'_>,
    weak: &WeakEntity<SwitcherDesignerView>,
    cx: &mut Context<SwitcherDesignerView>,
) -> AnyElement {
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
                this.cursor_grab()
            }
        })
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
                this.begin_gesture(
                    Gesture::Move {
                        from_row: row_id,
                        index,
                        size: base,
                        origin,
                        start: (f32::from(event.position.x), f32::from(event.position.y)),
                        pointer: (f32::from(event.position.x), f32::from(event.position.y)),
                        target: None,
                        lifted_at: None,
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
                    .checked(size == (cols, rows))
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
        let weak_dup = weak.clone();
        menu =
            menu.separator()
                .item(
                    PopupMenuItem::new(tr!("switcher_designer.duplicate_tile").to_string())
                        .on_click(move |_, _, cx| {
                            let _ = weak_dup.update(cx, |this, cx| {
                                this.duplicate_tile(row_id, index, cx);
                            });
                        }),
                )
                .item(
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
        menu.separator().item(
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
fn lock_badge() -> AnyElement {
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
        .child(lucide(LOCK_ICON).size(px(11.0)))
        .into_any_element()
}

/// The dashed outline of a locked row, around its title band and body.
fn locked_border(title: Option<Rect>, body: Rect, scale: f32, color: gpui::Hsla) -> AnyElement {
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
/// opens the unified row menu, even when titles are hidden.
#[expect(
    clippy::too_many_arguments,
    reason = "row geometry, ordering, and callbacks are passed directly from row_layers"
)]
fn body_hit(
    row: &Row,
    row_index: usize,
    row_count: usize,
    body: Rect,
    layout: &SwitcherLayout,
    scale: f32,
    stage_origin: &Rc<Cell<(f32, f32)>>,
    weak: &WeakEntity<SwitcherDesignerView>,
    cx: &mut Context<SwitcherDesignerView>,
) -> AnyElement {
    let at = |v: u32| logical_px(v) * scale;
    let row_id = row.id;
    let clicked = Rc::new(Cell::new(0_u8));
    let (origin, line_h) = (
        stage_origin.clone(),
        logical_px(layout.cell.px() + layout.cell.gap()),
    );
    let (body_top, last_line) = (logical_px(body.y), row.height.saturating_sub(1));
    let track = Rc::clone(&clicked);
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
                    .left(px(at(body.w) / 2.0 - 14.0))
                    .top(px(at(body.h) - 2.0))
                    .w(px(28.0))
                    .h(px(4.0))
                    .rounded_full()
                    .bg(theme::accent())
                    .opacity(0.0)
                    .group_hover(group, |grip| grip.opacity(0.8)),
            )
        })
        .on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, _, _| {
            let y = (f32::from(event.position.y) - origin.get().1) / scale - body_top;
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
            cx.listener(move |this, _, _, cx| {
                this.select(Selection::Row(row_id), cx);
                cx.stop_propagation();
            }),
        )
        .context_menu(row_body_menu(
            weak.clone(),
            BodyMenu::of(row, row_index, row_count, layout.columns),
            clicked,
        ))
        .into_any_element()
}

/// What the unified row menu needs to know about its row.
#[derive(Clone, Copy)]
struct BodyMenu {
    id: u16,
    index: usize,
    row_count: usize,
    next: Visibility,
    locked: bool,
    list: bool,
    height: u8,
    columns: u8,
    bottom_empty: bool,
}

impl BodyMenu {
    fn of(row: &Row, index: usize, row_count: usize, columns: u8) -> Self {
        let bottom = row.height.saturating_sub(1);
        Self {
            id: row.id,
            index,
            row_count,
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

/// The menu item that removes a row of any kind. Undo brings it back.
fn delete_row_item(weak: &WeakEntity<SwitcherDesignerView>, id: u16) -> PopupMenuItem {
    let weak = weak.clone();
    PopupMenuItem::new(tr!("switcher_designer.delete_row").to_string()).on_click(move |_, _, cx| {
        let _ = weak.update(cx, |this, cx| this.delete_row(id, cx));
    })
}

/// The automatic rows the shown page does not have.
fn missing_rows(weak: &WeakEntity<SwitcherDesignerView>, cx: &gpui::App) -> Vec<RowKind> {
    weak.upgrade()
        .map(|view| view.read(cx).missing_rows())
        .unwrap_or_default()
}

/// A menu item for every row that can be added: a list, and each automatic row
/// the layout does not have.
pub(super) fn add_row_items(
    mut menu: PopupMenu,
    weak: &WeakEntity<SwitcherDesignerView>,
    missing: &[RowKind],
) -> PopupMenu {
    for kind in std::iter::once(RowKind::List).chain(missing.iter().copied()) {
        let weak = weak.clone();
        menu = menu.item(
            PopupMenuItem::new(
                tr!("switcher_designer.add_row_kind", row => super::row_kind_name(kind)),
            )
            .icon(lucide(PLUS_ICON))
            .on_click(move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| this.add_row_of(kind, cx));
            }),
        );
    }
    menu
}

fn line_menu_items(
    menu: PopupMenu,
    weak: &WeakEntity<SwitcherDesignerView>,
    row: BodyMenu,
    clicked: &Rc<Cell<u8>>,
) -> PopupMenu {
    let id = row.id;
    let can_add = row.list && row.height < MAX_ROW_HEIGHT;
    let item = |key: &'static str, enabled: bool| {
        PopupMenuItem::new(tr!(key).to_string()).disabled(!enabled)
    };
    let (above, below) = (Rc::clone(clicked), Rc::clone(clicked));
    let height = row.height;
    menu.item(
        item("switcher_designer.add_line", can_add)
            .icon(lucide(PLUS_ICON))
            .on_click(edit_with(weak, move |layout| {
                layout.insert_line(id, height)
            })),
    )
    .item(
        item(
            "switcher_designer.remove_line",
            row.list && row.height > 1 && row.bottom_empty,
        )
        .icon(lucide(MINUS_ICON))
        .on_click(edit_with(weak, move |layout| {
            layout.remove_line(id, height.saturating_sub(1))
        })),
    )
    .item(
        item("switcher_designer.insert_line_above", can_add)
            .on_click(edit_with(weak, move |layout| {
                layout.insert_line(id, above.get())
            })),
    )
    .item(
        item("switcher_designer.insert_line_below", can_add)
            .on_click(edit_with(weak, move |layout| {
                layout.insert_line(id, below.get().saturating_add(1))
            })),
    )
}

/// The unified menu of a row (opened from the title `⋯` button, title
/// right-click, or body right-click): lines, order, columns, lock, visibility,
/// and delete.
fn row_body_menu(
    weak: WeakEntity<SwitcherDesignerView>,
    row: BodyMenu,
    clicked: Rc<Cell<u8>>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |menu, _window, cx| {
        let id = row.id;
        let item = |key: &'static str, enabled: bool| {
            PopupMenuItem::new(tr!(key).to_string()).disabled(!enabled)
        };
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
        let index = row.index;
        line_menu_items(menu, &weak, row, &clicked)
            .separator()
            .item(
                PopupMenuItem::new(tr!("common.up").to_string())
                    .disabled(index == 0)
                    .on_click(edit_with(&weak, move |layout| {
                        layout.move_row(id, index.saturating_sub(1))
                    })),
            )
            .item(
                PopupMenuItem::new(tr!("common.down").to_string())
                    .disabled(index + 1 >= row.row_count)
                    .on_click(edit_with(&weak, move |layout| {
                        layout.move_row(id, index + 1)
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
                item(hide_key, true)
                    .icon(lucide(if next == Visibility::Hidden {
                        EYE_OFF_ICON
                    } else {
                        EYE_ICON
                    }))
                    .on_click(edit_with(&weak, move |layout| {
                        layout.set_row_enabled(id, next)
                    })),
            )
            .item(delete_row_item(&weak, id))
            .separator()
            .map(|menu| add_row_items(menu, &weak, &missing_rows(&weak, cx)))
    }
}
