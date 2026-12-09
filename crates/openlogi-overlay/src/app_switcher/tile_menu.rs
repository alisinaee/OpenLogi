//! The right-click menu of an app tile on a click-mode App Switcher card.
//!
//! What the menu offers comes from `openlogi_workspaces_core::menu::build`
//! (`MenuTarget::SwitcherAppTile`); this module only draws it and runs a click.
//! In pin mode a click on a placement pins or unpins it instead of applying it.

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement, Pixels, Render, SharedString, Size,
    StatefulInteractiveElement as _, Styled, Window, div, hsla, point, prelude::FluentBuilder as _,
    px, svg, white,
};
use openlogi_core::switcher_layout::SwitcherDisplayItem;
use openlogi_core::workspaces::{
    DesktopTarget, SizeTarget, TilePinnedSetup, WindowSizeKind, default_window_size_presets,
    pin_setup_in, pinned_setup_key, pinned_setups, unpin_setup_in,
};
use openlogi_ipc::SwitcherWorkspaceAction;
use openlogi_ui::switcher_palette::Palette;
use openlogi_workspaces_core::menu::{
    self as ws_menu, MenuCommand, MenuContext, MenuDisplayInfo, MenuEntry, MenuTarget,
    SwitcherAppCommand,
};
use openlogi_workspaces_core::placement::preset_to_normalized_rect;

use super::{AppContextMenu, Panel};
use crate::ipc::OverlayCommand;
use crate::text::tr;

const PIN_ICON: &str = "action-icons/pin.svg";
const STAR_ICON: &str = "action-icons/star.svg";
const MONITOR_ICON: &str = "action-icons/monitor.svg";
const MAXIMIZE_ICON: &str = "action-icons/maximize.svg";
const PLUS_ICON: &str = "action-icons/plus.svg";
const SETTINGS_ICON: &str = "action-icons/settings.svg";
const HIDE_ICON: &str = "action-icons/eye-off.svg";
const QUIT_ICON: &str = "action-icons/power.svg";
const FOLDER_ICON: &str = "action-icons/folder.svg";
const OPEN_ICON: &str = "action-icons/external-link.svg";

/// Logical width of the menu before scaling: seven size buttons a row.
const MENU_W: f32 = 254.0;
/// Logical inner padding of the menu before scaling.
const MENU_PAD: f32 = 6.0;

impl Panel {
    /// What the menu of `menu`'s app is built from: this card's displays, size
    /// presets and that app's pins.
    pub(super) fn tile_menu_context(&self, menu: &AppContextMenu) -> MenuContext {
        let displays = if self.view.displays.is_empty() {
            vec![SwitcherDisplayItem {
                uuid: "main".to_owned(),
                name: "Main Display".to_owned(),
                is_main: true,
                desktops: 1,
            }]
        } else {
            self.view.displays.clone()
        };
        MenuContext {
            displays: displays
                .iter()
                .map(|d| MenuDisplayInfo {
                    uuid: d.uuid.clone(),
                    name: d.name.clone(),
                    desktop_count: d.desktops.max(1),
                })
                .collect(),
            size_presets: if self.view.size_presets.is_empty() {
                default_window_size_presets()
            } else {
                self.view.size_presets.clone()
            },
            pinned_setups: pinned_setups(&self.view.app_pinned_setups, &menu.app_id).to_vec(),
            pin_mode: menu.pin_mode,
            ..MenuContext::default()
        }
    }

