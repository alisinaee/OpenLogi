//! The "Any mouse" page: bindings for mice OpenLogi does not identify, the
//! left + right chord, and keyboard shortcut triggers.
//!
//! The page reads a [`Snapshot`] of the stored settings and writes through
//! [`AppState`]'s commits. The action lists are the shared binding-editor rows,
//! the same ones the mouse inspector uses.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString,
    Styled as _, Subscription, Window, div, px,
};
use gpui_component::{Disableable as _, h_flex, input::InputState, switch::Switch, v_flex};
use openlogi_core::binding::{Action, Binding, ButtonId};
use openlogi_core::config::KeyTrigger;

use crate::features::binding_editor::{
    PickFn, action_rows_matching, editor_scroll_list, editor_section,
};
use crate::state::{AppState, StateEvent};
use crate::ui::action::localized_action_label;
use crate::ui::components::{control_button, control_input};
use crate::ui::theme::{self, Palette, Typography as _};
use crate::windows::{self, AuxWindow};

use super::model::{binding_from_pickers, parse_shortcut, pickers_from_binding};

/// The settings the page shows, copied out of [`AppState`] at render time.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Snapshot {
    pub enabled: bool,
    pub bindings: BTreeMap<ButtonId, Binding>,
    pub chord: Option<Action>,
    pub shortcuts: BTreeMap<KeyTrigger, Action>,
}

impl Snapshot {
    /// The page's view of the stored settings.
    fn from_state(state: &AppState) -> Self {
        let table = state.generic_mouse();
        Self {
            enabled: table.enabled,
            bindings: table.bindings.clone(),
            chord: table
                .chords
                .get(&openlogi_core::config::MouseChord::LeftRight)
                .cloned(),
            shortcuts: state.keyboard_shortcuts().clone(),
        }
    }
}

/// The three mouse buttons a row edits, in display order.
const ROWS: [(ButtonId, &str); 3] = [
    (ButtonId::MiddleClick, "generic_input.middle"),
    (ButtonId::Back, "generic_input.back"),
    (ButtonId::Forward, "generic_input.forward"),
];

/// Which action list is open. At most one is open at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Picker {
    /// The tap action of a button row.
    Tap(ButtonId),
    /// The held action of a button row.
    Held(ButtonId),
    /// The left + right chord's action.
    Chord,
    /// The action a new keyboard shortcut will run.
    ShortcutAction,
}

pub(crate) struct GenericInputView {
    appearance_obs: Option<Subscription>,
    _state_obs: Option<Subscription>,
    open: Option<Picker>,
    shortcut_input: Entity<InputState>,
    shortcut_error: Option<SharedString>,
    shortcut_action: Option<Action>,
    /// The page's settings when it is not reading [`AppState`] (tests).
    preview: Option<Snapshot>,
}

