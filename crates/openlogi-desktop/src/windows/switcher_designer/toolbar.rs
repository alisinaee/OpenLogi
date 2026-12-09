//! The designer's toolbar. Left: templates, profiles, the overlay's width,
//! contextual height stepper when a row is selected, Add row, and a View
//! popover. Right: the size readout, save status, undo, redo and reset.

use crate::ui::theme::PressableStyle as _;
use std::sync::Arc;

use gpui::{
    Anchor, App, Context, ElementId, FontFeatures, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _,
    button::{Button, ButtonGroup, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    popover::Popover,
    v_flex,
};
use openlogi_core::switcher_layout::{
    CellSize, MAX_COLUMNS, MAX_ROW_HEIGHT, MIN_COLUMNS, Presentation, RowFilter, RowKind,
    SwitcherLayout, Template, Visibility, logical_px,
};

use super::model::Selection;
use super::stage::{MINUS_ICON, PLUS_ICON, lucide, overlay_fit, usable};
use super::{HistoryStep, SidebarTab, SwitcherDesignerView};
use crate::ui::components::{Toggle, control_button};
use crate::ui::theme::{self, SelectableStyle as _, Typography as _};

/// Window width under which the toolbar drops button words for icons, in px.
const NARROW_W: f32 = 1180.0;
/// Window width under which the size readout drops the `% of screen` suffix.
const COMPACT_CHIP_W: f32 = 1260.0;

const UNDO_ICON: &str = "action-icons/undo-2.svg";
const REDO_ICON: &str = "action-icons/redo-2.svg";
const RESET_ICON: &str = "action-icons/rotate-ccw.svg";
const TEMPLATES_ICON: &str = "action-icons/layout-template.svg";
const VIEW_ICON: &str = "action-icons/sliders-horizontal.svg";

/// The toolbar element.
pub(super) fn toolbar(
    view: &SwitcherDesignerView,
    window: &Window,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let win_w = f32::from(window.viewport_size().width);
    let narrow = win_w < NARROW_W;
    let compact_chip = win_w < COMPACT_CHIP_W;
    let mut layout = view.draft().clone();
    layout.density = view.appearance().density;
    let geometry = view.page_geometry(&layout, RowFilter::Enabled);
    let fit = overlay_fit(&geometry, cx);
    let chip = size_chip(geometry.w, geometry.h, compact_chip, cx);
    h_flex()
        .debug_selector(|| "designer-toolbar".into())
        .w_full()
        .h(px(52.0))
        .flex_none()
        .px_3()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(templates_menu(narrow, cx))
                .child(super::profiles::profiles_menu(narrow, cx))
                .child(separator(pal.border))
                .child(width_stepper(&layout, narrow, cx))
                .children(height_stepper(view, &layout, narrow, cx))
                .child(add_row_button(view, narrow, cx))
                .child(separator(pal.border))
                .child(view_menu(view, &layout, geometry.w, geometry.h, narrow, cx)),
        )
        .child(
            h_flex()
                .flex_none()
                .gap_2p5()
                .items_center()
                .child(
                    div()
                        .id("designer-size-chip")
                        .px_2()
                        .py_0p5()
                        .rounded(pal.control_radius)
                        .cursor_pointer()
                        .pressable_fill(false, pal)
                        .text_caption()
                        .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                        .text_color(if fit.capped {
                            pal.text_danger
                        } else {
                            pal.text_muted
                        })
                        .whitespace_nowrap()
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tr!(
                                "switcher_designer.size_tooltip"
                            ))
                            .build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select(Selection::None, cx);
                            this.tab = SidebarTab::Inspector;
                            cx.notify();
                        }))
                        .child(chip),
                )
                .child(status_pill(view.live, cx))
                .child(separator(pal.border))
                .child(history_controls(view, cx)),
        )
}

/// A 1 px vertical rule between control groups.
fn separator(color: Hsla) -> impl IntoElement {
    div().flex_none().w(px(1.0)).h(px(18.0)).bg(color)
}

/// An icon-only button at the house height, with its tooltip as its name too.
fn icon_button(id: impl Into<ElementId>, icon: &'static str, tip: &SharedString) -> Button {
    control_button(id)
        .w(px(theme::CONTROL_H))
        .icon(lucide(icon))
        .accessibility_label(tip.clone())
        .tooltip(tip.clone())
}

