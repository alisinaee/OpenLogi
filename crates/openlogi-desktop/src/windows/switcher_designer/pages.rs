//! The designer's page tabs above the stage: one tab per page with its name and
//! tile count, a button to add a page, and a context menu per tab to rename,
//! duplicate, reorder or delete it. Every change of the page list is one step of
//! the model's shared history, so undo also brings a deleted page back.

use gpui::{
    App, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, WindowExt as _,
    button::{ButtonVariant, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex,
    input::InputState,
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
};
use openlogi_core::switcher_layout::{LayoutError, MAX_NAME_CHARS, MAX_PAGES};

use super::SwitcherDesignerView;
use super::model::{default_page_name, first_free_page_name, unique_copy_name};
use super::stage::{PLUS_ICON, lucide};
use crate::ui::components::{control_button, control_input, save_cancel_footer, truncated};
use crate::ui::theme;

/// Height the page strip takes above the stage, in px.
pub(super) const STRIP_H: f32 = 40.0;
/// Widest a page's name grows in its tab before it is cut short, in px.
const NAME_MAX_W: f32 = 160.0;

impl SwitcherDesignerView {
    /// Show page `index` on the stage. Not an edit: nothing is saved.
    pub(super) fn show_page(&mut self, index: usize, cx: &mut Context<Self>) {
        self.model.show_page(index);
        self.refresh_motion();
        cx.notify();
    }

    /// Add a page after the others and show it.
    pub(super) fn add_page(&mut self, cx: &mut Context<Self>) {
        let name = first_free_page_name(self.model.page_names(), default_page_name);
        let added = self.model.add_page(name);
        self.finish_page_change(added, cx);
    }

    /// Copy page `index` right after itself and show the copy.
    fn duplicate_page(&mut self, index: usize, cx: &mut Context<Self>) {
        let titles = self.model.page_titles();
        let title = page_name(index, &titles);
        let name: String = unique_copy_name(&title, self.model.page_names(), |base| {
            tr!("switcher_designer.page_copy_name", name => base).to_string()
        })
        .chars()
        .take(MAX_NAME_CHARS)
        .collect();
        let done = self.model.duplicate_page(index, name);
        self.finish_page_change(done, cx);
    }

    /// Move page `index` one place towards the front or the back.
    fn nudge_page(&mut self, index: usize, towards_front: bool, cx: &mut Context<Self>) {
        let to = if towards_front {
            index.saturating_sub(1)
        } else {
            index + 1
        };
        let done = self.model.move_page(index, to);
        self.finish_page_change(done, cx);
    }

    /// Delete page `index`, which is not the first.
    fn delete_page(&mut self, index: usize, cx: &mut Context<Self>) {
        let done = self.model.remove_page(index);
        self.finish_page_change(done, cx);
    }

    /// Rename page `index` to `text`. Returns whether the name was accepted.
    fn rename_page_to(&mut self, index: usize, text: &str, cx: &mut Context<Self>) -> bool {
        let done = self.model.rename_page(index, text.trim().to_owned());
        let accepted = done.is_ok();
        self.finish_page_change(done, cx);
        accepted
    }

    /// Save and redraw after a change of the page list, or say why it was refused.
    pub(super) fn finish_page_change(
        &mut self,
        done: Result<(), LayoutError>,
        cx: &mut Context<Self>,
    ) {
        match done {
            Ok(()) => {
                self.notice = None;
                self.refresh_motion();
                self.save(cx);
                cx.notify();
            }
            Err(error) => self.show_notice(error, cx),
        }
    }
}

/// The text a page shows for itself: its name, or "Main" for the first.
fn page_name(index: usize, names: &[String]) -> String {
    super::page_title(index, names.get(index).map_or("", String::as_str)).to_string()
}

/// Ask for a new name for page `index`.
fn open_rename_dialog(
    window: &mut Window,
    cx: &mut App,
    weak: WeakEntity<SwitcherDesignerView>,
    index: usize,
    current: String,
) {
    let input = cx.new(|cx| {
        let mut input =
            InputState::new(window, cx).placeholder(tr!("switcher_designer.page_name_placeholder"));
        input.set_value(current, window, cx);
        input
    });
    window.open_dialog(cx, move |dialog, window, cx| {
        input.update(cx, |input, cx| input.focus(window, cx));
        dialog
            .w(px(420.0))
            .title(tr!("switcher_designer.page_rename_title"))
            .child(control_input(&input))
            .footer(save_cancel_footer())
            .on_ok({
                let (input, weak) = (input.clone(), weak.clone());
                move |_, _, cx| {
                    let text = input.read(cx).value().to_string();
                    weak.update(cx, |this, cx| this.rename_page_to(index, &text, cx))
                        .unwrap_or(true)
                }
            })
    });
}

/// Ask before deleting page `index`; the delete button is destructive.
fn open_delete_dialog(
    window: &mut Window,
    cx: &mut App,
    weak: WeakEntity<SwitcherDesignerView>,
    index: usize,
    name: String,
) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        alert
            .title(tr!("switcher_designer.page_delete_confirm", name => name.clone()))
            .description(tr!("switcher_designer.page_delete_description"))
            .button_props(
                DialogButtonProps::default()
                    .ok_text(tr!("switcher_designer.page_delete"))
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text(tr!("common.cancel"))
                    .show_cancel(true),
            )
            .on_ok({
                let weak = weak.clone();
                move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.delete_page(index, cx));
                    true
                }
            })
    });
}