impl GenericInputView {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The app always has an AppState; a bare test window does not, and then
        // there is nothing to repaint from.
        let state_obs = AppState::try_read(cx).is_some().then(|| {
            AppState::repaint_on(cx, |event| {
                matches!(
                    event,
                    StateEvent::SettingsChanged | StateEvent::LanguageChanged
                )
            })
        });
        let shortcut_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("generic_input.shortcut_placeholder"))
        });
        Self {
            appearance_obs: None,
            _state_obs: state_obs,
            open: None,
            shortcut_input,
            shortcut_error: None,
            shortcut_action: None,
            preview: None,
        }
    }

    /// The page showing `preview` instead of the live settings. Tests use it to
    /// render a filled page without an application state.
    #[cfg(test)]
    pub(crate) fn with_preview(
        preview: Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self::new(window, cx);
        view.preview = Some(preview);
        view
    }

    fn snapshot(&self, cx: &App) -> Snapshot {
        self.preview
            .clone()
            .or_else(|| AppState::try_read(cx).map(Snapshot::from_state))
            .unwrap_or_default()
    }

    /// Apply the action a picker chose, close the picker and store the result.
    fn pick(&mut self, picker: Picker, action: Action, cx: &mut Context<Self>) {
        self.open = None;
        match picker {
            Picker::Tap(button) => {
                let snapshot = self.snapshot(cx);
                let (_, held) = pickers_from_binding(snapshot.bindings.get(&button));
                let binding = binding_from_pickers(Some(&action), held.as_ref());
                AppState::apply(cx, |state| state.commit_generic_binding(button, binding));
            }
            Picker::Held(button) => {
                let snapshot = self.snapshot(cx);
                let (tap, _) = pickers_from_binding(snapshot.bindings.get(&button));
                let binding = binding_from_pickers(tap.as_ref(), Some(&action));
                AppState::apply(cx, |state| state.commit_generic_binding(button, binding));
            }
            Picker::Chord => {
                AppState::apply(cx, |state| state.commit_generic_chord(Some(action)));
            }
            Picker::ShortcutAction => self.shortcut_action = Some(action),
        }
        cx.notify();
    }

    /// Remove a button's tap action, or only its held one.
    fn clear_button(&mut self, button: ButtonId, cx: &mut Context<Self>) {
        self.open = None;
        AppState::apply(cx, |state| state.commit_generic_binding(button, None));
        cx.notify();
    }

    fn toggle(&mut self, picker: Picker, cx: &mut Context<Self>) {
        self.open = if self.open == Some(picker) {
            None
        } else {
            Some(picker)
        };
        cx.notify();
    }

    /// Store the typed shortcut with the chosen action, or show why it cannot be.
    fn add_shortcut(&mut self, cx: &mut Context<Self>) {
        let text = self.shortcut_input.read(cx).value().to_string();
        match parse_shortcut(&text) {
            Err(error) => {
                self.shortcut_error = Some(error.to_string().into());
            }
            Ok(_) if self.shortcut_action.is_none() => {
                self.shortcut_error = Some(tr!("generic_input.choose_action"));
            }
            Ok(trigger) => {
                let action = self.shortcut_action.take();
                self.shortcut_error = None;
                AppState::apply(cx, |state| state.commit_keyboard_shortcut(trigger, action));
            }
        }
        cx.notify();
    }

    fn remove_shortcut(trigger: KeyTrigger, cx: &mut App) {
        AppState::apply(cx, |state| state.commit_keyboard_shortcut(trigger, None));
    }

    /// The shared action list for `picker`, with a clear control that removes
    /// the picker's action.
    fn picker_list(
        picker: Picker,
        current: Option<&Action>,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity();
        let on_pick: PickFn = Rc::new(move |action, _window, cx| {
            view.update(cx, |this, cx| this.pick(picker, action, cx));
        });
        let prefix = match picker {
            Picker::Tap(_) => "generic-tap",
            Picker::Held(_) => "generic-held",
            Picker::Chord => "generic-chord",
            Picker::ShortcutAction => "generic-shortcut",
        };
        editor_scroll_list(
            prefix,
            action_rows_matching(prefix, current, "", &on_pick, pal),
        )
    }

    fn button_row(
        &self,
        button: ButtonId,
        label: SharedString,
        snapshot: &Snapshot,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (tap, held) = pickers_from_binding(snapshot.bindings.get(&button));
        let summary = match (&tap, &held) {
            (None, _) => tr!("generic_input.not_set"),
            (Some(tap), None) => localized_action_label(tap),
            (Some(tap), Some(held)) => format!(
                "{} · {}",
                localized_action_label(tap),
                tr!("generic_input.held_suffix", action => localized_action_label(held).to_string())
            )
            .into(),
        };
        let id = button.config_name().into_owned();
        let tap_open = self.open == Some(Picker::Tap(button));
        let held_open = self.open == Some(Picker::Held(button));
        let mut row = v_flex().gap_1().child(
            h_flex()
                .gap_2()
                .child(div().flex_1().text_body().child(label))
                .child(
                    div()
                        .text_color(pal.text_muted)
                        .text_caption()
                        .child(summary),
                )
                .child(
                    control_button(SharedString::from(format!("generic-change-{id}")))
                        .compact()
                        .label(tr!("generic_input.change"))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.toggle(Picker::Tap(button), cx)),
                        ),
                )
                .child(
                    control_button(SharedString::from(format!("generic-held-{id}")))
                        .compact()
                        .label(tr!("generic_input.when_held"))
                        .disabled(tap.is_none())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle(Picker::Held(button), cx);
                        })),
                )
                .child(
                    control_button(SharedString::from(format!("generic-clear-{id}")))
                        .compact()
                        .label(tr!("generic_input.remove"))
                        .disabled(tap.is_none())
                        .on_click(cx.listener(move |this, _, _, cx| this.clear_button(button, cx))),
                ),
        );
        if tap_open {
            row = row.child(Self::picker_list(
                Picker::Tap(button),
                tap.as_ref(),
                pal,
                cx,
            ));
        }
        if held_open {
            row = row.child(Self::picker_list(
                Picker::Held(button),
                held.as_ref(),
                pal,
                cx,
            ));
        }
        row
    }
}

