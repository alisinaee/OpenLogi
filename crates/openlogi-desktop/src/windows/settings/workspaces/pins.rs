//! The tr!("settings.workspaces.space_guard_pins_title") group: automatic placement rules for newly seen windows.
//!
//! Rules live in `WorkspaceSettings::pins`, read straight from `AppState` and
//! written back through `commit_workspace_settings`. The add row keeps its
//! inputs in a keyed entity so the draft survives re-renders.

use gpui::AppContext as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{App, Context, Entity, ParentElement as _, SharedString, Styled as _, Window, div, px};
use gpui_kit::component::{
    h_flex,
    input::InputState,
    select::{SelectItem, SelectState},
    switch::Switch,
    v_flex,
};
use openlogi_core::workspaces::{PinRule, PinTarget, WorkspaceSettings};
use uuid::Uuid;

use super::super::{
    AppState, Axis, Button, ButtonVariants as _, SettingField, SettingGroup, SettingItem,
    Sizable as _,
};
use crate::ui::components::{control_button, control_input, control_select};
use crate::ui::theme::Typography as _;

/// Number of Desktops the target select offers.
const DESKTOP_SLOTS: u32 = 16;

/// The group rendered on the Workspaces settings page.
pub(super) fn pins_group() -> SettingGroup {
    SettingGroup::new()
        .title(tr!("settings.workspaces.space_guard_pins_title"))
        .item(
            SettingItem::new(
                tr!("settings.workspaces.pins_rules"),
                SettingField::render(|_, window, cx| pins_panel(window, cx)),
            )
            .description(tr!("settings.workspaces.pins_rules_desc"))
            .layout(Axis::Vertical),
        )
}

/// One entry of the target select: `None` is tr!("workspaces.common.all_desktops"), `Some(n)` is Desktop `n`.
#[derive(Clone)]
struct TargetOption {
    desktop: Option<u32>,
    label: SharedString,
}

impl SelectItem for TargetOption {
    type Value = Option<u32>;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.desktop
    }
}

fn target_options() -> Vec<TargetOption> {
    std::iter::once(TargetOption {
        desktop: None,
        label: tr!("workspaces.common.all_desktops"),
    })
    .chain((1..=DESKTOP_SLOTS).map(|n| TargetOption {
        desktop: Some(n),
        label: tr!("workspaces.common.desktop", number => n.to_string()),
    }))
    .collect()
}

/// Inputs and target select of the add row.
pub(super) struct PinDraft {
    bundle: Entity<InputState>,
    title: Entity<InputState>,
    target: Entity<SelectState<Vec<TargetOption>>>,
}

impl PinDraft {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let bundle = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("settings.workspaces.pins_placeholder_bundle"))
        });
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("settings.workspaces.pins_placeholder_title"))
        });
        let target = cx.new(|cx| {
            SelectState::new(
                target_options(),
                Some(gpui_kit::component::IndexPath::default()),
                window,
                cx,
            )
        });
        Self {
            bundle,
            title,
            target,
        }
    }
}

fn pins_panel(window: &mut Window, cx: &mut App) -> gpui::Div {
    let draft = window.use_keyed_state("ws-pin-draft", cx, PinDraft::new);
    // Placeholders are cached on the inputs; re-stamp them so a live language change reaches them.
    let (bundle, title) = {
        let draft = draft.read(cx);
        (draft.bundle.clone(), draft.title.clone())
    };
    crate::ui::components::localize_placeholder(
        &bundle,
        tr!("settings.workspaces.pins_placeholder_bundle"),
        window,
        cx,
    );
    crate::ui::components::localize_placeholder(
        &title,
        tr!("settings.workspaces.pins_placeholder_title"),
        window,
        cx,
    );
    let pins = AppState::global(cx)
        .read(cx)
        .workspace_settings()
        .pins
        .clone();
    let pal = crate::ui::theme::palette(cx);

    let mut col = v_flex().w_full().gap_2();
    if pins.is_empty() {
        col = col.child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("settings.workspaces.pins_empty")),
        );
    } else {
        col = col.child(pin_list(&pins, cx));
    }
    col.child(add_row(&draft, cx))
}

