//! The designer's toolbar. Left: templates, profiles, the overlay's width, the
//! selected row's height and a View popover for the cell size, labels and
//! titles. Right: the size readout, the save state, preview, undo, redo and
//! reset.
//!
//! At small window widths the left group does not fit. The items that do not
//! fit (profiles, then templates, then width) move into the View popover as
//! plain buttons; the rest stay in the bar. The widths come from the window's
//! font, so the decision follows the translated words.

use gpui::{
    Anchor, App, Context, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, TextRun, Window, black, div,
    prelude::FluentBuilder as _, px,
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

const UNDO_ICON: &str = "action-icons/undo-2.svg";
const REDO_ICON: &str = "action-icons/redo-2.svg";
const RESET_ICON: &str = "action-icons/rotate-ccw.svg";
const TEMPLATES_ICON: &str = "action-icons/layout-template.svg";
const VIEW_ICON: &str = "action-icons/sliders-horizontal.svg";

/// The gap between two toolbar groups (`gap_3`), in px.
const GAP: f32 = 12.0;
/// The gap inside a group of small controls (`gap_1`), in px.
const SMALL_GAP: f32 = 4.0;
/// The room a labelled control adds around its text (icon, gap, padding), in px.
const CONTROL_CHROME: f32 = 44.0;
/// A label's text size in px, fixed like the toolbar's other labels.
const LABEL_TEXT: f32 = 12.0;
/// A control's text size in px at the base rem size.
const CONTROL_TEXT: f32 = 14.0;
/// The width of the plain-text count between the width stepper's buttons, in px.
const COUNT_W: f32 = 40.0;
/// The width of the plain-text row height between its buttons, in px.
const ROW_VALUE_MIN_W: f32 = 64.0;
/// The horizontal padding of the toolbar (`px_4`) on both sides, in px.
const TOOLBAR_PAD: f32 = 32.0;

/// The toolbar items that move into the View popover when the bar is short.
/// The order is the order they leave the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Movable {
    /// The Profiles menu.
    Profiles,
    /// The Templates menu.
    Templates,
    /// The overlay's width stepper.
    Width,
}

impl Movable {
    /// Every movable item, in the order they leave the bar.
    const ALL: [Self; 3] = [Self::Profiles, Self::Templates, Self::Width];
}

/// How many of [`Movable::ALL`], taken from the front, leave the bar so that the
/// items left in it fit in `budget` px. `widths[i]` is the bar width of
/// `Movable::ALL[i]`, gap included. The moved items are always a prefix.
pub(super) fn moved_count(budget: f32, widths: [f32; 3]) -> usize {
    let mut total: f32 = widths.iter().sum();
    let mut moved = 0;
    while total > budget && moved < widths.len() {
        total -= widths[moved];
        moved += 1;
    }
    moved
}

/// The toolbar element.
pub(super) fn toolbar(
    view: &SwitcherDesignerView,
    window: &Window,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let layout = view.draft().clone();
    let geometry = layout.geometry_paged(RowFilter::Enabled, view.model.page_names().len());
    let fit = overlay_fit(&layout, view.model.page_names().len(), cx);
    let chip = size_chip(geometry.w, geometry.h, cx);
    let moved = moved_to_view(view, window, &layout, &chip);
    let in_bar = |item: Movable| !moved.contains(&item);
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
                .debug_selector(|| "designer-toolbar-left".into())
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .gap_3()
                .items_center()
                .when(in_bar(Movable::Templates), |row| {
                    row.child(templates_menu(cx))
                })
                .when(in_bar(Movable::Profiles), |row| {
                    row.child(super::profiles::profiles_menu(cx))
                })
                .child(separator(pal.border))
                .when(in_bar(Movable::Width), |row| {
                    row.child(width_stepper(&layout, cx))
                })
                .child(row_group(view, &layout, cx))
                .child(separator(pal.border))
                .child(view_menu(&layout, moved.clone(), cx)),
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
        .w(theme::control_h())
        .icon(lucide(icon))
        .accessibility_label(tip.clone())
        .tooltip(tip.clone())
}