/// A compact stepper frame: minus icon button, non-interactive tabular readout,
/// and plus icon button inside one shared bordered container.
fn stepper_frame(
    pal: theme::Palette,
    down: Button,
    value: SharedString,
    value_min_w: f32,
    up: Button,
) -> impl IntoElement {
    h_flex()
        .flex_none()
        .h(px(theme::CONTROL_H))
        .items_center()
        .rounded(pal.control_radius)
        .border_1()
        .border_color(pal.border)
        .bg(pal.page)
        .child(down.ghost().h(px(theme::CONTROL_H - 2.0)).w(px(26.0)))
        .child(
            div()
                .min_w(px(value_min_w))
                .px_1p5()
                .flex()
                .items_center()
                .justify_center()
                .text_caption()
                .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                .text_color(pal.text_primary)
                .whitespace_nowrap()
                .child(value),
        )
        .child(up.ghost().h(px(theme::CONTROL_H - 2.0)).w(px(26.0)))
}

/// The width stepper: fewer columns, the count, more columns.
fn width_stepper(
    layout: &SwitcherLayout,
    narrow: bool,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let columns = layout.columns;
    let narrower = SharedString::from(tr!("switcher_designer.narrower").to_string());
    let wider = SharedString::from(tr!("switcher_designer.wider").to_string());
    let down = icon_button("columns-down", MINUS_ICON, &narrower)
        .disabled(columns <= MIN_COLUMNS)
        .on_click(cx.listener(move |this, _, _, cx| {
            let _ = this.edit(cx, |layout| layout.set_columns(columns.saturating_sub(1)));
        }));
    let up = icon_button("columns-up", PLUS_ICON, &wider)
        .disabled(columns >= MAX_COLUMNS)
        .on_click(cx.listener(move |this, _, _, cx| {
            let _ = this.edit(cx, |layout| layout.set_columns(columns.saturating_add(1)));
        }));
    h_flex()
        .flex_none()
        .gap_1p5()
        .items_center()
        .when(!narrow, |row| {
            row.child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("switcher_designer.width").to_string()),
            )
        })
        .child(stepper_frame(
            pal,
            down,
            SharedString::from(columns.to_string()),
            26.0,
            up,
        ))
}

/// The row-height stepper in the toolbar: edits the selected row's height, or
/// the primary list/enabled row on the page when nothing is selected so `Width`
/// and `Height` are always paired in the toolbar.
fn height_stepper(
    view: &SwitcherDesignerView,
    layout: &SwitcherLayout,
    narrow: bool,
    cx: &mut Context<SwitcherDesignerView>,
) -> Option<impl IntoElement> {
    let target = match view.model.selection() {
        Selection::Row(id) | Selection::Tile(id, _) => layout.rows.iter().find(|row| row.id == id),
        Selection::None => layout
            .rows
            .iter()
            .find(|row| row.enabled && row.kind == RowKind::List)
            .or_else(|| layout.rows.iter().find(|row| row.kind == RowKind::List))
            .or_else(|| layout.rows.iter().find(|row| row.enabled))
            .or_else(|| layout.rows.first()),
    }?;
    let pal = theme::palette(cx);
    let (row_id, height, min) = (target.id, target.height, target.min_height());
    let shorter = SharedString::from(tr!("switcher_designer.shorter").to_string());
    let taller = SharedString::from(tr!("switcher_designer.taller").to_string());
    let value: SharedString = if narrow {
        SharedString::from(height.to_string())
    } else {
        match height {
            1 => tr!("switcher_designer.row_line"),
            n => tr!("switcher_designer.row_lines", count => n),
        }
    };
    let min_w = if narrow { 24.0 } else { 44.0 };
    let down = icon_button("toolbar-row-height-down", MINUS_ICON, &shorter)
        .disabled(height <= min)
        .on_click(cx.listener(move |this, _, _, cx| {
            let _ = this.edit(cx, |layout| {
                layout.set_row_height(row_id, height.saturating_sub(1).max(1))
            });
        }));
    let up = icon_button("toolbar-row-height-up", PLUS_ICON, &taller)
        .disabled(height >= MAX_ROW_HEIGHT)
        .on_click(cx.listener(move |this, _, _, cx| {
            let _ = this.edit(cx, |layout| {
                layout.set_row_height(row_id, height.saturating_add(1))
            });
        }));
    Some(
        h_flex()
            .debug_selector(|| "toolbar-row-height".into())
            .flex_none()
            .gap_1p5()
            .items_center()
            .when(!narrow, |row| {
                row.child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("switcher_designer.height").to_string()),
                )
            })
            .child(stepper_frame(pal, down, value, min_w, up)),
    )
}