/// What a tab's context menu needs to know about its page.
#[derive(Clone)]
struct TabMenu {
    index: usize,
    name: String,
    count: usize,
}

/// The tab menu: Rename, Duplicate, Move left, Move right, Delete. The first
/// page is fixed, so it cannot be renamed, moved or deleted.
fn tab_menu(
    weak: WeakEntity<SwitcherDesignerView>,
    page: TabMenu,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |menu, _window, cx| {
        let pal = theme::palette(cx);
        let TabMenu { index, count, .. } = page;
        let first = index == 0;
        let (w_rename, w_dup, w_left, w_right, w_delete) = (
            weak.clone(),
            weak.clone(),
            weak.clone(),
            weak.clone(),
            weak.clone(),
        );
        let name = page.name.clone();
        let rename_name = page.name.clone();
        let delete_label = tr!("switcher_designer.page_delete").to_string();
        let blocked = SharedString::from(tr!("switcher_designer.page_first_fixed").to_string());
        let delete = if first {
            // A menu item has no tooltip of its own, so the disabled Delete is a
            // custom element that carries one.
            PopupMenuItem::element(move |_, _| {
                let blocked = blocked.clone();
                div()
                    .id("page-delete-blocked")
                    .w_full()
                    .text_color(pal.text_muted)
                    .child(delete_label.clone())
                    .tooltip(move |window, cx| Tooltip::new(blocked.clone()).build(window, cx))
            })
            .disabled(true)
        } else {
            PopupMenuItem::new(tr!("switcher_designer.page_delete").to_string()).on_click(
                move |_, window, cx| {
                    open_delete_dialog(window, cx, w_delete.clone(), index, name.clone());
                },
            )
        };
        menu.item(
            PopupMenuItem::new(tr!("switcher_designer.page_rename").to_string())
                .disabled(first)
                .on_click(move |_, window, cx| {
                    open_rename_dialog(window, cx, w_rename.clone(), index, rename_name.clone());
                }),
        )
        .item(
            PopupMenuItem::new(tr!("switcher_designer.page_duplicate").to_string())
                .disabled(count >= MAX_PAGES)
                .on_click(move |_, _, cx| {
                    let _ = w_dup.update(cx, |this, cx| this.duplicate_page(index, cx));
                }),
        )
        .separator()
        .item(
            PopupMenuItem::new(tr!("switcher_designer.page_move_left").to_string())
                .disabled(index <= 1)
                .on_click(move |_, _, cx| {
                    let _ = w_left.update(cx, |this, cx| this.nudge_page(index, true, cx));
                }),
        )
        .item(
            PopupMenuItem::new(tr!("switcher_designer.page_move_right").to_string())
                .disabled(first || index + 1 >= count)
                .on_click(move |_, _, cx| {
                    let _ = w_right.update(cx, |this, cx| this.nudge_page(index, false, cx));
                }),
        )
        .separator()
        .item(delete)
    }
}

/// The strip above the stage.
pub(super) fn page_strip(
    view: &SwitcherDesignerView,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let current = view.model.current_page();
    let names = view.model.page_titles();
    let weak = cx.entity().downgrade();
    // The tabs scroll sideways when they are wider than the strip; the Add
    // button sits beside that area and is never scrolled away.
    let mut tabs = h_flex()
        .id("designer-page-tabs")
        .h_full()
        .gap_2()
        .items_center()
        .flex_none();
    for index in 0..names.len() {
        let name = page_name(index, &names);
        let count = view.model.tile_count(index);
        let selected = index == current;
        let tip = SharedString::from(name.clone());
        let menu = TabMenu {
            index,
            name: name.clone(),
            count: names.len(),
        };
        tabs = tabs.child(
            h_flex()
                .id(("designer-page", index))
                .debug_selector(move || format!("designer-page-{index}"))
                .h_full()
                .px_3()
                .gap_2()
                .items_center()
                .flex_none()
                .cursor_pointer()
                .border_b_2()
                .border_color(if selected {
                    theme::accent()
                } else {
                    gpui::transparent_black()
                })
                .text_size(px(13.0))
                .text_color(if selected {
                    pal.text_primary
                } else {
                    pal.text_muted
                })
                .when(!selected, |tab| tab.hover(|s| s.bg(pal.control_hover)))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.show_page(index, cx)))
                .child(truncated(name).max_w(px(NAME_MAX_W)))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(pal.text_muted)
                        .child(count.to_string()),
                )
                .context_menu(tab_menu(weak.clone(), menu)),
        );
    }
    let add = SharedString::from(tr!("switcher_designer.page_add").to_string());
    h_flex()
        .debug_selector(|| "designer-page-strip".into())
        .w_full()
        .h(px(STRIP_H))
        .flex_none()
        .px_4()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(pal.border)
        .child(
            div()
                .debug_selector(|| "designer-page-tabs-area".into())
                .flex_1()
                .min_w_0()
                .h_full()
                .child(tabs.overflow_x_scrollbar()),
        )
        .child(
            control_button("designer-page-add")
                .debug_selector(|| "designer-page-add".into())
                .ghost()
                .w(theme::control_h())
                .icon(lucide(PLUS_ICON))
                .accessibility_label(add.clone())
                .tooltip(add)
                .disabled(names.len() >= MAX_PAGES)
                .on_click(cx.listener(|this, _, _, cx| this.add_page(cx))),
        )
}
