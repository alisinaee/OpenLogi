//! The designer's toolbar: the overlay's width, cell size, label and title
//! switches on the left; the size readout, save state, undo, redo and reset on
//! the right.

use gpui::{
    Anchor, Context, ElementId, IntoElement, ParentElement as _, SharedString, Styled as _, Window,
    div, px,
};
use gpui_component::{
    Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
};
use openlogi_core::switcher_layout::{
    CellSize, MAX_COLUMNS, MIN_COLUMNS, RowFilter, SwitcherLayout, Template, Visibility, logical_px,
};

use super::SwitcherDesignerView;
use super::stage::{overlay_fit, usable};
use crate::ui::theme;

/// The toolbar element.
pub(super) fn toolbar(
    view: &SwitcherDesignerView,
    _window: &Window,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let layout = view.draft().clone();
    let geometry = layout.geometry_paged(RowFilter::Enabled, view.model.page_names().len());
    let fit = overlay_fit(&layout, view.model.page_names().len(), cx);
    let chip = size_chip(geometry.w, geometry.h, cx);
    h_flex()
        .w_full()
        .h(px(52.0))
        .px_4()
        .gap_3()
        .items_center()
        .border_b_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .child(templates_menu(cx))
        .child(left_controls(view, &layout, cx))
        .child(div().flex_1())
        .child(
            div()
                .text_size(px(11.0))
                .text_color(if fit.capped {
                    pal.text_danger
                } else {
                    pal.text_muted
                })
                .child(chip),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(pal.text_muted)
                .child(if view.live {
                    tr!("switcher_designer.saved").to_string()
                } else {
                    tr!("switcher_designer.sample").to_string()
                }),
        )
        .child(history_controls(view, cx))
}

/// The width stepper, the cell size picker and the label and title switches.
fn left_controls(
    view: &SwitcherDesignerView,
    layout: &SwitcherLayout,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let columns = layout.columns;
    let cell = layout.cell;
    let mut cells = h_flex().gap_1();
    for size in CellSize::ALL {
        cells = cells.child(
            Button::new(ElementId::Name(format!("cell-{}", size.short()).into()))
                .small()
                .label(size.short())
                .selected(cell == size)
                .tooltip(format!("{} px", size.px()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.set_cell(size));
                })),
        );
    }
    let _ = view;
    h_flex()
        .gap_3()
        .items_center()
        .child(
            div()
                .text_size(px(12.0))
                .text_color(pal.text_muted)
                .child(tr!("switcher_designer.width").to_string()),
        )
        .child(
            Button::new("columns-down")
                .small()
                .label("−")
                .disabled(columns <= MIN_COLUMNS)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.set_columns(columns.saturating_sub(1)));
                })),
        )
        .child(div().text_size(px(12.0)).child(format!("{columns}")))
        .child(
            Button::new("columns-up")
                .small()
                .label("+")
                .disabled(columns >= MAX_COLUMNS)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.set_columns(columns.saturating_add(1)));
                })),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(pal.text_muted)
                .child(tr!("switcher_designer.cell").to_string()),
        )
        .child(cells)
        .child(
            Button::new("toggle-labels")
                .small()
                .label(tr!("switcher_designer.labels").to_string())
                .selected(layout.labels == Visibility::Shown)
                .on_click(cx.listener(|this, _, _, cx| {
                    let next = if this.draft().labels == Visibility::Shown {
                        Visibility::Hidden
                    } else {
                        Visibility::Shown
                    };
                    let _ = this.edit(cx, |layout| layout.set_labels(next));
                })),
        )
        .child(
            Button::new("toggle-titles")
                .small()
                .label(tr!("switcher_designer.titles").to_string())
                .selected(layout.titles == Visibility::Shown)
                .on_click(cx.listener(|this, _, _, cx| {
                    let next = if this.draft().titles == Visibility::Shown {
                        Visibility::Hidden
                    } else {
                        Visibility::Shown
                    };
                    let _ = this.edit(cx, |layout| layout.set_titles(next));
                })),
        )
}

/// The Templates button: a menu of the ready-made layouts. Choosing one
/// replaces the draft through the edit path, so undo restores the old layout.
fn templates_menu(cx: &mut Context<SwitcherDesignerView>) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    Button::new("templates")
        .small()
        .label(tr!("switcher_designer.templates").to_string())
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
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

/// Undo, redo and reset.
fn history_controls(
    view: &SwitcherDesignerView,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let can_undo = view.model.can_undo();
    let can_redo = view.model.can_redo();
    h_flex()
        .gap_2()
        .items_center()
        .child(
            Button::new("undo")
                .small()
                .ghost()
                .label("↶")
                .disabled(!can_undo)
                .tooltip(tr!("switcher_designer.undo").to_string())
                .on_click(cx.listener(|this, _, _, cx| this.step_history(false, cx))),
        )
        .child(
            Button::new("redo")
                .small()
                .ghost()
                .label("↷")
                .disabled(!can_redo)
                .tooltip(tr!("switcher_designer.redo").to_string())
                .on_click(cx.listener(|this, _, _, cx| this.step_history(true, cx))),
        )
        .child(
            Button::new("reset-layout")
                .small()
                .label(tr!("switcher_designer.reset").to_string())
                .on_click(cx.listener(|this, _, _, cx| {
                    let _ = this.edit(cx, |layout| {
                        *layout = SwitcherLayout::default_layout();
                        Ok(())
                    });
                })),
        )
}

/// The size readout: the overlay's pixels and the share of the display it takes.
fn size_chip(w: u32, h: u32, cx: &gpui::App) -> SharedString {
    let (usable_w, usable_h) = usable(cx);
    let share = (logical_px(w) / usable_w).max(logical_px(h) / usable_h) * 100.0;
    SharedString::from(format!(
        "{w} × {h} px · {share:.0}% {}",
        tr!("switcher_designer.of_screen")
    ))
}