/// Offer every row that can be added: a list, or a missing automatic row.
fn add_row_button(
    view: &SwitcherDesignerView,
    narrow: bool,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let add = SharedString::from(tr!("switcher_designer.add_row").to_string());
    let button = control_button("row-add")
        .outline()
        .icon(lucide(PLUS_ICON))
        .tooltip(add.clone())
        .accessibility_label(add.clone())
        .map(|button| {
            if narrow {
                button.w(px(theme::CONTROL_H))
            } else {
                button.label(add)
            }
        });
    let weak = cx.entity().downgrade();
    let missing = view.missing_rows();
    button.dropdown_menu(move |menu, _, _| super::stage::add_row_items(menu, &weak, &missing))
}

/// The View popover: cell size, presentation mode, overlay width/height/zoom,
/// and label/title toggles.
fn view_menu(
    _view: &SwitcherDesignerView,
    layout: &SwitcherLayout,
    natural_w: u32,
    natural_h: u32,
    narrow: bool,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    let clipboard_row = layout
        .rows
        .iter()
        .find(|row| row.kind == RowKind::Clipboard)
        .map(|row| (row.id, row.clipboard_mode, row.clipboard_rows));
    let opts = ViewOptions {
        cell: layout.cell,
        labels: layout.labels,
        titles: layout.titles,
        presentation: layout.presentation,
        custom_w: layout.custom_width,
        custom_h: layout.custom_height,
        natural_w,
        natural_h,
        window_scale: layout.window_scale,
        clipboard_row,
    };
    let label = tr!("switcher_designer.view").to_string();
    let trigger = control_button("view-menu")
        .outline()
        .icon(lucide(VIEW_ICON))
        .accessibility_label(label.clone())
        .tooltip(label.clone());
    let trigger = if narrow {
        trigger.w(px(theme::CONTROL_H))
    } else {
        trigger.label(label)
    };
    Popover::new("designer-view")
        .anchor(Anchor::TopLeft)
        .trigger(trigger)
        .content(move |_state, _window, cx| view_menu_content(&weak, opts, cx))
}

#[derive(Clone, Copy)]
struct ViewOptions {
    cell: CellSize,
    labels: Visibility,
    titles: Visibility,
    presentation: Presentation,
    custom_w: Option<u32>,
    custom_h: Option<u32>,
    natural_w: u32,
    natural_h: u32,
    window_scale: u8,
    clipboard_row: Option<(
        u16,
        openlogi_core::switcher_layout::ClipboardSectionMode,
        u8,
    )>,
}

fn view_menu_content(
    weak: &gpui::WeakEntity<SwitcherDesignerView>,
    opts: ViewOptions,
    cx: &App,
) -> gpui::Div {
    let pal = theme::palette(cx);
    v_flex()
        .w(px(280.0))
        .gap_3()
        .child(
            v_flex()
                .gap_1p5()
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("switcher_designer.cell_size").to_string()),
                )
                .child(cell_size_group(weak, opts, cx)),
        )
        .child(
            v_flex()
                .gap_1p5()
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("switcher_designer.presentation").to_string()),
                )
                .child(presentation_group(weak, opts, cx)),
        )
        .child(div().w_full().h(px(1.0)).bg(pal.border))
        .child(view_size_section(weak, opts, pal))
        .child(div().w_full().h(px(1.0)).bg(pal.border))
        .child(view_visibility_toggle(
            weak,
            "view-labels",
            tr!("switcher_designer.labels").to_string(),
            opts.labels == Visibility::Shown,
            SwitcherLayout::set_labels,
        ))
        .child(view_visibility_toggle(
            weak,
            "view-titles",
            tr!("switcher_designer.titles").to_string(),
            opts.titles == Visibility::Shown,
            SwitcherLayout::set_titles,
        ))
        .when_some(opts.clipboard_row, |col, (row_id, clip_mode, clip_rows)| {
            clipboard_view_section(col, weak, pal, row_id, clip_mode, clip_rows, cx)
        })
        .child(overlay_builtin_pages_section(pal, cx))
}