impl AuxWindow for GenericInputView {
    fn set_appearance_obs(&mut self, sub: Subscription) {
        self.appearance_obs = Some(sub);
    }
}

impl GenericInputView {
    /// The on/off switch and its one-line hint.
    fn switch_row(enabled: bool, pal: Palette) -> impl IntoElement {
        h_flex()
            .gap_3()
            .child(
                v_flex()
                    .flex_1()
                    .gap_0p5()
                    .child(div().text_body().child(tr!("generic_input.switch")))
                    .child(
                        div()
                            .text_color(pal.text_muted)
                            .text_caption()
                            .child(tr!("generic_input.switch_hint")),
                    ),
            )
            .child(
                Switch::new("generic-switch")
                    .checked(enabled)
                    .accessibility_label(tr!("generic_input.switch"))
                    .on_click(move |_, _, cx| {
                        let on = !enabled;
                        AppState::apply(cx, |state| state.commit_generic_enabled(on));
                    }),
            )
    }

    /// The left + right chord row, its caveat, and its action list when open.
    fn chord_section(
        &self,
        snapshot: &Snapshot,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let chord_open = self.open == Some(Picker::Chord);
        let chord_summary = snapshot
            .chord
            .as_ref()
            .map_or_else(|| tr!("generic_input.not_set"), localized_action_label);
        let mut chord = v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().text_body().child(tr!("generic_input.chord")))
                    .child(
                        div()
                            .text_color(pal.text_muted)
                            .text_caption()
                            .child(chord_summary),
                    )
                    .child(
                        control_button("generic-change-chord")
                            .compact()
                            .label(tr!("generic_input.change"))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle(Picker::Chord, cx))),
                    ),
            )
            .child(
                div()
                    .text_color(pal.text_muted)
                    .text_caption()
                    .child(tr!("generic_input.chord_hint")),
            );
        if chord_open {
            chord = chord.child(Self::picker_list(
                Picker::Chord,
                snapshot.chord.as_ref(),
                pal,
                cx,
            ));
        }
        chord
    }

    /// The keyboard shortcut list, the add form, its error and its action list.
    fn shortcut_section(
        &self,
        snapshot: &Snapshot,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shortcut_action_label = self.shortcut_action.as_ref().map_or_else(
            || tr!("generic_input.choose_action"),
            localized_action_label,
        );
        let mut shortcuts = v_flex()
            .gap_2()
            .child(editor_section(tr!("generic_input.shortcuts"), pal))
            .children(snapshot.shortcuts.iter().map(|(trigger, action)| {
                let removed = trigger.clone();
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_body()
                            .child(SharedString::from(trigger.to_string())),
                    )
                    .child(
                        div()
                            .text_color(pal.text_muted)
                            .text_caption()
                            .child(localized_action_label(action)),
                    )
                    .child(
                        control_button(SharedString::from(format!("generic-remove-{trigger}")))
                            .compact()
                            .label(tr!("generic_input.remove"))
                            .on_click(move |_, _, cx| Self::remove_shortcut(removed.clone(), cx)),
                    )
            }))
            .child(
                div()
                    .text_color(pal.text_muted)
                    .text_caption()
                    .child(tr!("generic_input.shortcut_hint")),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .debug_selector(|| "any-mouse-shortcut-field".into())
                            .flex_1()
                            .min_w_0()
                            .child(control_input(&self.shortcut_input).cleanable(true)),
                    )
                    .child(
                        control_button("generic-shortcut-action")
                            .compact()
                            .label(shortcut_action_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle(Picker::ShortcutAction, cx);
                            })),
                    )
                    .child(
                        control_button("generic-shortcut-add")
                            .compact()
                            .label(tr!("common.add"))
                            .on_click(cx.listener(|this, _, _, cx| this.add_shortcut(cx))),
                    ),
            );
        if let Some(error) = &self.shortcut_error {
            shortcuts = shortcuts.child(
                div()
                    .text_color(pal.text_muted)
                    .text_caption()
                    .child(error.clone()),
            );
        }
        if self.open == Some(Picker::ShortcutAction) {
            shortcuts = shortcuts.child(Self::picker_list(
                Picker::ShortcutAction,
                self.shortcut_action.as_ref(),
                pal,
                cx,
            ));
        }
        shortcuts
    }
}