    /// Run a click on `entry`, labelled `title`. In pin mode a placement is
    /// pinned or unpinned, the card's copy of the pins follows at once and the
    /// menu stays open; otherwise its action goes to the agent and the menu
    /// closes (Pin current window setup keeps it open to show the new pin).
    pub(super) fn activate_tile_menu_entry(&mut self, entry: &MenuEntry, title: &str) {
        let Some(menu) = self.app_menu.clone() else {
            return;
        };
        if !entry.enabled {
            return;
        }
        let ctx = self.tile_menu_context(&menu);
        let action = if menu.pin_mode && entry.checked.is_some() {
            if entry.checked == Some(true) {
                let Some(setup_id) = ws_menu::switcher_entry_pin(&entry.command, &ctx) else {
                    return;
                };
                unpin_setup_in(&mut self.view.app_pinned_setups, &menu.app_id, setup_id);
                SwitcherWorkspaceAction::UnpinAppSetup {
                    app_id: menu.app_id.clone(),
                    setup_id,
                }
            } else {
                let Some(placement) =
                    ws_menu::switcher_entry_placement(&entry.command, &ctx.displays)
                else {
                    return;
                };
                let setup = TilePinnedSetup {
                    id: uuid::Uuid::new_v4(),
                    title: Some(title.to_owned()),
                    placement,
                };
                if !pin_setup_in(
                    &mut self.view.app_pinned_setups,
                    &menu.app_id,
                    setup.clone(),
                ) {
                    return;
                }
                SwitcherWorkspaceAction::PinAppSetup {
                    app_id: menu.app_id.clone(),
                    setup,
                }
            }
        } else {
            let Some(action) =
                menu_cmd_to_switcher_action(&entry.command, &menu.app_id, &ctx.pinned_setups)
            else {
                return;
            };
            if !matches!(entry.command, MenuCommand::SwitcherPinCurrent { .. }) {
                self.app_menu = None;
            }
            action
        };
        let _ = self
            .commands
            .send(OverlayCommand::SwitcherWorkspace(action));
    }

    /// Floating right-click menu of an app tile.
    pub(super) fn app_menu_layer(
        &self,
        menu: &AppContextMenu,
        palette: &Palette,
        card_size: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = self.scale;
        let s = |v: f32| px(v * scale);
        let ctx = self.tile_menu_context(menu);
        let entries = ws_menu::build(
            MenuTarget::SwitcherAppTile {
                app_key: pinned_setup_key(&menu.app_id),
            },
            &ctx,
        );
        let menu_w = s(MENU_W);

        // `menu.at` is in window space; a full-screen window centres the card.
        let card_origin = point(
            ((self.frame.width - card_size.width) / 2.0).max(px(0.0)),
            ((self.frame.height - card_size.height) / 2.0).max(px(0.0)),
        );
        let at = menu.at - card_origin;
        let est_h = s(300.0);
        let left =
            at.x.min((card_size.width - menu_w - s(8.0)).max(px(0.0)))
                .max(px(0.0));
        let top =
            at.y.min((card_size.height - est_h - s(8.0)).max(px(0.0)))
                .max(px(0.0));

        let body = self.menu_body(&entries, &ctx, palette, cx);
        let container = div()
            .debug_selector(|| "switcher-app-menu".into())
            .id("switcher-app-menu-scroll")
            .absolute()
            .left(left)
            .top(top)
            .w(menu_w)
            // Cap at the room below `top`, so a menu taller than `est_h`
            // scrolls inside the card instead of running past its bottom.
            .max_h(px(
                (f32::from(card_size.height - top) - 8.0 * scale).max(120.0 * scale)
            ))
            .overflow_y_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .p(s(MENU_PAD))
            .flex()
            .flex_col()
            .gap(s(2.0))
            .rounded(s(12.0))
            .bg(hsla(palette.card.h, palette.card.s, palette.card.l, 0.98))
            .border_1()
            .border_color(palette.tile_border)
            .shadow_lg()
            .occlude()
            .text_size(s(12.0))
            .text_color(palette.text)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.menu_header(menu, palette, cx))
            .children(body);