/// Toggle switches for built-in Overlay pages (Clipboard & Workspaces), reading
/// and writing the exact same `AppState` settings as the Settings window.
fn overlay_builtin_pages_section(pal: theme::Palette, cx: &App) -> gpui::Div {
    let (clip_on, ws_on) = crate::state::AppState::try_read(cx).map_or((false, true), |s| {
        let clip = s.clipboard_settings();
        (
            clip.enabled && clip.switcher_page,
            s.workspace_settings().switcher_page,
        )
    });
    v_flex()
        .gap_2()
        .child(div().w_full().h(px(1.0)).bg(pal.border))
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child("Built-in Overlay Pages"),
        )
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(div().text_body().child("Clipboard page"))
                .child(
                    control_button("view-builtin-clip-page")
                        .when(clip_on, Button::primary)
                        .when(!clip_on, Button::outline)
                        .label(if clip_on { "On" } else { "Off" })
                        .on_click(|_, _, cx| {
                            crate::state::AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_clipboard_settings(|c| {
                                        let next = !(c.enabled && c.switcher_page);
                                        if next {
                                            c.enabled = true;
                                        }
                                        c.switcher_page = next;
                                    })
                                    .emit(cx);
                            });
                        }),
                ),
        )
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(div().text_body().child("Workspaces page"))
                .child(
                    control_button("view-builtin-ws-page")
                        .when(ws_on, Button::primary)
                        .when(!ws_on, Button::outline)
                        .label(if ws_on { "On" } else { "Off" })
                        .on_click(|_, _, cx| {
                            crate::state::AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.switcher_page = !ws.switcher_page;
                                    })
                                    .emit(cx);
                            });
                        }),
                ),
        )
}

/// The segmented cell-size picker at the top of the View menu.
fn cell_size_group(
    weak: &gpui::WeakEntity<SwitcherDesignerView>,
    opts: ViewOptions,
    cx: &App,
) -> ButtonGroup {
    let mut segments = ButtonGroup::new("cell-size").outline().w_full();
    for size in CellSize::ALL {
        let weak = weak.clone();
        segments = segments.child(
            control_button(ElementId::Name(format!("cell-{}", size.short()).into()))
                .flex_1()
                .label(size.short())
                .selected(opts.cell == size)
                .selected_segment(opts.cell == size, cx)
                .tooltip(format!("{} px", size.px()))
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let _ = this.edit(cx, |layout| layout.set_cell(size));
                    });
                }),
        );
    }
    segments
}

/// The Card / Full Screen presentation picker in the View menu.
fn presentation_group(
    weak: &gpui::WeakEntity<SwitcherDesignerView>,
    opts: ViewOptions,
    cx: &App,
) -> ButtonGroup {
    ButtonGroup::new("view-presentation")
        .outline()
        .w_full()
        .child(presentation_segment(
            weak,
            "view-pres-card",
            tr!("switcher_designer.presentation_card"),
            Presentation::Card,
            opts.presentation,
            cx,
        ))
        .child(presentation_segment(
            weak,
            "view-pres-fullscreen",
            tr!("switcher_designer.presentation_full_screen"),
            Presentation::FullScreen,
            opts.presentation,
            cx,
        ))
}

/// The clipboard section of the View menu, shown only for a row that has one.
fn clipboard_view_section(
    col: gpui::Div,
    weak: &gpui::WeakEntity<SwitcherDesignerView>,
    pal: theme::Palette,
    row_id: u16,
    clip_mode: openlogi_core::switcher_layout::ClipboardSectionMode,
    clip_rows: u8,
    cx: &App,
) -> gpui::Div {
    col.child(div().w_full().h(px(1.0)).bg(pal.border))
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("app_switcher.clipboard").to_string()),
        )
        .child(clipboard_mode_group(weak, row_id, clip_mode, cx))
        .child(clipboard_rows_stepper(weak, row_id, clip_rows, pal))
}