impl Render for GenericInputView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        theme::apply_ui_scale(window, cx);
        let pal = theme::palette(cx);
        let snapshot = self.snapshot(cx);

        let mut buttons = v_flex().gap_3();
        for (button, key) in ROWS {
            buttons = buttons.child(self.button_row(button, tr!(key), &snapshot, pal, cx));
        }

        v_flex()
            .debug_selector(|| "any-mouse-window".into())
            .size_full()
            .child(windows::aux_title_bar(tr!("generic_input.title"), cx))
            .child(
                v_flex()
                    .p_4()
                    .gap_4()
                    .child(Self::switch_row(snapshot.enabled, pal))
                    .child(buttons)
                    .child(self.chord_section(&snapshot, pal, cx))
                    .child(self.shortcut_section(&snapshot, pal, cx))
                    .min_h(px(0.))
                    .w(px(560.)),
            )
    }
}

/// Height of the "Any mouse" strip under the device gallery.
const ENTRY_H: f32 = 64.;

/// The "Any mouse" row under the device gallery: what the page is, and a button
/// that opens it. A fixed-height card strip; the caller pins it with `flex_none`.
pub(crate) fn entry(cx: &App) -> impl IntoElement {
    let pal = theme::palette(cx);
    h_flex()
        .debug_selector(|| "home-any-mouse-entry".into())
        .w_full()
        .h(px(ENTRY_H))
        .items_center()
        .gap_3()
        .px_4()
        .rounded(pal.card_radius)
        .border_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_body().truncate().child(tr!("generic_input.entry")))
                .child(
                    div()
                        .text_color(pal.text_muted)
                        .text_caption()
                        .truncate()
                        .child(tr!("generic_input.entry_hint")),
                ),
        )
        .child(
            control_button("generic-open")
                .compact()
                .label(tr!("generic_input.open"))
                .on_click(|_, _, cx| crate::windows::generic_input::open(cx)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme;
    use gpui::TestAppContext;
    use openlogi_core::binding::LongPressBinding;

    fn init(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        cx.update(theme::register_builtin_themes);
    }

    #[gpui::test]
    fn any_mouse_page_renders_with_a_default_config(cx: &mut TestAppContext) {
        init(cx);
        let (view, cx) = cx.add_window_view(GenericInputView::new);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.update(cx, |page, cx| {
            assert_eq!(page.snapshot(cx), Snapshot::default());
        });
    }

    #[gpui::test]
    fn any_mouse_page_renders_a_filled_config(cx: &mut TestAppContext) {
        init(cx);
        let preview = Snapshot {
            enabled: true,
            bindings: BTreeMap::from([
                (
                    ButtonId::MiddleClick,
                    Binding::Single(Action::PreviousDesktop),
                ),
                (
                    ButtonId::Back,
                    Binding::LongPress(LongPressBinding::new(
                        Action::PreviousDesktop,
                        Action::NextDesktop,
                    )),
                ),
            ]),
            chord: Some(Action::NextDesktop),
            shortcuts: BTreeMap::from([(
                parse_shortcut("cmd+shift+k").expect("valid shortcut"),
                Action::PreviousDesktop,
            )]),
        };
        let expected = preview.clone();
        let (view, cx) = cx
            .add_window_view(move |window, cx| GenericInputView::with_preview(preview, window, cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.update(cx, |page, cx| {
            assert_eq!(page.snapshot(cx), expected);
        });
    }

    /// The shortcut field keeps room for its placeholder in every locale the
    /// window ships, at the window's own width: the field stays at least 200 px
    /// wide beside the Action and Add buttons.
    #[gpui::test]
    fn the_shortcut_field_keeps_room_for_its_placeholder_in_every_locale(cx: &mut TestAppContext) {
        use gpui::{px, size};

        use crate::services::i18n::LOCALE_LOCK;

        let _locale = LOCALE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        init(cx);
        for locale in ["en", "de", "ru"] {
            rust_i18n::set_locale(locale);
            let (_view, cx) = cx.add_window_view(GenericInputView::new);
            cx.simulate_resize(size(px(620.), px(640.)));
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let field = cx
                .debug_bounds("any-mouse-shortcut-field")
                .expect("the shortcut field is drawn");
            assert!(
                field.size.width >= px(200.),
                "{locale}: shortcut field is {field:?}, too narrow for its placeholder"
            );
        }
        rust_i18n::set_locale("en");
    }
}
