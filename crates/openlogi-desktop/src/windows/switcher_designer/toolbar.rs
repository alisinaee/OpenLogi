//! The designer's toolbar. Left: templates, the overlay's width, the selected
//! row's height and a View popover for the cell size, labels and titles. Right:
//! the size readout, the save state, undo, redo and reset.

use gpui::{
    Anchor, App, Context, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Selectable as _,
    button::{Button, ButtonGroup, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    popover::Popover,
    v_flex,
};
use openlogi_core::switcher_layout::{
    CellSize, MAX_COLUMNS, MAX_ROW_HEIGHT, MIN_COLUMNS, RowFilter, RowKind, SwitcherLayout,
    Template, Visibility, logical_px,
};

use super::SwitcherDesignerView;
use super::model::Selection;
use super::stage::{MINUS_ICON, PLUS_ICON, lucide, overlay_fit, usable};
use crate::ui::components::{Toggle, control_button};
use crate::ui::theme::{self, SelectableStyle as _};

/// Window width under which the toolbar drops its words for icons, in px.
const NARROW_W: f32 = 1100.0;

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
    let narrow = f32::from(window.viewport_size().width) < NARROW_W;
    let layout = view.draft().clone();
    let geometry = layout.geometry_paged(RowFilter::Enabled, view.model.page_names().len());
    let fit = overlay_fit(&layout, view.model.page_names().len(), cx);
    let chip = size_chip(geometry.w, geometry.h, narrow, cx);
    h_flex()
        .debug_selector(|| "designer-toolbar".into())
        .w_full()
        .h(px(52.0))
        .px_4()
        .gap_3()
        .items_center()
        .border_b_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .gap_3()
                .items_center()
                .child(templates_menu(narrow, cx))
                .child(super::profiles::profiles_menu(narrow, cx))
                .child(separator(pal.border))
                .child(width_stepper(&layout, narrow, cx))
                .child(row_group(view, &layout, narrow, cx))
                .child(separator(pal.border))
                .child(view_menu(&layout, narrow, cx)),
        )
        .child(
            h_flex()
                .flex_none()
                .gap_3()
                .items_center()
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(if fit.capped {
                            pal.text_danger
                        } else {
                            pal.text_muted
                        })
                        .child(chip),
                )
                .child(status_pill(view.live, cx))
                .child(preview_button(cx))
                .child(history_controls(view, cx)),
        )
}

/// A 1 px vertical rule between control groups.
fn separator(color: Hsla) -> impl IntoElement {
    div().flex_none().w(px(1.0)).h(px(20.0)).bg(color)
}

/// An icon-only button at the house height, with its tooltip as its name too.
fn icon_button(id: impl Into<ElementId>, icon: &'static str, tip: &SharedString) -> Button {
    control_button(id)
        .w(px(theme::CONTROL_H))
        .icon(lucide(icon))
        .accessibility_label(tip.clone())
        .tooltip(tip.clone())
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
    h_flex()
        .flex_none()
        .gap_2()
        .items_center()
        .when(!narrow, |row| {
            row.child(
                div()
                    .text_size(px(12.0))
                    .text_color(pal.text_muted)
                    .child(tr!("switcher_designer.width").to_string()),
            )
        })
        .child(
            h_flex()
                .gap_1()
                .items_center()
                .child(
                    icon_button("columns-down", MINUS_ICON, &narrower)
                        .disabled(columns <= MIN_COLUMNS)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this
                                .edit(cx, |layout| layout.set_columns(columns.saturating_sub(1)));
                        })),
                )
                .child(
                    // Plain text: the count is set with the buttons, not by clicking it.
                    div()
                        .min_w(px(40.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(pal.text_primary)
                        .child(columns.to_string()),
                )
                .child(
                    icon_button("columns-up", PLUS_ICON, &wider)
                        .disabled(columns >= MAX_COLUMNS)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this
                                .edit(cx, |layout| layout.set_columns(columns.saturating_add(1)));
                        })),
                ),
        )
}