/// The List / Grid switch for a row's clipboard section.
fn clipboard_mode_group(
    weak: &gpui::WeakEntity<SwitcherDesignerView>,
    row_id: u16,
    clip_mode: openlogi_core::switcher_layout::ClipboardSectionMode,
    cx: &App,
) -> ButtonGroup {
    let weak_list = weak.clone();
    let weak_grid = weak.clone();
    ButtonGroup::new("view-clipboard-mode")
        .outline()
        .w_full()
        .child(
            control_button("view-clip-list")
                .flex_1()
                .label(tr!("switcher_designer.clipboard_list").to_string())
                .selected(clip_mode == openlogi_core::switcher_layout::ClipboardSectionMode::List)
                .selected_segment(
                    clip_mode == openlogi_core::switcher_layout::ClipboardSectionMode::List,
                    cx,
                )
                .on_click(move |_, _, cx| {
                    let _ = weak_list.update(cx, |this, cx| {
                        let _ = this.edit(cx, |layout| {
                            layout.set_clipboard_mode(
                                row_id,
                                openlogi_core::switcher_layout::ClipboardSectionMode::List,
                            )
                        });
                    });
                }),
        )
        .child(
            control_button("view-clip-grid")
                .flex_1()
                .label(tr!("switcher_designer.clipboard_grid").to_string())
                .selected(clip_mode == openlogi_core::switcher_layout::ClipboardSectionMode::Grid)
                .selected_segment(
                    clip_mode == openlogi_core::switcher_layout::ClipboardSectionMode::Grid,
                    cx,
                )
                .on_click(move |_, _, cx| {
                    let _ = weak_grid.update(cx, |this, cx| {
                        let _ = this.edit(cx, |layout| {
                            layout.set_clipboard_mode(
                                row_id,
                                openlogi_core::switcher_layout::ClipboardSectionMode::Grid,
                            )
                        });
                    });
                }),
        )
}

/// The label and -/+ stepper for how many clipboard rows the View menu shows.
fn clipboard_rows_stepper(
    weak: &gpui::WeakEntity<SwitcherDesignerView>,
    row_id: u16,
    clip_rows: u8,
    pal: theme::Palette,
) -> gpui::Div {
    let weak_down = weak.clone();
    let weak_up = weak.clone();
    h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("switcher_designer.clipboard_items").to_string()),
        )
        .child(
            h_flex()
                .h(px(theme::CONTROL_H))
                .items_center()
                .rounded(pal.control_radius)
                .border_1()
                .border_color(pal.border)
                .bg(pal.page)
                .child(
                    control_button("view-clip-rows-down")
                        .ghost()
                        .h(px(theme::CONTROL_H - 2.0))
                        .w(px(28.0))
                        .icon(lucide(MINUS_ICON))
                        .disabled(clip_rows <= 1)
                        .on_click(move |_, _, cx| {
                            let _ = weak_down.update(cx, |this, cx| {
                                let _ = this.edit(cx, |layout| {
                                    layout.set_clipboard_rows(
                                        row_id,
                                        clip_rows.saturating_sub(1).max(1),
                                    )
                                });
                            });
                        }),
                )
                .child(
                    div()
                        .w(px(28.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_caption()
                        .text_color(pal.text_primary)
                        .child(clip_rows.to_string()),
                )
                .child(
                    control_button("view-clip-rows-up")
                        .ghost()
                        .h(px(theme::CONTROL_H - 2.0))
                        .w(px(28.0))
                        .icon(lucide(PLUS_ICON))
                        .disabled(clip_rows >= openlogi_core::switcher_layout::MAX_CLIPBOARD_ROWS)
                        .on_click(move |_, _, cx| {
                            let _ = weak_up.update(cx, |this, cx| {
                                let _ = this.edit(cx, |layout| {
                                    layout.set_clipboard_rows(
                                        row_id,
                                        clip_rows.saturating_add(1).min(
                                            openlogi_core::switcher_layout::MAX_CLIPBOARD_ROWS,
                                        ),
                                    )
                                });
                            });
                        }),
                ),
        )
}

fn view_size_section(
    weak: &gpui::WeakEntity<SwitcherDesignerView>,
    opts: ViewOptions,
    pal: theme::Palette,
) -> gpui::Div {
    let w_text = opts.custom_w.map_or_else(
        || {
            format!(
                "{} ({})",
                tr!("switcher_designer.overlay_auto"),
                opts.natural_w
            )
        },
        |w| format!("{w} px"),
    );
    let h_text = opts.custom_h.map_or_else(
        || {
            format!(
                "{} ({})",
                tr!("switcher_designer.overlay_auto"),
                opts.natural_h
            )
        },
        |h| format!("{h} px"),
    );
    let base_w = opts.custom_w.unwrap_or(opts.natural_w);
    let base_h = opts.custom_h.unwrap_or(opts.natural_h);
    let w_row = view_size_row(
        weak,
        pal,
        "view-overlay-w",
        tr!("switcher_designer.overlay_width"),
        SharedString::from(w_text),
        opts.custom_w.is_none(),
        move |layout, delta| {
            let next = delta.map(|d| base_w.saturating_add_signed(d));
            layout.set_custom_size(next, layout.custom_height)
        },
    );
    let h_row = view_size_row(
        weak,
        pal,
        "view-overlay-h",
        tr!("switcher_designer.overlay_height"),
        SharedString::from(h_text),
        opts.custom_h.is_none(),
        move |layout, delta| {
            let next = delta.map(|d| base_h.saturating_add_signed(d));
            layout.set_custom_size(layout.custom_width, next)
        },
    );
    let scale = opts.window_scale;
    let z_row = view_size_row(
        weak,
        pal,
        "view-overlay-zoom",
        tr!("switcher_designer.overlay_zoom"),
        SharedString::from(format!("{scale}%")),
        scale == openlogi_core::switcher_layout::DEFAULT_WINDOW_SCALE,
        move |layout, delta| {
            let next = match delta {
                Some(d) if d < 0 => scale.saturating_sub(5),
                Some(_) => scale.saturating_add(5),
                None => openlogi_core::switcher_layout::DEFAULT_WINDOW_SCALE,
            };
            layout.set_window_scale(next)
        },
    );
    v_flex().gap_1p5().child(w_row).child(h_row).child(z_row)
}

fn view_size_row(
    weak: &gpui::WeakEntity<SwitcherDesignerView>,
    pal: theme::Palette,
    id: &'static str,
    label: SharedString,
    value: SharedString,
    is_auto: bool,
    apply: impl Fn(
        &mut SwitcherLayout,
        Option<i32>,
    ) -> Result<(), openlogi_core::switcher_layout::LayoutError>
    + Copy
    + 'static,
) -> impl IntoElement {
    let make_btn =
        |suffix: &'static str, icon: &'static str, delta: Option<i32>, disabled: bool| {
            let weak = weak.clone();
            control_button(ElementId::Name(format!("{id}-{suffix}").into()))
                .ghost()
                .w(px(24.0))
                .h(px(24.0))
                .icon(lucide(icon))
                .disabled(disabled)
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let _ = this.edit(cx, |layout| apply(layout, delta));
                    });
                })
        };
    h_flex()
        .justify_between()
        .items_center()
        .gap_2()
        .child(div().text_caption().text_color(pal.text_muted).child(label))
        .child(
            h_flex()
                .gap_1()
                .items_center()
                .child(make_btn("down", MINUS_ICON, Some(-40), false))
                .child(
                    div()
                        .min_w(px(76.0))
                        .flex()
                        .justify_center()
                        .text_caption()
                        .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                        .text_color(pal.text_primary)
                        .child(value),
                )
                .child(make_btn("up", PLUS_ICON, Some(40), false))
                .child(make_btn("auto", RESET_ICON, None, is_auto)),
        )
}