        // Pinned to the card's origin: an absolute layer without insets sits at
        // its static position, after the card, so the menu painted below it.
        let close = cx.listener(|this, _, _, cx| {
            this.app_menu = None;
            cx.notify();
        });
        let close_right = cx.listener(|this, _, _, cx| {
            this.app_menu = None;
            cx.notify();
        });
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(MouseButton::Left, close)
            .on_mouse_down(MouseButton::Right, close_right)
            .child(container)
            .into_any_element()
    }

    /// Everything under the header, section by section.
    fn menu_body(
        &self,
        entries: &[MenuEntry],
        ctx: &MenuContext,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let scale = self.scale;
        let mut out = Vec::new();
        let mut pins = Vec::new();
        let mut footer = Vec::new();
        let mut next = 0_usize;
        let mut id = || {
            next += 1;
            next
        };
        for entry in entries {
            match &entry.command {
                MenuCommand::Separator => {}
                MenuCommand::SwitcherApplyPin { .. } => {
                    let face = pin_face(entry, ctx, palette, scale);
                    pins.push(self.icon_button(
                        entry,
                        label_of(entry),
                        face,
                        34.0,
                        id(),
                        palette,
                        cx,
                    ));
                }
                MenuCommand::Submenu => {
                    let first = entry.children.first().map(|c| &c.command);
                    match first {
                        Some(MenuCommand::SwitcherOpenOnDisplay { .. }) => {
                            out.push(
                                section_label(&label_of(entry), palette, scale).into_any_element(),
                            );
                            for child in &entry.children {
                                out.push(self.display_row(child, id(), palette, cx));
                            }
                        }
                        Some(MenuCommand::SwitcherMoveToDesktop { .. }) => {
                            let chips = entry
                                .children
                                .iter()
                                .map(|c| {
                                    let face = div()
                                        .text_size(px(11.5 * scale))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(c.dynamic_label.clone().unwrap_or_default())
                                        .into_any_element();
                                    self.icon_button(c, label_of(c), face, 30.0, id(), palette, cx)
                                })
                                .collect();
                            out.push(
                                section_label(&label_of(entry), palette, scale).into_any_element(),
                            );
                            out.push(button_row(chips, scale).into_any_element());
                        }
                        _ => {
                            let chips = entry
                                .children
                                .iter()
                                .map(|c| {
                                    let face = size_face(c, ctx, palette, scale);
                                    self.icon_button(c, label_of(c), face, 30.0, id(), palette, cx)
                                })
                                .collect();
                            out.push(
                                section_label(&label_of(entry), palette, scale).into_any_element(),
                            );
                            out.push(button_row(chips, scale).into_any_element());
                        }
                    }
                }
                _ => {
                    let (path, color) = footer_icon(&entry.command, palette);
                    let face = icon(path, color, scale * 1.2);
                    footer.push(self.icon_button(
                        entry,
                        label_of(entry),
                        face,
                        34.0,
                        id(),
                        palette,
                        cx,
                    ));
                }
            }
        }
        if !pins.is_empty() {
            out.insert(0, button_row(pins, scale).into_any_element());
            out.insert(
                0,
                section_label(&tr("workspaces.menu.pins"), palette, scale).into_any_element(),
            );
        }
        if !footer.is_empty() {
            out.push(divider(palette, scale));
            out.push(button_row(footer, scale).into_any_element());
        }
        out
    }

    /// The app's name and the pin-mode switch.
    fn menu_header(
        &self,
        menu: &AppContextMenu,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let scale = self.scale;
        let s = |v: f32| px(v * scale);
        let on = menu.pin_mode;
        let selected = palette.tile_selected;
        let hint_text = if on {
            tr("workspaces.menu.pins_done")
        } else {
            tr("workspaces.menu.pins")
        };
        let tip = hint(hint_text.to_string(), palette, scale);
        let fg = if on { white() } else { palette.label };
        div()
            .flex()
            .flex_col()
            .gap(s(2.0))
            .child(
                div()
                    .h(s(28.0))
                    .pl(s(6.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(s(8.0))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(s(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(menu.app_name.clone()),
                    )
                    .child(
                        div()
                            .id("switcher-app-menu-pin-mode")
                            .debug_selector(|| "switcher-app-menu-pin-mode".into())
                            .size(s(26.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(s(7.0))
                            .when(on, |b| b.bg(palette.accent))
                            .cursor_pointer()
                            .hover(move |b| b.bg(selected))
                            .tooltip(tip)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(menu) = this.app_menu.as_mut() {
                                    menu.pin_mode = !menu.pin_mode;
                                }
                                cx.notify();
                            }))
                            .child(svg().path(PIN_ICON).size(s(14.0)).text_color(fg)),
                    ),
            )
            .when(on, |c| {
                c.child(
                    div()
                        .px(s(6.0))
                        .pb(s(2.0))
                        .text_size(s(10.5))
                        .text_color(palette.label)
                        .child(tr("workspaces.menu.pin_mode_hint").to_string()),
                )
            })
    }

    /// A square button drawn with `face`, `width` logical pixels wide, that
    /// shows `title` on hover and runs `entry` on click. In pin mode a pinned
    /// one is ringed in the accent colour and carries a star.
    #[expect(
        clippy::too_many_arguments,
        reason = "one button: its entry, hint, face, width, id and the render context"
    )]
    fn icon_button(
        &self,
        entry: &MenuEntry,
        title: String,
        face: AnyElement,
        width: f32,
        id: usize,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = self.scale;
        let s = |v: f32| px(v * scale);
        let pinned = entry.checked == Some(true);
        let danger = entry.danger;
        let alert = palette.alert;
        let hover_bg = if danger {
            alert.opacity(0.22)
        } else {
            palette.tile_selected
        };
        let tip = hint(title.clone(), palette, scale);
        let entry_c = entry.clone();
        div()
            .id(("switcher-app-menu-button", id))
            .relative()
            .w(s(width))
            .h(s(26.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(s(7.0))
            .border_1()
            .border_color(if pinned {
                palette.accent
            } else {
                openlogi_ui::color::neutral(0.0, 0.0)
            })
            .bg(if pinned {
                palette.accent_soft
            } else {
                palette.surface_muted
            })
            .when(!entry.enabled, |b| b.opacity(0.35))
            .when(entry.enabled, |b| {
                b.cursor_pointer()
                    .hover(move |b| b.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.activate_tile_menu_entry(&entry_c, &title);
                        cx.notify();
                    }))
            })
            .tooltip(tip)
            .child(face)
            .when(entry.checked.is_some(), |b| {
                b.child(div().absolute().top(s(-3.0)).right(s(-3.0)).child(icon(
                    STAR_ICON,
                    star_color(pinned, palette),
                    scale * 0.75,
                )))
            })
            .into_any_element()
    }

    /// A display row: a click moves the app's window there, the trailing
    /// button makes it full screen there.
    fn display_row(
        &self,
        entry: &MenuEntry,
        id: usize,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = self.scale;
        let s = |v: f32| px(v * scale);
        let name = label_of(entry);
        let selected = palette.tile_selected;
        let pinned = entry.checked == Some(true);
        let tip = hint(
            format!("{}: {name}", tr("workspaces.menu.move_here")),
            palette,
            scale,
        );
        let entry_c = entry.clone();
        let title = name.clone();
        div()
            .id(("switcher-app-menu-display", id))
            .h(s(30.0))
            .pl(s(8.0))
            .pr(s(2.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(s(8.0))
            .rounded(s(7.0))
            .border_1()
            .border_color(if pinned {
                palette.accent
            } else {
                openlogi_ui::color::neutral(0.0, 0.0)
            })
            .cursor_pointer()
            .hover(move |r| r.bg(selected))
            .tooltip(tip)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.activate_tile_menu_entry(&entry_c, &title);
                cx.notify();
            }))
            .child(icon(MONITOR_ICON, palette.label, scale * 1.15))
            .child(div().flex_1().truncate().child(name.clone()))
            .when_some(entry.checked, |r, pinned| {
                r.child(icon(STAR_ICON, star_color(pinned, palette), scale * 0.85))
            })
            .when_some(entry.alt.as_deref(), |r, alt| {
                let face = icon(MAXIMIZE_ICON, palette.text, scale * 1.1);
                let title = format!("{} · {name}", label_of(alt));
                r.child(self.icon_button(alt, title, face, 30.0, 10_000 + id, palette, cx))
            })
            .into_any_element()
    }
}

