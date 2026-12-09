//! The designer's page tabs docked above the stage: one tab per page with its
//! name and tile count pill, double-click to rename, a visible menu trigger on
//! the active tab (plus right-click on any tab), and a button to add a page.
//! Every change of the page list is one step of the model's shared history.

use std::sync::Arc;

use gpui::{
    Anchor, App, AppContext as _, ClickEvent, Context, FontFeatures, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::component::{
    Disableable as _, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonGroup, ButtonVariant, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex,
    input::InputState,
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
};
use openlogi_core::switcher_layout::{LayoutError, MAX_PAGES};

use super::stage::{PLUS_ICON, lucide};
use super::{StageBackdrop, StageMode, SwitcherDesignerView};
use crate::ui::components::{control_button, control_input, save_cancel_footer};
use crate::ui::theme::{self, SelectableStyle as _};

/// Height the page strip takes above the stage, in px.
pub(super) const STRIP_H: f32 = 54.0;
/// Widest a page's name grows in its tab before it is cut short, in px.
const NAME_MAX_W: f32 = 210.0;

const MORE_ICON: &str = "icons/ellipsis.svg";

impl SwitcherDesignerView {
    /// Show page `index` on the stage. Not an edit: nothing is saved.
    pub(super) fn show_page(&mut self, index: usize, cx: &mut Context<Self>) {
        self.model.show_page(index);
        self.reset_motion();
        cx.notify();
    }

    /// Add a page after the others and show it.
    pub(super) fn add_page(&mut self, cx: &mut Context<Self>) {
        let number = self.model.page_names().len() + 1;
        let name = self
            .model
            .unique_name(&tr!("switcher_designer.page_default_name", number => number));
        let added = self.model.add_page(name);
        self.finish_page_change(added, cx);
    }

    /// Copy page `index` right after itself and show the copy.
    fn duplicate_page(&mut self, index: usize, cx: &mut Context<Self>) {
        let title = page_name(index, self.model.page_names());
        let name = self
            .model
            .unique_name(&tr!("switcher_designer.page_copy_name", name => title));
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

/// What a tab's context or dropdown menu needs to know about its page.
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
            PopupMenuItem::new(format!("{}…", tr!("switcher_designer.page_rename")))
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

/// One tab in the page strip: rounded pill card with name, count pill,
/// double-click rename, context menu, and a visible `⋯` menu trigger when active.
fn page_tab(
    menu: TabMenu,
    tile_count: usize,
    selected: bool,
    pal: theme::Palette,
    weak: &WeakEntity<SwitcherDesignerView>,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let index = menu.index;
    let name = menu.name.clone();
    let tip = SharedString::from(name.clone());
    let rename_weak = weak.clone();
    let rename_name = name.clone();
    let more_tip = SharedString::from(tr!("switcher_designer.page_actions").to_string());
    h_flex()
        .id(("designer-page", index))
        .h(px(38.0))
        .pl_3p5()
        .pr(if selected { px(8.0) } else { px(14.0) })
        .gap_2()
        .items_center()
        .flex_none()
        .rounded(pal.control_radius)
        .border_1()
        .border_color(if selected {
            theme::accent()
        } else {
            pal.border
        })
        .bg(if selected {
            theme::accent_tint()
        } else {
            pal.panel
        })
        .text_size(px(14.0))
        .font_weight(if selected {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if selected {
            pal.text_primary
        } else {
            pal.text_muted
        })
        .when(!selected, |tab| {
            tab.hover(|s| {
                s.bg(pal.control_hover)
                    .border_color(theme::accent().opacity(0.45))
                    .text_color(pal.text_primary)
            })
        })
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            if event.click_count() >= 2 && index > 0 {
                open_rename_dialog(window, cx, rename_weak.clone(), index, rename_name.clone());
            } else {
                this.show_page(index, cx);
            }
        }))
        .child(div().max_w(px(NAME_MAX_W)).min_w_0().truncate().child(name))
        .child(
            div()
                .px_2()
                .h(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(if selected {
                    theme::accent().opacity(0.22)
                } else {
                    pal.control
                })
                .text_size(px(11.5))
                .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                .text_color(if selected {
                    pal.text_primary
                } else {
                    pal.text_muted
                })
                .child(tile_count.to_string()),
        )
        .when(selected, |tab| {
            tab.child(
                Button::new(("designer-page-menu", index))
                    .xsmall()
                    .ghost()
                    .icon(lucide(MORE_ICON))
                    .accessibility_label(more_tip.clone())
                    .tooltip(more_tip)
                    .dropdown_menu_with_anchor(
                        Anchor::TopRight,
                        tab_menu(weak.clone(), menu.clone()),
                    ),
            )
        })
        .context_menu(tab_menu(weak.clone(), menu))
}

/// Compact `Edit | Preview` and backdrop switcher docked at the right end of
/// the workspace strip.
fn studio_controls(
    view: &SwitcherDesignerView,
    pal: theme::Palette,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let mode = view.stage_mode;
    let backdrop = view.stage_backdrop;
    let mode_group = ButtonGroup::new("stage-mode")
        .outline()
        .child(
            Button::new("stage-mode-edit")
                .xsmall()
                .label(tr!("switcher_designer.mode_edit"))
                .selected(mode == StageMode::Edit)
                .selected_segment(mode == StageMode::Edit, cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_stage_mode(StageMode::Edit, cx);
                })),
        )
        .child(
            Button::new("stage-mode-preview")
                .xsmall()
                .label(tr!("switcher_designer.mode_preview"))
                .selected(mode == StageMode::Preview)
                .selected_segment(mode == StageMode::Preview, cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_stage_mode(StageMode::Preview, cx);
                })),
        );

    let backdrops = [
        (
            StageBackdrop::Studio,
            "backdrop-studio",
            "switcher_designer.backdrop_studio",
        ),
        (
            StageBackdrop::Wallpaper,
            "backdrop-wallpaper",
            "switcher_designer.backdrop_wallpaper",
        ),
        (
            StageBackdrop::Light,
            "backdrop-light",
            "switcher_designer.backdrop_light",
        ),
    ];
    let mut backdrop_group = ButtonGroup::new("stage-backdrop").outline();
    for (kind, id, key) in backdrops {
        let selected = backdrop == kind;
        backdrop_group = backdrop_group.child(
            Button::new(id)
                .xsmall()
                .label(tr!(key))
                .selected(selected)
                .selected_segment(selected, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.stage_backdrop = kind;
                    cx.notify();
                })),
        );
    }

    h_flex()
        .flex_none()
        .gap_2()
        .items_center()
        .child(div().w(px(1.0)).h(px(18.0)).bg(pal.border))
        .child(backdrop_group)
        .child(mode_group)
}