/// The row controls: a stepper for the selected row's height, and Add row.
fn row_group(
    view: &SwitcherDesignerView,
    layout: &SwitcherLayout,
    narrow: bool,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let selected = match view.model.selection() {
        Selection::Row(id) | Selection::Tile(id, _) => layout.rows.iter().find(|row| row.id == id),
        Selection::None => None,
    };
    let Some(row) = selected else {
        // No row, no height to set: the group is left out instead of showing a dash.
        return add_row_button(narrow, cx).into_any_element();
    };
    let (row_id, height, min) = (row.id, row.height, row.min_height());
    let pal = theme::palette(cx);
    let shorter = SharedString::from(tr!("switcher_designer.shorter").to_string());
    let taller = SharedString::from(tr!("switcher_designer.taller").to_string());
    let value: SharedString = match height {
        1 => tr!("switcher_designer.row_line"),
        n => tr!("switcher_designer.row_lines", count => n),
    };
    h_flex()
        .flex_none()
        .gap_2()
        .items_center()
        .child(
            div()
                .text_size(px(12.0))
                .text_color(pal.text_muted)
                .child(tr!("switcher_designer.row_height").to_string()),
        )
        .child(
            h_flex()
                .gap_1()
                .items_center()
                .child(
                    icon_button("row-height-down", MINUS_ICON, &shorter)
                        .disabled(height <= min)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.edit(cx, |layout| {
                                layout.set_row_height(row_id, height.saturating_sub(1).max(1))
                            });
                        })),
                )
                .child(
                    div()
                        .min_w(px(64.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(pal.text_primary)
                        .child(value),
                )
                .child(
                    icon_button("row-height-up", PLUS_ICON, &taller)
                        .disabled(height >= MAX_ROW_HEIGHT)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.edit(cx, |layout| {
                                layout.set_row_height(row_id, height.saturating_add(1))
                            });
                        })),
                ),
        )
        .child(add_row_button(narrow, cx))
        .into_any_element()
}

/// The Add row button: a list row is always addable, selected row or not.
fn add_row_button(narrow: bool, cx: &mut Context<SwitcherDesignerView>) -> impl IntoElement {
    let add = SharedString::from(tr!("switcher_designer.add_row").to_string());
    let add_button = control_button("row-add")
        .icon(lucide(PLUS_ICON))
        .tooltip(add.clone())
        .accessibility_label(add.clone())
        .on_click(cx.listener(|this, _, _, cx| {
            if let Ok(id) = this.edit(cx, |layout| layout.add_row(RowKind::List)) {
                this.model.select(Selection::Row(id));
                cx.notify();
            }
        }));
    if narrow {
        add_button.w(px(theme::CONTROL_H))
    } else {
        add_button.label(add)
    }
}

/// The View popover: the cell size, and the label and title switches.
fn view_menu(
    layout: &SwitcherLayout,
    narrow: bool,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    let (cell, labels, titles) = (layout.cell, layout.labels, layout.titles);
    let trigger = control_button("view-menu")
        .icon(lucide(VIEW_ICON))
        .tooltip(tr!("switcher_designer.view").to_string());
    let trigger = if narrow {
        trigger.w(px(theme::CONTROL_H))
    } else {
        trigger.label(tr!("switcher_designer.view").to_string())
    };
    Popover::new("designer-view")
        .anchor(Anchor::TopLeft)
        .trigger(trigger)
        .content(move |_state, _window, cx| {
            let pal = theme::palette(cx);
            let mut segments = ButtonGroup::new("cell-size").outline();
            for size in CellSize::ALL {
                let weak = weak.clone();
                segments = segments.child(
                    control_button(ElementId::Name(format!("cell-{}", size.short()).into()))
                        .label(size.short())
                        .selected(cell == size)
                        .selected_segment(cell == size, cx)
                        .tooltip(format!("{} px", size.px()))
                        .on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                let _ = this.edit(cx, |layout| layout.set_cell(size));
                            });
                        }),
                );
            }
            let toggle =
                |id: &'static str,
                 label: String,
                 shown: bool,
                 set: fn(
                    &mut SwitcherLayout,
                    Visibility,
                )
                    -> Result<(), openlogi_core::switcher_layout::LayoutError>| {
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
                };
            v_flex()
                .w(px(240.0))
                .gap_3()
                .child(
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(pal.text_muted)
                                .child(tr!("switcher_designer.cell_size").to_string()),
                        )
                        .child(segments),
                )
                .child(toggle(
                    "view-labels",
                    tr!("switcher_designer.labels").to_string(),
                    labels == Visibility::Shown,
                    SwitcherLayout::set_labels,
                ))
                .child(toggle(
                    "view-titles",
                    tr!("switcher_designer.titles").to_string(),
                    titles == Visibility::Shown,
                    SwitcherLayout::set_titles,
                ))
        })
}