/// The hover hint of a menu button.
struct MenuHint {
    text: SharedString,
    bg: Hsla,
    fg: Hsla,
    border: Hsla,
    scale: f32,
}

impl Render for MenuHint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(7.0 * self.scale))
            .py(px(3.0 * self.scale))
            .rounded(px(6.0 * self.scale))
            .bg(self.bg)
            .border_1()
            .border_color(self.border)
            .shadow_md()
            .text_size(px(11.0 * self.scale))
            .text_color(self.fg)
            .child(self.text.clone())
    }
}

/// A tooltip builder showing `text` in the menu's colours.
fn hint(
    text: String,
    palette: &Palette,
    scale: f32,
) -> impl Fn(&mut Window, &mut App) -> AnyView + use<> {
    let text = SharedString::from(text);
    let (bg, fg, border) = (
        hsla(palette.card.h, palette.card.s, palette.card.l, 1.0),
        palette.text,
        palette.tile_border,
    );
    move |_, cx| {
        let text = text.clone();
        cx.new(|_| MenuHint {
            text,
            bg,
            fg,
            border,
            scale,
        })
        .into()
    }
}

/// A mini screen with the part a size puts the window in filled in.
fn size_face(entry: &MenuEntry, ctx: &MenuContext, palette: &Palette, scale: f32) -> AnyElement {
    let MenuCommand::SwitcherApplySize { preset_id, .. } = &entry.command else {
        return icon(MONITOR_ICON, palette.text, scale);
    };
    ctx.size_presets
        .iter()
        .find(|p| p.id == *preset_id)
        .map_or_else(
            || icon(MONITOR_ICON, palette.text, scale),
            |p| kind_face(&p.kind, palette, scale),
        )
}