fn presentation_segment(
    weak: &gpui::WeakEntity<SwitcherDesignerView>,
    id: &'static str,
    label: SharedString,
    value: Presentation,
    current: Presentation,
    cx: &App,
) -> Button {
    let weak = weak.clone();
    control_button(id)
        .flex_1()
        .label(label)
        .selected(current == value)
        .selected_segment(current == value, cx)
        .on_click(move |_, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                let _ = this.edit(cx, |layout| layout.set_presentation(value));
            });
        })
}

fn view_visibility_toggle(
    weak: &gpui::WeakEntity<SwitcherDesignerView>,
    id: &'static str,
    label: String,
    shown: bool,
    set: fn(
        &mut SwitcherLayout,
        Visibility,
    ) -> Result<(), openlogi_core::switcher_layout::LayoutError>,
) -> Toggle {
    let weak = weak.clone();
    Toggle::new(id)
        .label(SharedString::from(label))
        .selected(shown)
        .on_change(move |checked: &bool, _, cx: &mut App| {
            let next = if *checked {
                Visibility::Shown
            } else {
                Visibility::Hidden
            };
            let _ = weak.update(cx, |this, cx| {
                let _ = this.edit(cx, |layout| set(layout, next));
            });
        })
}

/// The Templates button: a menu of the ready-made layouts. Choosing one
/// replaces the draft through the edit path with an undoable confirmation notice.
fn templates_menu(narrow: bool, cx: &mut Context<SwitcherDesignerView>) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    let label = tr!("switcher_designer.templates").to_string();
    let button = control_button("templates")
        .outline()
        .icon(lucide(TEMPLATES_ICON))
        .accessibility_label(label.clone())
        .tooltip(label.clone());
    let button = if narrow {
        button.w(px(theme::CONTROL_H))
    } else {
        button.label(label)
    };
    button.dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
        Template::ALL.into_iter().fold(menu, |menu, template| {
            let weak = weak.clone();
            let name = template_name(template);
            menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                let notice = tr!("switcher_designer.template_applied_notice", name => name.clone());
                let _ = weak.update(cx, |this, cx| {
                    this.replace_layout_with_notice(template.layout(), Some(notice), cx);
                });
            }))
        })
    })
}