fn pin_list(pins: &[PinRule], cx: &mut App) -> gpui::Div {
    let pal = crate::ui::theme::palette(cx);
    let mut list = v_flex()
        .w_full()
        .gap_1()
        .p_2()
        .rounded(px(8.0))
        .bg(pal.page)
        .border_1()
        .border_color(pal.border);
    for (idx, rule) in pins.iter().enumerate() {
        list = list.child(pin_row(idx, rule, cx));
    }
    list
}

fn pin_row(idx: usize, rule: &PinRule, cx: &mut App) -> gpui::Div {
    let pal = crate::ui::theme::palette(cx);
    let id = rule.id;
    h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .py_0p5()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_caption()
                        .text_color(pal.text_primary)
                        .child(rule.bundle_id.clone()),
                )
                .when_some(rule.title_contains.clone(), |col, title| {
                    col.child(
                        div()
                            .truncate()
                            .text_caption()
                            .text_color(pal.text_muted)
                            .child(tr!("settings.workspaces.pins_title_contains", title => title.clone())),
                    )
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_caption()
                .text_color(pal.text_muted)
                .child(target_label(&rule.target)),
        )
        .child(
            Switch::new(("ws-pin-on", idx))
                .checked(rule.enabled)
                .on_click(move |checked: &bool, _, cx| {
                    let enabled = *checked;
                    commit(cx, move |ws| {
                        if let Some(rule) = ws.pins.iter_mut().find(|r| r.id == id) {
                            rule.enabled = enabled;
                        }
                    });
                }),
        )
        .child(
            Button::new(("ws-pin-rm", idx))
                .ghost()
                .xsmall()
                .label("×")
                .on_click(move |_, _, cx| {
                    commit(cx, move |ws| ws.pins.retain(|r| r.id != id));
                }),
        )
}

fn add_row(draft: &Entity<PinDraft>, cx: &mut App) -> gpui::Div {
    let (bundle, title, target) = {
        let draft = draft.read(cx);
        (
            draft.bundle.clone(),
            draft.title.clone(),
            draft.target.clone(),
        )
    };
    let add_bundle = bundle.clone();
    let add_title = title.clone();
    let add_target = target.clone();
    h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(div().w(px(220.)).child(control_input(&bundle)))
        .child(div().w(px(180.)).child(control_input(&title)))
        .child(
            div()
                .w(px(150.))
                .child(control_select(&target).w(px(150.)).menu_width(px(180.))),
        )
        .child(
            control_button("ws-pin-add")
                .outline()
                .label(tr!("workspaces.common.add"))
                .on_click(move |_, window, cx| {
                    add_pin(&add_bundle, &add_title, &add_target, window, cx);
                }),
        )
}

/// Validate the add row and append a rule. An empty bundle ID adds nothing.
fn add_pin(
    bundle: &Entity<InputState>,
    title: &Entity<InputState>,
    target: &Entity<SelectState<Vec<TargetOption>>>,
    window: &mut Window,
    cx: &mut App,
) {
    let bundle_id = bundle.read(cx).value().trim().to_owned();
    if bundle_id.is_empty() {
        return;
    }
    let title_contains = title.read(cx).value().trim().to_owned();
    let target = match target.read(cx).selected_value().copied().flatten() {
        None => PinTarget::AllDesktops,
        Some(number) => PinTarget::Desktop {
            display_uuid: None,
            number,
        },
    };
    let rule = PinRule {
        id: Uuid::new_v4(),
        bundle_id,
        title_contains: (!title_contains.is_empty()).then_some(title_contains),
        target,
        enabled: true,
    };
    commit(cx, move |ws| ws.pins.push(rule));
    bundle.update(cx, |input, cx| input.set_value("", window, cx));
    title.update(cx, |input, cx| input.set_value("", window, cx));
}

fn target_label(target: &PinTarget) -> String {
    match target {
        PinTarget::AllDesktops => tr!("workspaces.common.all_desktops").to_string(),
        PinTarget::Desktop { number, .. } => {
            tr!("workspaces.common.desktop", number => number.to_string()).to_string()
        }
    }
}

fn commit(cx: &mut App, edit: impl FnOnce(&mut WorkspaceSettings)) {
    AppState::global(cx).update(cx, |state, cx| {
        state.commit_workspace_settings(edit).emit(cx);
    });
}