/// The docked workspace strip above the stage: page tabs on the left, studio
/// backdrop and live Preview controls on the right.
#[expect(
    clippy::too_many_lines,
    reason = "renders custom page tabs plus built-in Clipboard and Workspaces page toggles"
)]
pub(super) fn page_strip(
    view: &SwitcherDesignerView,
    cx: &mut Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let current = view.model.current_page();
    let names = view.model.page_names();
    let weak = cx.entity().downgrade();
    let mut tabs = h_flex().h_full().gap_1().items_center();
    for index in 0..names.len() {
        let menu = TabMenu {
            index,
            name: page_name(index, names),
            count: names.len(),
        };
        tabs = tabs.child(page_tab(
            menu,
            view.model.tile_count(index),
            index == current,
            pal,
            &weak,
            cx,
        ));
    }
    let add = SharedString::from(tr!("switcher_designer.page_add").to_string());
    tabs = tabs.child(
        control_button("designer-page-add")
            .outline()
            .h(px(36.0))
            .icon(lucide(PLUS_ICON))
            .label(add.clone())
            .accessibility_label(add.clone())
            .tooltip(add)
            .disabled(names.len() >= MAX_PAGES)
            .on_click(cx.listener(|this, _, _, cx| this.add_page(cx))),
    );
    // Live-synced built-in Overlay Pages (matching Settings -> Clipboard & Settings -> Workspaces).
    let (clip_page_on, ws_page_on) =
        crate::state::AppState::try_read(cx).map_or((false, true), |s| {
            let clip = s.clipboard_settings();
            (
                clip.enabled && clip.switcher_page,
                s.workspace_settings().switcher_page,
            )
        });
    tabs = tabs
        .child(div().w(px(1.0)).h(px(18.0)).mx_1().bg(pal.border))
        .child(
            control_button("designer-builtin-clipboard")
                .h(px(32.0))
                .when(clip_page_on, Button::primary)
                .when(!clip_page_on, Button::outline)
                .label(if clip_page_on {
                    format!("✓ {}", tr!("nav.clipboard"))
                } else {
                    format!("+ {}", tr!("nav.clipboard"))
                })
                .tooltip("Toggle dedicated Clipboard page in Overlay (synced with Settings)")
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
        )
        .child(
            control_button("designer-builtin-workspaces")
                .h(px(32.0))
                .when(ws_page_on, Button::primary)
                .when(!ws_page_on, Button::outline)
                .label(if ws_page_on {
                    format!("✓ {}", tr!("nav.workspaces"))
                } else {
                    format!("+ {}", tr!("nav.workspaces"))
                })
                .tooltip("Toggle dedicated Workspaces page in Overlay (synced with Settings)")
                .on_click(|_, _, cx| {
                    crate::state::AppState::global(cx).update(cx, |state, cx| {
                        state
                            .commit_workspace_settings(|ws| {
                                ws.switcher_page = !ws.switcher_page;
                            })
                            .emit(cx);
                    });
                }),
        );
    h_flex()
        .debug_selector(|| "designer-page-strip".into())
        .w_full()
        .h(px(STRIP_H))
        .flex_none()
        .px_3()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(pal.border)
        .bg(pal.page)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_x_scrollbar()
                .child(tabs.gap_1p5()),
        )
        .child(studio_controls(view, pal, cx))
}