/// The localized name of a template.
fn template_name(template: Template) -> String {
    match template {
        Template::Strip => tr!("switcher_designer.template_strip").to_string(),
        Template::Launcher => tr!("switcher_designer.template_launcher").to_string(),
        Template::Dashboard => tr!("switcher_designer.template_dashboard").to_string(),
        Template::CommandCenter => tr!("switcher_designer.template_command_center").to_string(),
        Template::MinimalDock => tr!("switcher_designer.template_minimal_dock").to_string(),
    }
}

/// The save/connection state pill: subtle green indicator when live, muted when
/// showing sample data without a running agent.
fn status_pill(live: bool, cx: &App) -> impl IntoElement {
    let pal = theme::palette(cx);
    let success = cx.theme().success;
    let (text, fill, color, dot) = if live {
        (
            tr!("switcher_designer.saved").to_string(),
            success.opacity(0.14),
            success,
            success,
        )
    } else {
        (
            tr!("switcher_designer.sample").to_string(),
            pal.control,
            pal.text_muted,
            pal.text_muted,
        )
    };
    h_flex()
        .flex_none()
        .px_2p5()
        .h(px(22.0))
        .gap_1p5()
        .items_center()
        .rounded_full()
        .bg(fill)
        .text_caption()
        .text_color(color)
        .child(div().size(px(6.0)).rounded_full().bg(dot))
        .child(text)
}

/// Undo, redo and reset.
fn history_controls(
    view: &SwitcherDesignerView,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let can_undo = view.model.can_undo();
    let can_redo = view.model.can_redo();
    let (undo_key, redo_key) = if cfg!(target_os = "macos") {
        ("⌘Z", "⇧⌘Z")
    } else {
        ("Ctrl+Z", "Ctrl+Shift+Z")
    };
    let undo = SharedString::from(format!("{} ({undo_key})", tr!("switcher_designer.undo")));
    let redo = SharedString::from(format!("{} ({redo_key})", tr!("switcher_designer.redo")));
    let reset = SharedString::from(tr!("switcher_designer.reset_page").to_string());
    h_flex()
        .gap_0p5()
        .items_center()
        .child(
            icon_button("undo", UNDO_ICON, &undo)
                .ghost()
                .disabled(!can_undo)
                .on_click(cx.listener(|this, _, _, cx| this.step_history(HistoryStep::Undo, cx))),
        )
        .child(
            icon_button("redo", REDO_ICON, &redo)
                .ghost()
                .disabled(!can_redo)
                .on_click(cx.listener(|this, _, _, cx| this.step_history(HistoryStep::Redo, cx))),
        )
        .child(
            icon_button("reset-layout", RESET_ICON, &reset)
                .ghost()
                .on_click(cx.listener(|this, _, _, cx| {
                    let notice = tr!("switcher_designer.layout_reset_notice");
                    this.replace_layout_with_notice(
                        SwitcherLayout::default_layout(),
                        Some(notice),
                        cx,
                    );
                })),
        )
}

/// The size readout: the overlay's pixels and, when there is room, the share of
/// the display it takes.
fn size_chip(w: u32, h: u32, compact: bool, cx: &App) -> SharedString {
    if compact {
        return SharedString::from(format!("{w} × {h} px"));
    }
    let (usable_w, usable_h) = usable(cx);
    let share = (logical_px(w) / usable_w).max(logical_px(h) / usable_h) * 100.0;
    SharedString::from(format!(
        "{w} × {h} px · {share:.0}% {}",
        tr!("switcher_designer.of_screen")
    ))
}
