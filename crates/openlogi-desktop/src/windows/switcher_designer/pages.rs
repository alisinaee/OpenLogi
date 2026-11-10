//! The designer's page tabs: one button per page above the stage, a button to
//! add a page, and, for a page after the first, its name box and a remove
//! button. Every change of the page list is one step of the model's shared
//! history, so undo also brings a removed page back.

use gpui::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div, px};
use gpui_component::{Disableable as _, Selectable as _, button::ButtonVariants as _, h_flex};
use openlogi_core::switcher_layout::MAX_PAGES;

use super::SwitcherDesignerView;
use crate::ui::components::{control_button, control_input};

/// Height the page strip takes above the stage, in px.
pub(super) const STRIP_H: f32 = 44.0;

impl SwitcherDesignerView {
    /// Show page `index` on the stage. Not an edit: nothing is saved.
    pub(super) fn show_page(&mut self, index: usize, cx: &mut Context<Self>) {
        self.model.show_page(index);
        self.refresh_motion();
        cx.notify();
    }

    /// Add a page after the others and show it.
    pub(super) fn add_page(&mut self, cx: &mut Context<Self>) {
        let number = self.model.page_names().len() + 1;
        let name = tr!("switcher_designer.page_default_name", number => number).to_string();
        if self.model.add_page(name).is_ok() {
            self.refresh_motion();
            self.save(cx);
            cx.notify();
        }
    }

    /// Remove the page being shown, unless it is the first.
    pub(super) fn remove_current_page(&mut self, cx: &mut Context<Self>) {
        let index = self.model.current_page();
        if self.model.remove_page(index).is_ok() {
            self.refresh_motion();
            self.save(cx);
            cx.notify();
        }
    }

    /// Fill the name box from the page being shown, once per page and name, so
    /// typing is never overwritten.
    pub(super) fn sync_page_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.model.current_page();
        let key = self
            .model
            .page_names()
            .get(index)
            .map(|name| (index, name.clone()));
        if key == self.page_sync {
            return;
        }
        let text = key
            .as_ref()
            .map(|(_, name)| name.clone())
            .unwrap_or_default();
        self.page_input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.page_sync = key;
    }

    /// Save the name box as the name of the page it was filled from. A blank
    /// or too long name is refused and the box returns to the stored name.
    pub(super) fn commit_page_name(&mut self, cx: &mut Context<Self>) {
        let Some((index, stored)) = self.page_sync.clone() else {
            return;
        };
        let text = self.page_input.read(cx).value().trim().to_owned();
        if text == stored {
            return;
        }
        if self.model.rename_page(index, text).is_ok() {
            self.save(cx);
        }
        // Refill from whatever the model holds now.
        self.page_sync = None;
        cx.notify();
    }
}

/// The strip above the stage.
pub(super) fn page_strip(
    view: &SwitcherDesignerView,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let current = view.model.current_page();
    let names = view.model.page_names();
    let mut tabs = h_flex().gap_1().items_center();
    for (index, name) in names.iter().enumerate() {
        let label: SharedString = super::page_title(index, name);
        tabs = tabs.child(
            control_button(("designer-page", index))
                .label(label)
                .selected(index == current)
                .on_click(cx.listener(move |this, _, _, cx| this.show_page(index, cx))),
        );
    }
    let mut strip = h_flex()
        .h(px(STRIP_H))
        .gap_2()
        .items_center()
        .child(tabs)
        .child(
            control_button("designer-page-add")
                .label(tr!("switcher_designer.page_add").to_string())
                .disabled(names.len() >= MAX_PAGES)
                .on_click(cx.listener(|this, _, _, cx| this.add_page(cx))),
        );
    if current > 0 {
        strip = strip
            .child(div().w(px(160.0)).child(control_input(&view.page_input)))
            .child(
                control_button("designer-page-remove")
                    .ghost()
                    .label(tr!("switcher_designer.page_remove").to_string())
                    .on_click(cx.listener(|this, _, _, cx| this.remove_current_page(cx))),
            );
    }
    strip
}