fn kind_face(kind: &WindowSizeKind, palette: &Palette, scale: f32) -> AnyElement {
    let (w, h) = (18.0 * scale, 13.0 * scale);
    let screen = div()
        .relative()
        .w(px(w))
        .h(px(h))
        .rounded(px(2.0 * scale))
        .border_1()
        .border_color(palette.label);
    match kind {
        WindowSizeKind::NativeFullScreen => icon(MAXIMIZE_ICON, palette.text, scale * 1.1),
        WindowSizeKind::CenterKeepSize => screen
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(w * 0.45))
                    .h(px(h * 0.45))
                    .rounded(px(1.0 * scale))
                    .border_1()
                    .border_color(palette.text),
            )
            .into_any_element(),
        _ => {
            let Some(r) = preset_to_normalized_rect(kind) else {
                return screen.into_any_element();
            };
            // The inner box is the screen less its 1 px border on each side.
            let (iw, ih) = (w - 2.0, h - 2.0);
            #[expect(
                clippy::cast_possible_truncation,
                reason = "fractions of a few-pixel glyph"
            )]
            let part = div()
                .absolute()
                .left(px(r.x as f32 * iw))
                .top(px(r.y as f32 * ih))
                .w(px((r.width as f32 * iw).max(1.0)))
                .h(px((r.height as f32 * ih).max(1.0)))
                .rounded(px(1.0 * scale))
                .bg(palette.accent);
            screen.child(part).into_any_element()
        }
    }
}

/// What a pin's button shows: its size, its display, or its Desktop.
fn pin_face(entry: &MenuEntry, ctx: &MenuContext, palette: &Palette, scale: f32) -> AnyElement {
    let MenuCommand::SwitcherApplyPin { pin_id, .. } = &entry.command else {
        return icon(PIN_ICON, palette.text, scale);
    };
    let Some(pin) = ctx.pinned_setups.iter().find(|p| p.id == *pin_id) else {
        return icon(PIN_ICON, palette.text, scale);
    };
    let face = match (&pin.placement.size, pin.placement.desktop) {
        (SizeTarget::Preset(id), _) => ctx
            .size_presets
            .iter()
            .find(|p| p.id == *id)
            .map(|p| kind_face(&p.kind, palette, scale)),
        (_, DesktopTarget::Number(n)) => Some(
            div()
                .text_size(px(11.5 * scale))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(n.to_string())
                .into_any_element(),
        ),
        _ => None,
    };
    let face = face.unwrap_or_else(|| icon(MONITOR_ICON, palette.text, scale * 1.1));
    let badge = entry.key_hint.clone().unwrap_or_default();
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.0 * scale))
        .child(
            div()
                .text_size(px(9.0 * scale))
                .text_color(palette.label)
                .child(badge),
        )
        .child(face)
        .into_any_element()
}

