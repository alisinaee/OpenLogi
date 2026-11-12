//! The designer's Profiles menu: save the current layout and pages under a
//! name, load a saved profile, rename it or delete it. Loading replaces the
//! draft as one undo step; the profiles themselves live in `config.toml`.

use gpui::{
    Anchor, App, AppContext as _, Context, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, WeakEntity, Window, div, px,
};
use gpui_component::{
    WindowExt as _,
    button::{ButtonVariant, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex,
    input::InputState,
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use openlogi_core::switcher_layout::{LayoutError, SwitcherProfile};

use super::SwitcherDesignerView;
use super::stage::lucide;
use crate::state::AppState;
use crate::ui::components::{control_button, control_input, save_cancel_footer, truncated_with_id};
use crate::ui::theme;

const PROFILES_ICON: &str = "action-icons/bookmark.svg";
/// Widest a profile's name grows in the menu before it is cut short, in px.
const NAME_MAX_W: f32 = 200.0;

impl SwitcherDesignerView {
    /// Save the current first page and the pages after it as profile `name`.
    /// Returns whether the name was accepted.
    fn save_profile(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let (first, extra) = self.model.stored();
        let done = Self::profile_op(cx, |state| state.save_switcher_profile(name, first, extra));
        self.finish_profile_op(done, cx)
    }

    /// Rename profile `old` to `new`. Returns whether the name was accepted.
    fn rename_profile(&mut self, old: &str, new: &str, cx: &mut Context<Self>) -> bool {
        let done = Self::profile_op(cx, |state| state.rename_switcher_profile(old, new));
        self.finish_profile_op(done, cx)
    }

    /// Delete profile `name`.
    fn delete_profile(&mut self, name: &str, cx: &mut Context<Self>) {
        let done = Self::profile_op(cx, |state| state.delete_switcher_profile(name));
        self.finish_profile_op(done, cx);
    }

    /// Replace the draft's pages with profile `name`, as one undo step, and save.
    fn load_profile(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(profile) = AppState::try_read(cx)
            .and_then(|state| {
                state
                    .app_settings()
                    .app_switcher_profiles
                    .iter()
                    .find(|profile| profile.name == name)
            })
            .cloned()
        else {
            return;
        };
        let done = self.model.load_pages(profile.layout, profile.pages);
        self.finish_page_change(done, cx);
    }

    /// Run a profile operation on the shared state and hand back its verdict.
    fn profile_op(
        cx: &mut Context<Self>,
        op: impl FnOnce(&mut AppState) -> Result<crate::state::StateEvents, LayoutError>,
    ) -> Result<(), LayoutError> {
        let mut verdict = Ok(());
        AppState::apply(cx, |state| match op(state) {
            Ok(events) => events,
            Err(error) => {
                verdict = Err(error);
                crate::state::StateEvents::none()
            }
        });
        verdict
    }

    /// Show why a profile operation was refused. Returns whether it went through.
    fn finish_profile_op(&mut self, done: Result<(), LayoutError>, cx: &mut Context<Self>) -> bool {
        match done {
            Ok(()) => {
                self.notice = None;
                cx.notify();
                true
            }
            Err(error) => {
                self.show_notice(error, cx);
                false
            }
        }
    }
}

/// The saved profiles, in stored order.
fn saved_profiles(cx: &App) -> Vec<SwitcherProfile> {
    AppState::try_read(cx)
        .map(|state| state.app_settings().app_switcher_profiles.clone())
        .unwrap_or_default()
}

/// The Profiles button: Save as profile…, then one item per saved profile
/// (click loads it), then Rename… and Delete… lists of the profiles.
pub(super) fn profiles_menu(cx: &mut Context<SwitcherDesignerView>) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    let label = tr!("switcher_designer.profiles").to_string();
    control_button("profiles")
        .debug_selector(|| "designer-profiles".into())
        .icon(lucide(PROFILES_ICON))
        .tooltip(label.clone())
        .label(label)
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, window, cx| {
            let profiles = saved_profiles(cx);
            let w_save = weak.clone();
            let mut menu = menu.item(
                PopupMenuItem::new(tr!("switcher_designer.profile_save").to_string()).on_click(
                    move |_, window, cx| open_name_dialog(window, cx, w_save.clone(), NameFor::New),
                ),
            );
            menu = menu.separator();
            if profiles.is_empty() {
                return menu.item(
                    PopupMenuItem::new(tr!("switcher_designer.profile_none").to_string())
                        .disabled(true),
                );
            }
            for profile in &profiles {
                let (w_load, name) = (weak.clone(), profile.name.clone());
                menu = menu.item(profile_item(
                    "profile-load",
                    profile.name.clone(),
                    move |_, cx| {
                        let _ = w_load.update(cx, |this, cx| this.load_profile(&name, cx));
                    },
                ));
            }
            menu = menu.separator();
            let names: Vec<String> = profiles.into_iter().map(|profile| profile.name).collect();
            let (w_rename, rename_names) = (weak.clone(), names.clone());
            let menu = menu.submenu(
                tr!("switcher_designer.profile_rename").to_string(),
                window,
                cx,
                move |submenu, _, _| {
                    rename_names.iter().fold(submenu, |submenu, name| {
                        let (weak, current) = (w_rename.clone(), name.clone());
                        submenu.item(profile_item(
                            "profile-rename",
                            name.clone(),
                            move |window, cx| {
                                open_name_dialog(
                                    window,
                                    cx,
                                    weak.clone(),
                                    NameFor::Rename(current.clone()),
                                );
                            },
                        ))
                    })
                },
            );
            let w_delete = weak.clone();
            menu.submenu(
                tr!("switcher_designer.profile_delete").to_string(),
                window,
                cx,
                move |submenu, _, _| {
                    names.iter().fold(submenu, |submenu, name| {
                        let (weak, current) = (w_delete.clone(), name.clone());
                        submenu.item(profile_item(
                            "profile-delete",
                            name.clone(),
                            move |window, cx| {
                                open_delete_dialog(window, cx, weak.clone(), current.clone());
                            },
                        ))
                    })
                },
            )
        })
}