/// The Templates button: a menu of the ready-made layouts. Choosing one
/// replaces the draft through the edit path, so undo restores the old layout.
fn templates_menu(narrow: bool, cx: &mut Context<SwitcherDesignerView>) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    let label = tr!("switcher_designer.templates").to_string();
    let button = control_button("templates")
        .icon(lucide(TEMPLATES_ICON))
        .tooltip(label.clone());
    let button = if narrow {
        button.w(px(theme::CONTROL_H))
    } else {
        button.label(label)
    };
    button.dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
        Template::ALL.into_iter().fold(menu, |menu, template| {
            let weak = weak.clone();
            menu.item(
                PopupMenuItem::new(template_name(template)).on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let _ = this.edit(cx, |layout| {
                            *layout = template.layout();
                            Ok(())
                        });
                    });
                }),
            )
        })
    })
}

/// The localized name of a template.
fn template_name(template: Template) -> String {
    match template {
        Template::Strip => tr!("switcher_designer.template_strip").to_string(),
        Template::Launcher => tr!("switcher_designer.template_launcher").to_string(),
        Template::Dashboard => tr!("switcher_designer.template_dashboard").to_string(),
    }
}

/// The save state: "Saved" on a green tint once the agent's data is live and
/// every edit is autosaved, "Sample data" while it is not.
fn status_pill(live: bool, cx: &App) -> impl IntoElement {
    let pal = theme::palette(cx);
    let success = cx.theme().success;
    let (text, fill, color) = if live {
        (
            tr!("switcher_designer.saved").to_string(),
            success.opacity(0.16),
            success,
        )
    } else {
        (
            tr!("switcher_designer.sample").to_string(),
            pal.control,
            pal.text_muted,
        )
    };
    div()
        .flex_none()
        .px_2()
        .h(px(22.0))
        .flex()
        .items_center()
        .rounded(px(11.0))
        .bg(fill)
        .text_size(px(12.0))
        .text_color(color)
        .child(text)
}

/// Open the overlay on the page being edited, as a button press would.
fn preview_button(cx: &mut Context<SwitcherDesignerView>) -> impl IntoElement {
    let label = SharedString::from(tr!("switcher_designer.preview").to_string());
    control_button("preview-overlay")
        .ghost()
        .label(label)
        .tooltip(tr!("switcher_designer.preview_tip").to_string())
        .on_click(cx.listener(|this, _, _, cx| this.preview_overlay(cx)))
}

/// Undo, redo and reset.
fn history_controls(
    view: &SwitcherDesignerView,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let can_undo = view.model.can_undo();
    let can_redo = view.model.can_redo();
    let undo = SharedString::from(tr!("switcher_designer.undo").to_string());
    let redo = SharedString::from(tr!("switcher_designer.redo").to_string());
    let reset = SharedString::from(tr!("switcher_designer.reset").to_string());
    h_flex()
        .debug_selector(|| "designer-history".into())
        .gap_1()
        .items_center()
        .child(
            icon_button("undo", UNDO_ICON, &undo)
                .ghost()
                .disabled(!can_undo)
                .on_click(cx.listener(|this, _, _, cx| this.step_history(false, cx))),
        )
        .child(
            icon_button("redo", REDO_ICON, &redo)
                .ghost()
                .disabled(!can_redo)
                .on_click(cx.listener(|this, _, _, cx| this.step_history(true, cx))),
        )
        .child(
            icon_button("reset-layout", RESET_ICON, &reset)
                .ghost()
                .on_click(cx.listener(|this, _, _, cx| {
                    let _ = this.edit(cx, |layout| {
                        *layout = SwitcherLayout::default_layout();
                        Ok(())
                    });
                })),
        )
}

/// The size readout: the overlay's pixels and, when there is room, the share of
/// the display it takes.
fn size_chip(w: u32, h: u32, narrow: bool, cx: &App) -> SharedString {
    if narrow {
        return SharedString::from(format!("{w} × {h} px"));
    }
    let (usable_w, usable_h) = usable(cx);
    let share = (logical_px(w) / usable_w).max(logical_px(h) / usable_h) * 100.0;
    SharedString::from(format!(
        "{w} × {h} px · {share:.0}% {}",
        tr!("switcher_designer.of_screen")
    ))
}