/// The width stepper: fewer columns, the count, more columns.
fn width_stepper(
    layout: &SwitcherLayout,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let columns = layout.columns;
    let narrower = SharedString::from(tr!("switcher_designer.narrower").to_string());
    let wider = SharedString::from(tr!("switcher_designer.wider").to_string());
    h_flex()
        .debug_selector(|| "designer-width".into())
        .flex_none()
        .gap_2()
        .items_center()
        .child(
            div()
                .text_size(px(12.0))
                .text_color(pal.text_muted)
                .child(tr!("switcher_designer.width").to_string()),
        )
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
                        .min_w(px(COUNT_W))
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
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let Some(row) = selected_row(view, layout) else {
        // No row, no height to set: the group is left out instead of showing a dash.
        return add_row_button(cx).into_any_element();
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
        .debug_selector(|| "designer-row-group".into())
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
                    // Plain text: the height is set with the buttons, not by clicking it.
                    div()
                        .min_w(px(ROW_VALUE_MIN_W))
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
        .child(add_row_button(cx))
        .into_any_element()
}

/// The selected row, when the selection is a row or a tile in one.
fn selected_row<'a>(
    view: &SwitcherDesignerView,
    layout: &'a SwitcherLayout,
) -> Option<&'a openlogi_core::switcher_layout::Row> {
    match view.model.selection() {
        Selection::Row(id) | Selection::Tile(id, _) => layout.rows.iter().find(|row| row.id == id),
        Selection::None => None,
    }
}

/// The Add row button: a list row is always addable, selected row or not.
fn add_row_button(cx: &mut Context<SwitcherDesignerView>) -> impl IntoElement {
    let add = SharedString::from(tr!("switcher_designer.add_row").to_string());
    control_button("row-add")
        .debug_selector(|| "designer-row-add".into())
        .icon(lucide(PLUS_ICON))
        .tooltip(add.clone())
        .accessibility_label(add.clone())
        .label(add)
        .on_click(cx.listener(|this, _, _, cx| {
            if let Ok(id) = this.edit(cx, |layout| layout.add_row(RowKind::List)) {
                this.model.select(Selection::Row(id));
                cx.notify();
            }
        }))
}

/// The View popover: the cell size, the label and title switches, and the
/// items that moved out of the bar (`moved`), as plain buttons.
fn view_menu(
    layout: &SwitcherLayout,
    moved: Vec<Movable>,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    let (cell, labels, titles, columns) =
        (layout.cell, layout.labels, layout.titles, layout.columns);
    let trigger = control_button("view-menu")
        .debug_selector(|| "designer-view".into())
        .icon(lucide(VIEW_ICON))
        .tooltip(tr!("switcher_designer.view").to_string())
        .label(tr!("switcher_designer.view").to_string());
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
            let mut panel = v_flex()
                .w(px(240.0))
                .gap_3()
                .child(
                    v_flex()
                        .gap_2()
                        .child(section_heading(
                            tr!("switcher_designer.cell_size").to_string(),
                            pal.text_muted,
                        ))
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
                ));
            for item in &moved {
                panel = match item {
                    Movable::Profiles => {
                        panel.child(super::profiles::profiles_section(weak.clone(), cx))
                    }
                    Movable::Templates => {
                        panel.child(templates_section(weak.clone(), pal.text_muted))
                    }
                    Movable::Width => {
                        panel.child(width_section(columns, weak.clone(), pal.text_muted))
                    }
                };
            }
            panel
        })
}

/// A small muted heading above a group of controls in a popover.
pub(super) fn section_heading(text: String, color: Hsla) -> impl IntoElement {
    div().text_size(px(12.0)).text_color(color).child(text)
}

/// The templates, as plain buttons, for the View popover when the Templates
/// menu is out of the bar. Choosing one replaces the draft as one undo step.
fn templates_section(
    weak: gpui::WeakEntity<SwitcherDesignerView>,
    muted: Hsla,
) -> impl IntoElement {
    let mut section = v_flex().gap_2().child(section_heading(
        tr!("switcher_designer.templates").to_string(),
        muted,
    ));
    for (index, template) in Template::ALL.into_iter().enumerate() {
        let weak = weak.clone();
        section = section.child(
            control_button(ElementId::Name(format!("view-template-{index}").into()))
                .ghost()
                .w_full()
                .label(template_name(template))
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| replace_with_template(this, template, cx));
                }),
        );
    }
    section
}