/// The profile controls for the View popover, used while the Profiles menu is
/// out of the bar: save, then each saved profile with its rename and delete
/// buttons. Loading and deleting go through the same paths as the menu.
pub(super) fn profiles_section(
    weak: WeakEntity<SwitcherDesignerView>,
    cx: &App,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let profiles = saved_profiles(cx);
    let save_weak = weak.clone();
    let mut section = v_flex()
        .gap_2()
        .child(super::toolbar::section_heading(
            tr!("switcher_designer.profiles").to_string(),
            pal.text_muted,
        ))
        .child(
            control_button("profile-save-overflow")
                .ghost()
                .w_full()
                .label(tr!("switcher_designer.profile_save").to_string())
                .on_click(move |_, window, cx| {
                    open_name_dialog(window, cx, save_weak.clone(), NameFor::New);
                }),
        );
    if profiles.is_empty() {
        section = section.child(
            div()
                .text_size(px(12.0))
                .text_color(pal.text_muted)
                .child(tr!("switcher_designer.profile_none").to_string()),
        );
    }
    for (index, profile) in profiles.into_iter().enumerate() {
        let name = profile.name;
        let (weak_load, load_name) = (weak.clone(), name.clone());
        let (weak_rename, rename_name) = (weak.clone(), name.clone());
        let weak_delete = weak.clone();
        section = section.child(
            v_flex()
                .gap_1()
                .child(
                    control_button(ElementId::Name(format!("profile-load-{index}").into()))
                        .ghost()
                        .w_full()
                        .label(name.clone())
                        .on_click(move |_, _, cx| {
                            let _ =
                                weak_load.update(cx, |this, cx| this.load_profile(&load_name, cx));
                        }),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            control_button(ElementId::Name(
                                format!("profile-rename-{index}").into(),
                            ))
                            .ghost()
                            .label(tr!("switcher_designer.profile_rename").to_string())
                            .on_click(move |_, window, cx| {
                                open_name_dialog(
                                    window,
                                    cx,
                                    weak_rename.clone(),
                                    NameFor::Rename(rename_name.clone()),
                                );
                            }),
                        )
                        .child(
                            control_button(ElementId::Name(
                                format!("profile-delete-{index}").into(),
                            ))
                            .ghost()
                            .label(tr!("switcher_designer.profile_delete").to_string())
                            .on_click(move |_, window, cx| {
                                open_delete_dialog(window, cx, weak_delete.clone(), name.clone());
                            }),
                        ),
                ),
        );
    }
    section
}

/// A menu item for one profile: its name cut short when long, the whole name
/// in a tooltip.
fn profile_item(
    id: &'static str,
    name: String,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        truncated_with_id((id, 0usize), name.clone()).max_w(px(NAME_MAX_W))
    })
    .on_click(move |_, window, cx| on_click(window, cx))
}

/// What the name dialog is for.
enum NameFor {
    /// Save the current setup under a new (or replaced) name.
    New,
    /// Rename the profile with this name.
    Rename(String),
}

/// Ask for a profile name.
fn open_name_dialog(
    window: &mut Window,
    cx: &mut App,
    weak: WeakEntity<SwitcherDesignerView>,
    purpose: NameFor,
) {
    let (title, current) = match &purpose {
        NameFor::New => (tr!("switcher_designer.profile_save_title"), String::new()),
        NameFor::Rename(name) => (tr!("switcher_designer.profile_rename_title"), name.clone()),
    };
    let input = cx.new(|cx| {
        let mut input = InputState::new(window, cx)
            .placeholder(tr!("switcher_designer.profile_name_placeholder"));
        input.set_value(current, window, cx);
        input
    });
    let purpose = std::rc::Rc::new(purpose);
    window.open_dialog(cx, move |dialog, window, cx| {
        input.update(cx, |input, cx| input.focus(window, cx));
        dialog
            .w(px(420.0))
            .title(title.clone())
            .child(control_input(&input))
            .footer(save_cancel_footer())
            .on_ok({
                let (input, weak, purpose) = (input.clone(), weak.clone(), purpose.clone());
                move |_, _, cx| {
                    let text = input.read(cx).value().to_string();
                    weak.update(cx, |this, cx| match &*purpose {
                        NameFor::New => this.save_profile(&text, cx),
                        NameFor::Rename(old) => this.rename_profile(old, &text, cx),
                    })
                    .unwrap_or(true)
                }
            })
    });
}

/// Ask before deleting profile `name`; the delete button is destructive.
fn open_delete_dialog(
    window: &mut Window,
    cx: &mut App,
    weak: WeakEntity<SwitcherDesignerView>,
    name: String,
) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        alert
            .title(tr!("switcher_designer.profile_delete_confirm", name => name.clone()))
            .description(tr!("switcher_designer.profile_delete_description"))
            .button_props(
                DialogButtonProps::default()
                    .ok_text(tr!("switcher_designer.page_delete"))
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text(tr!("common.cancel"))
                    .show_cancel(true),
            )
            .on_ok({
                let (weak, name) = (weak.clone(), name.clone());
                move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.delete_profile(&name, cx));
                    true
                }
            })
    });
}