/// The icon and colour of a footer button.
fn footer_icon(command: &MenuCommand, palette: &Palette) -> (&'static str, Hsla) {
    match command {
        MenuCommand::SwitcherApp { command, .. } => match command {
            SwitcherAppCommand::Hide => (HIDE_ICON, palette.text),
            SwitcherAppCommand::Quit => (QUIT_ICON, palette.alert),
            SwitcherAppCommand::Reveal => (FOLDER_ICON, palette.text),
            SwitcherAppCommand::Open => (OPEN_ICON, palette.text),
        },
        MenuCommand::SwitcherPinCurrent { .. } => (PLUS_ICON, palette.accent),
        MenuCommand::SwitcherEditPins { .. } => (SETTINGS_ICON, palette.text),
        _ => (PIN_ICON, palette.text),
    }
}

/// A menu entry's text in the current language.
fn label_of(entry: &MenuEntry) -> String {
    match (&entry.dynamic_label, entry.label_key.is_empty()) {
        (Some(value), true) => value.clone(),
        (Some(value), false) => {
            rust_i18n::t!(entry.label_key, number => value.as_str()).to_string()
        }
        (None, false) => tr(entry.label_key).to_string(),
        (None, true) => String::new(),
    }
}

fn star_color(pinned: bool, palette: &Palette) -> Hsla {
    if pinned {
        palette.accent
    } else {
        palette.label.opacity(0.45)
    }
}

fn icon(path: &'static str, color: Hsla, scale: f32) -> AnyElement {
    svg()
        .path(path)
        .size(px(12.0 * scale))
        .flex_none()
        .text_color(color)
        .into_any_element()
}

fn section_label(text: &str, palette: &Palette, scale: f32) -> impl IntoElement {
    div()
        .px(px(6.0 * scale))
        .pt(px(6.0 * scale))
        .pb(px(2.0 * scale))
        .text_size(px(10.0 * scale))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(palette.label)
        .child(text.to_owned())
}

fn divider(palette: &Palette, scale: f32) -> AnyElement {
    div()
        .h(px(1.0))
        .mx(px(2.0 * scale))
        .my(px(4.0 * scale))
        .bg(palette.tile_border)
        .into_any_element()
}

fn button_row(buttons: Vec<AnyElement>, scale: f32) -> impl IntoElement {
    div()
        .px(px(2.0 * scale))
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(4.0 * scale))
        .children(buttons)
}

/// The agent action a click on `cmd` runs outside pin mode.
pub(super) fn menu_cmd_to_switcher_action(
    cmd: &MenuCommand,
    app_id: &str,
    pinned_setups: &[TilePinnedSetup],
) -> Option<SwitcherWorkspaceAction> {
    let app_id = app_id.to_owned();
    match cmd {
        MenuCommand::SwitcherApplyPin { pin_id, .. } => {
            let pin = pinned_setups.iter().find(|p| p.id == *pin_id)?;
            Some(SwitcherWorkspaceAction::ApplyAppPlacement {
                app_id,
                window_id: None,
                placement: pin.placement.clone(),
            })
        }
        MenuCommand::SwitcherPinCurrent { .. } => {
            Some(SwitcherWorkspaceAction::PinCurrentAppSetup { app_id })
        }
        MenuCommand::SwitcherApplySize { .. } | MenuCommand::SwitcherMoveToDesktop { .. } => {
            Some(SwitcherWorkspaceAction::ApplyAppPlacement {
                placement: ws_menu::switcher_entry_placement(cmd, &[])?,
                app_id,
                window_id: None,
            })
        }
        MenuCommand::SwitcherOpenOnDisplay {
            display_uuid,
            full_screen,
            ..
        } => Some(SwitcherWorkspaceAction::OpenAppOnDisplay {
            app_id,
            display_uuid: display_uuid.clone(),
            full_screen: *full_screen,
        }),
        MenuCommand::SwitcherEditPins { .. } => Some(SwitcherWorkspaceAction::OpenWorkspaces),
        MenuCommand::SwitcherApp { command, .. } => Some(SwitcherWorkspaceAction::App {
            app_id,
            command: *command,
        }),
        _ => None,
    }
}