/// The width stepper, as plain buttons, for the View popover when the width
/// stepper is out of the bar.
fn width_section(
    columns: u8,
    weak: gpui::WeakEntity<SwitcherDesignerView>,
    muted: Hsla,
) -> impl IntoElement {
    let (weak_less, weak_more) = (weak.clone(), weak);
    let narrower = tr!("switcher_designer.narrower").to_string();
    let wider = tr!("switcher_designer.wider").to_string();
    v_flex()
        .gap_2()
        .child(section_heading(
            tr!("switcher_designer.width").to_string(),
            muted,
        ))
        .child(
            h_flex()
                .gap_1()
                .items_center()
                .child(
                    control_button("view-columns-down")
                        .w(theme::control_h())
                        .icon(lucide(MINUS_ICON))
                        .tooltip(narrower.clone())
                        .accessibility_label(narrower)
                        .disabled(columns <= MIN_COLUMNS)
                        .on_click(move |_, _, cx| {
                            let _ = weak_less.update(cx, |this, cx| {
                                let _ = this.edit(cx, |layout| {
                                    layout.set_columns(columns.saturating_sub(1))
                                });
                            });
                        }),
                )
                .child(
                    div()
                        .min_w(px(COUNT_W))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(columns.to_string()),
                )
                .child(
                    control_button("view-columns-up")
                        .w(theme::control_h())
                        .icon(lucide(PLUS_ICON))
                        .tooltip(wider.clone())
                        .accessibility_label(wider)
                        .disabled(columns >= MAX_COLUMNS)
                        .on_click(move |_, _, cx| {
                            let _ = weak_more.update(cx, |this, cx| {
                                let _ = this.edit(cx, |layout| {
                                    layout.set_columns(columns.saturating_add(1))
                                });
                            });
                        }),
                ),
        )
}

/// The Templates button: a menu of the ready-made layouts. Choosing one
/// replaces the draft through the edit path, so undo restores the old layout.
fn templates_menu(cx: &mut Context<SwitcherDesignerView>) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    let label = tr!("switcher_designer.templates").to_string();
    control_button("templates")
        .debug_selector(|| "designer-templates".into())
        .icon(lucide(TEMPLATES_ICON))
        .tooltip(label.clone())
        .label(label)
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            Template::ALL.into_iter().fold(menu, |menu, template| {
                let weak = weak.clone();
                menu.item(
                    PopupMenuItem::new(template_name(template)).on_click(move |_, _, cx| {
                        let _ =
                            weak.update(cx, |this, cx| replace_with_template(this, template, cx));
                    }),
                )
            })
        })
}

/// Replace the draft with `template`, with a notice that offers Undo.
fn replace_with_template(
    this: &mut SwitcherDesignerView,
    template: Template,
    cx: &mut Context<SwitcherDesignerView>,
) {
    let text = SharedString::from(
        tr!("switcher_designer.notice_template", name => template_name(template)).to_string(),
    );
    this.edit_with_undo_notice(cx, text, |layout| {
        *layout = template.layout();
        Ok(())
    });
}

/// The localized name of a template.
fn template_name(template: Template) -> String {
    match template {
        Template::Strip => tr!("switcher_designer.template_strip").to_string(),
        Template::Launcher => tr!("switcher_designer.template_launcher").to_string(),
        Template::Dashboard => tr!("switcher_designer.template_dashboard").to_string(),
    }
}

/// The save state text: "Saved" once the agent's data is live, "Sample data" while it is not.
fn save_state_text(live: bool) -> String {
    if live {
        tr!("switcher_designer.saved").to_string()
    } else {
        tr!("switcher_designer.sample").to_string()
    }
}

/// The save state: "Saved" on a green tint once the agent's data is live and
/// every edit is autosaved, "Sample data" while it is not.
fn status_pill(live: bool, cx: &App) -> impl IntoElement {
    let pal = theme::palette(cx);
    let success = cx.theme().success;
    let (fill, color) = if live {
        (success.opacity(0.16), success)
    } else {
        (pal.control, pal.text_muted)
    };
    div()
        .debug_selector(|| "designer-status".into())
        .flex_none()
        .px_2()
        .h(px(22.0))
        .flex()
        .items_center()
        .rounded(px(11.0))
        .bg(fill)
        .text_size(px(12.0))
        .text_color(color)
        .child(save_state_text(live))
}

/// Open the overlay on the page being edited, as a button press would.
fn preview_button(cx: &mut Context<SwitcherDesignerView>) -> impl IntoElement {
    let label = SharedString::from(tr!("switcher_designer.preview").to_string());
    control_button("preview-overlay")
        .debug_selector(|| "designer-preview".into())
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
                    this.edit_with_undo_notice(
                        cx,
                        SharedString::from(tr!("switcher_designer.notice_reset").to_string()),
                        |layout| {
                            *layout = SwitcherLayout::default_layout();
                            Ok(())
                        },
                    );
                })),
        )
}

/// The size readout: the overlay's pixels and the share of the display it takes.
fn size_chip(w: u32, h: u32, cx: &App) -> SharedString {
    let (usable_w, usable_h) = usable(cx);
    let share = (logical_px(w) / usable_w).max(logical_px(h) / usable_h) * 100.0;
    SharedString::from(format!(
        "{w} × {h} px · {share:.0}% {}",
        tr!("switcher_designer.of_screen")
    ))
}

/// The width of `text` in the window's font at `size` px, in px.
fn text_width(window: &Window, text: &str, size: f32) -> f32 {
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(
        SharedString::from(text.to_string()),
        px(size),
        &[run],
        None,
    );
    f32::from(line.width)
}

/// The toolbar's measurements in the window's current rem size, in px.
struct Measure<'a> {
    window: &'a Window,
    /// The rem scale: 1.0 at the base rem size, so text grows with the setting.
    scale: f32,
}

impl<'a> Measure<'a> {
    fn new(window: &'a Window) -> Self {
        Self {
            window,
            scale: f32::from(window.rem_size()) / 16.0,
        }
    }

    /// A plain label.
    fn label(&self, text: &str) -> f32 {
        text_width(self.window, text, LABEL_TEXT)
    }

    /// A labelled control: its text plus the room around it.
    fn control(&self, text: &str) -> f32 {
        text_width(self.window, text, CONTROL_TEXT * self.scale) + CONTROL_CHROME
    }

    /// An icon-only control, a house-height square.
    fn icon(&self) -> f32 {
        f32::from(theme::control_h().to_pixels(self.window.rem_size()))
    }
}

/// The movable items that do not fit in the bar at this window width, in
/// [`Movable::ALL`] order from the front.
fn moved_to_view(
    view: &SwitcherDesignerView,
    window: &Window,
    layout: &SwitcherLayout,
    chip: &SharedString,
) -> Vec<Movable> {
    let m = Measure::new(window);
    let icon = m.icon();
    let widths = [
        m.control(&tr!("switcher_designer.profiles")) + GAP,
        m.control(&tr!("switcher_designer.templates")) + GAP,
        // Label, gap, the stepper's two buttons and count, then the gap after.
        m.label(&tr!("switcher_designer.width"))
            + 8.0
            + 2.0 * icon
            + 2.0 * SMALL_GAP
            + COUNT_W
            + GAP,
    ];
    let row = match selected_row(view, layout) {
        Some(row) => {
            let value = match row.height {
                1 => tr!("switcher_designer.row_line"),
                n => tr!("switcher_designer.row_lines", count => n),
            };
            m.label(&tr!("switcher_designer.row_height"))
                + 8.0
                + 2.0 * icon
                + 2.0 * SMALL_GAP
                + m.label(&value).max(ROW_VALUE_MIN_W)
                + 8.0
                + m.control(&tr!("switcher_designer.add_row"))
        }
        None => m.control(&tr!("switcher_designer.add_row")),
    };
    // Row group or Add row, the View button, and the two 1 px rules with their gaps.
    let fixed = row + GAP + m.control(&tr!("switcher_designer.view")) + GAP + 2.0 * (1.0 + GAP);
    // The right group: size readout, save state, Preview, and the three history buttons.
    let right = text_width(window, chip, LABEL_TEXT)
        + GAP
        + text_width(window, &save_state_text(view.live), LABEL_TEXT)
        + 16.0
        + GAP
        + m.control(&tr!("switcher_designer.preview"))
        + GAP
        + 3.0 * icon
        + 2.0 * SMALL_GAP;
    let budget = f32::from(window.viewport_size().width) - TOOLBAR_PAD - GAP - right - fixed;
    let moved = moved_count(budget, widths);
    Movable::ALL[..moved].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_moves_when_every_item_fits() {
        assert_eq!(moved_count(500.0, [100.0, 100.0, 100.0]), 0);
    }

    #[test]
    fn items_move_in_order_profiles_then_templates_then_width() {
        // Dropping Profiles alone makes the rest fit.
        assert_eq!(moved_count(250.0, [100.0, 100.0, 100.0]), 1);
        // Dropping Profiles is not enough; Templates goes too.
        assert_eq!(moved_count(150.0, [100.0, 100.0, 100.0]), 2);
        // Nothing fits: all three move.
        assert_eq!(moved_count(0.0, [100.0, 100.0, 100.0]), 3);
        assert_eq!(moved_count(-40.0, [100.0, 100.0, 100.0]), 3);
    }

    #[test]
    fn the_moved_items_are_the_front_of_the_order() {
        let moved = moved_count(150.0, [100.0, 100.0, 100.0]);
        assert_eq!(
            &Movable::ALL[..moved],
            &[Movable::Profiles, Movable::Templates]
        );
    }
}
