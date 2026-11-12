//! The app switcher: the rows of tiles drawn while the switcher button is held
//! and the mouse has moved, or left open by a tap in click mode.
//!
//! The agent decides what the card holds and which tile the pointer is on; this
//! module only places the card. The card is drawn by
//! [`openlogi_ui::switcher_card::canvas_card_pressed`], which the designer's preview also
//! uses, so the two stay identical. The card is shown at the layout's size,
//! capped at 80% of the display's usable area, and centred. A full-screen
//! layout scales up to fill that 80% instead, in a window over the whole usable
//! area with a dimmed backdrop; a click on the backdrop closes a click-mode card. A hold's card closes
//! when the agent stops sending the notice, which it does when the press ends. A
//! click-mode card stays until a tile is clicked or its Close button is pressed;
//! only then does it take a click target over each tile and a Close button.

use gpui::{
    Animation, AnimationExt as _, AnyElement, AnyWindowHandle, App, AppContext as _, Context,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement, Pixels, Render, ScrollDelta,
    ScrollWheelEvent, SharedString, Size, StatefulInteractiveElement as _, Styled, Window,
    WindowBackgroundAppearance, WindowHandle, div, prelude::FluentBuilder as _, px, svg,
};
use openlogi_core::switcher_layout::{
    Appearance, CLOSE_GLYPH, CLOSE_HIT_SLOP, CLOSE_INSET, CLOSE_SIZE, CanvasView, FullScale,
    Material, Metrics, Presentation, RowKind, SHADOW_MARGIN, ViewEntry, ViewRow, Widget, fit,
    fit_fill, logical_px,
};
use openlogi_ipc::{Notice, NoticeKind};
use openlogi_ui::action_icons::RING_CANCEL_ICON;
use openlogi_ui::switcher_card::{canvas_card_pressed, tile_corner_radius, widget_title_key};
use openlogi_ui::switcher_palette::Palette;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;
use tracing::warn;

use crate::ipc::OverlayCommand;
use crate::platform::NoticePlacement;

/// How long the card takes to fade in when its window opens.
const OPEN_FADE: Duration = Duration::from_millis(120);

/// The least time between two page steps from the wheel, so one flick of the
/// wheel turns one page.
const PAGE_STEP: Duration = Duration::from_millis(120);

/// Take the switcher out of the agent's notices. Returns the newest canvas on
/// show, if any, and the other notices.
pub(crate) fn split(notices: Vec<Notice>) -> (Option<CanvasView>, Vec<Notice>) {
    let mut shown = None;
    let mut rest = Vec::with_capacity(notices.len());
    for notice in notices {
        match notice.kind {
            NoticeKind::AppCanvas { view } => shown = Some(view),
            _ => rest.push(notice),
        }
    }
    (shown, rest)
}

/// The switcher window's view: the canvas, the scale it is drawn at, the
/// window it sits in, and the channel a click on it is sent to the agent through.
pub(crate) struct Panel {
    view: CanvasView,
    scale: f32,
    /// The window's size: the card's, or the usable area for a full-screen card.
    frame: Size<Pixels>,
    commands: UnboundedSender<OverlayCommand>,
    /// The tile under the pointer, by row id and slot, on a click-mode card.
    hovered: Option<(u16, u16)>,
    /// The tile whose button is held down. It is picked on the release over the
    /// same tile; a release elsewhere cancels the press.
    pressed: Option<(u16, u16)>,
    /// When the last wheel page step was sent; see [`PAGE_STEP`].
    page_step_at: Option<Instant>,
}

impl Render for Panel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = card_size(&self.view, self.scale);
        let mut layers: Vec<AnyElement> = Vec::new();
        if self.view.interactive {
            layers.extend(self.pick_targets(cx));
            layers.push(close_button(
                &self.commands,
                self.scale,
                &self.view.appearance,
            ));
        }
        let full = self.frame != window_size(&self.view, self.scale);
        let commands = self.commands.clone();
        let interactive = self.view.interactive;
        let wheel = cx.listener(|this, event: &ScrollWheelEvent, _, _| this.scroll_page(event));
        div()
            .size_full()
            .when(interactive, |root| root.on_scroll_wheel(wheel))
            .flex()
            .items_center()
            .justify_center()
            .when(full, |backdrop| {
                backdrop.bg(Palette::of(&self.view.appearance).backdrop).when(
                    interactive,
                    |backdrop| {
                        backdrop.on_mouse_down(MouseButton::Left, move |_, _, _| {
                            let _ = commands.send(OverlayCommand::CloseSwitcher);
                        })
                    },
                )
            })
            .child(
                div()
                    .relative()
                    .w(size.width)
                    .h(size.height)
                    // A click on the card is not a click on the backdrop behind it.
                    .when(full && interactive, |card| {
                        card.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    })
                    .child(canvas_card_pressed(
                        &self.view,
                        self.scale,
                        self.hovered,
                        self.pressed,
                        &row_title,
                        &widget_title,
                        &widget_note,
                        &page_title,
                    ))
                    .children(layers),
            )
            // A fixed id: the fade runs once per window, not on in-place updates.
            .with_animation(
                "app-switcher-open",
                Animation::new(OPEN_FADE),
                Styled::opacity,
            )
    }
}

impl Panel {
    /// A wheel turn pages the click-mode card: down is the next page, up the
    /// previous one, at most one step per [`PAGE_STEP`].
    fn scroll_page(&mut self, event: &ScrollWheelEvent) {
        let turn = match event.delta {
            ScrollDelta::Pixels(delta) => f32::from(delta.y),
            ScrollDelta::Lines(delta) => delta.y,
        };
        let count = self.view.tabs.len();
        if turn == 0.0 || count < 2 {
            return;
        }
        let now = Instant::now();
        if self
            .page_step_at
            .is_some_and(|at| now.duration_since(at) < PAGE_STEP)
        {
            return;
        }
        let current = usize::from(self.view.page);
        let next = if turn < 0.0 {
            (current + 1).min(count - 1)
        } else {
            current.saturating_sub(1)
        };
        if next == current {
            return;
        }
        let Ok(page) = u8::try_from(next) else {
            return;
        };
        self.page_step_at = Some(now);
        let _ = self.commands.send(OverlayCommand::SwitcherPage { page });
    }

    /// One click target over each tile that shows an entry, sending its row and
    /// slot to the agent. The pointer over a target is the card's hover state.
    fn pick_targets(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let scale = self.scale;
        let at = |v: u32| px(logical_px(v) * scale);
        let mut targets = Vec::new();
        for index in 0..self.view.tabs.len() {
            let Ok(page) = u8::try_from(index) else {
                continue;
            };
            // Only the part of a tab inside the strip is a target: the rest is
            // scrolled out of sight.
            let Some(rect) = self.view.tab_hit(index) else {
                continue;
            };
            let commands = self.commands.clone();
            targets.push(
                div()
                    .id(("switcher-tab", u32::from(page)))
                    .absolute()
                    .left(at(rect.x))
                    .top(at(rect.y))
                    .w(at(rect.w))
                    .h(at(rect.h))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, _, _| {
                        let _ = commands.send(OverlayCommand::SwitcherPage { page });
                    })
                    .into_any_element(),
            );
        }
        for row in &self.view.rows {
            for (index, tile) in row.tiles.iter().enumerate() {
                if matches!(tile.entry, ViewEntry::EmptySlot) {
                    continue;
                }
                let Ok(slot) = u16::try_from(index) else {
                    continue;
                };
                let key = (row.id, slot);
                targets.push(
                    div()
                        .id(("switcher-tile", u32::from(row.id) << 16 | u32::from(slot)))
                        .absolute()
                        .left(at(tile.rect.x))
                        .top(at(tile.rect.y))
                        .w(at(tile.rect.w))
                        .h(at(tile.rect.h))
                        .rounded(tile_corner_radius(
                            Palette::of(&self.view.appearance).corners,
                            logical_px(tile.rect.w) * scale,
                            logical_px(tile.rect.h) * scale,
                            scale,
                        ))
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, hovered, _, cx| {
                            if *hovered && this.hovered != Some(key) {
                                this.hovered = Some(key);
                                cx.notify();
                            } else if !*hovered && this.hovered == Some(key) {
                                this.hovered = None;
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.pressed = Some(key);
                                cx.notify();
                            }),
                        )
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if this.pressed.take() == Some(key) {
                                    let _ = this.commands.send(OverlayCommand::PickSwitcherTile {
                                        row: key.0,
                                        slot: key.1,
                                    });
                                }
                                cx.notify();
                            }),
                        )
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if this.pressed == Some(key) {
                                    this.pressed = None;
                                    cx.notify();
                                }
                            }),
                        )
                        .into_any_element(),
                );
            }
        }
        targets
    }
}

/// The Close button's tooltip: its localized label on the card's tile colour.
struct CloseTip(SharedString, Palette);

impl Render for CloseTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .bg(self.1.tile)
            .text_size(px(12.0))
            .text_color(self.1.text)
            .child(self.0.clone())
    }
}

/// The Close button of a click-mode card, in its top-right corner: a disc with
/// an ✕ glyph, centred on the tab row (its top is the density's padding, the
/// same as the tabs' top). Its click target reaches [`CLOSE_HIT_SLOP`] past the
/// disc on every side. Everything is in card points, so it scales with the card.
fn close_button(
    commands: &UnboundedSender<OverlayCommand>,
    scale: f32,
    appearance: &Appearance,
) -> AnyElement {
    let pal = Palette::of(appearance);
    let commands = commands.clone();
    let reach = logical_px(CLOSE_HIT_SLOP) * scale;
    let disc = logical_px(CLOSE_SIZE) * scale;
    let inset = logical_px(CLOSE_INSET) * scale;
    let glyph = logical_px(CLOSE_GLYPH) * scale;
    // The tab row starts at the density's padding and is as tall as the disc,
    // so the disc's top is that padding: its centre is the row's centre.
    let row_top = logical_px(Metrics::of(appearance.density).pad) * scale;
    let label = SharedString::from(rust_i18n::t!("app_switcher.close").into_owned());
    div()
        .absolute()
        .top(px(row_top - reach))
        .right(px(inset - reach))
        .size(px(disc + 2.0 * reach))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(
            div()
                .id("switcher-close-disc")
                .tooltip(move |_, cx| {
                    let text = label.clone();
                    cx.new(|_| CloseTip(text, pal)).into()
                })
                .size(px(disc))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(pal.control)
                .hover(move |style| style.bg(pal.control_hover))
                .active(move |style| style.bg(pal.control_pressed))
                .child(
                    svg()
                        .path(RING_CANCEL_ICON)
                        .size(px(glyph))
                        .flex_none()
                        .text_color(pal.control_icon),
                ),
        )
        .on_mouse_down(MouseButton::Left, move |_, _, _| {
            let _ = commands.send(OverlayCommand::CloseSwitcher);
        })
        .into_any_element()
}

/// The title of a row, in the overlay's language: the built-in rows are
/// translated, and a list shows the name the user gave it.
fn row_title(row: &ViewRow) -> SharedString {
    let key = match row.kind {
        RowKind::Windows => "app_switcher.windows",
        RowKind::Recent => "app_switcher.recent",
        RowKind::MostUsed => "app_switcher.most_used",
        RowKind::List => return SharedString::from(row.name.clone()),
    };
    SharedString::from(rust_i18n::t!(key).into_owned())
}

/// The text of a page tab: the first page has no name of its own and shows
/// "Main" in the overlay's language.
fn page_title(index: usize, name: &str) -> SharedString {
    if index == 0 && name.is_empty() {
        SharedString::from(rust_i18n::t!("app_switcher.page_main").into_owned())
    } else {
        SharedString::from(name.to_owned())
    }
}

/// The muted line of an unavailable widget tile, in the overlay's language.
fn widget_note(widget: &Widget) -> SharedString {
    let key = match widget {
        Widget::NowPlaying => "app_switcher.nothing_playing",
        _ => "app_switcher.unavailable",
    };
    SharedString::from(rust_i18n::t!(key).into_owned())
}

/// The title of a widget tile in the overlay's language; a script widget
/// shows its own.
fn widget_title(widget: &Widget) -> SharedString {
    match widget_title_key(widget) {
        Some(key) => SharedString::from(rust_i18n::t!(key).into_owned()),
        None => match widget {
            Widget::Script(script) => SharedString::from(script.title.clone()),
            _ => SharedString::default(),
        },
    }
}

fn open_windows(cx: &App) -> Vec<WindowHandle<Panel>> {
    cx.windows()
        .iter()
        .filter_map(AnyWindowHandle::downcast::<Panel>)
        .collect()
}

/// The card's own size at `scale`: the layout's size.
fn card_size(view: &CanvasView, scale: f32) -> Size<Pixels> {
    Size {
        width: px(logical_px(view.w) * scale),
        height: px(logical_px(view.h) * scale),
    }
}

/// The room around a card, on every side, at `scale`, for its drop shadow.
/// A frosted card has none: its blur would show a square around the rounded
/// corners, so it keeps the window's own edge.
fn shadow_margin(view: &CanvasView, scale: f32) -> f32 {
    match (view.presentation, view.appearance.material) {
        (Presentation::Card, Material::Frosted) | (Presentation::FullScreen, _) => 0.0,
        (Presentation::Card, _) => logical_px(SHADOW_MARGIN) * scale,
    }
}

/// The window size of `view` at `scale`: the card with its shadow margin on
/// every side. The card is centred in the window, so a card point is a window
/// point moved by the margin.
fn window_size(view: &CanvasView, scale: f32) -> Size<Pixels> {
    let card = card_size(view, scale);
    let margin = shadow_margin(view, scale) * 2.0;
    Size {
        width: card.width + px(margin),
        height: card.height + px(margin),
    }
}

/// The scale `view` is drawn at on this display and the window it sits in. A
/// card is the layout's own size, capped at 80% of the usable area; a full-screen
/// card is scaled to fill that 80% and sits in a window over the whole usable
/// area. Without a known display both fall back to the layout's own size.
fn frame_for(cx: &App, view: &CanvasView) -> (f32, Size<Pixels>) {
    let Some(usable) = crate::platform::cursor_usable(cx) else {
        return (1.0, window_size(view, 1.0));
    };
    frame_in(view, usable)
}

/// [`frame_for`] with the usable area already known.
fn frame_in(view: &CanvasView, usable: Size<Pixels>) -> (f32, Size<Pixels>) {
    let (usable_w, usable_h) = (
        f32::from(usable.width).max(1.0),
        f32::from(usable.height).max(1.0),
    );
    match view.presentation {
        Presentation::Card => {
            let scale = fit(view.w, view.h, usable_w, usable_h).scale;
            (scale, window_size(view, scale))
        }
        Presentation::FullScreen => {
            let scale = match view.full_scale {
                FullScale::Fill => fit_fill(view.w, view.h, usable_w, usable_h).scale,
                // Never larger than the layout's own size; `fit` caps at 1.
                FullScale::Natural => fit(view.w, view.h, usable_w, usable_h).scale,
            };
            (scale, usable)
        }
    }
}

/// The window's background for `view`'s material. A translucent card needs a
/// transparent window behind it. A frosted card blurs only where the card fills
/// the screen: a card's window is its bounding box, and the blur would show
/// square corners around the rounded card. Elsewhere frosted is translucent.
fn window_background(view: &CanvasView) -> WindowBackgroundAppearance {
    match (view.appearance.material, view.presentation) {
        // The card paints its own fill, and its corners and shadow sit on the
        // window: an opaque window would show a black edge around them.
        (Material::Frosted, Presentation::FullScreen) if cfg!(target_os = "macos") => {
            WindowBackgroundAppearance::Blurred
        }
        _ => WindowBackgroundAppearance::Transparent,
    }
}

/// Show `shown`, or close the switcher when it is `None` or holds no cell.
///
/// A new view of the same size updates the open window in place, so moving
/// the pointer does not close and reopen it; a view of another size replaces it.
pub(crate) fn present(
    cx: &mut App,
    shown: Option<CanvasView>,
    commands: &UnboundedSender<OverlayCommand>,
) {
    let open = open_windows(cx);
    let Some(view) = shown.filter(|view| !view.is_empty()) else {
        for handle in open {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        return;
    };
    let (scale, wanted) = frame_for(cx, &view);
    let mut reused = false;
    for handle in open {
        let same_size = handle.read(cx).is_ok_and(|panel| panel.frame == wanted);
        if same_size && !reused {
            let next = view.clone();
            reused = handle
                .update(cx, |panel, _, cx| {
                    panel.view = next;
                    panel.scale = scale;
                    panel.frame = wanted;
                    cx.notify();
                })
                .is_ok();
        } else {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }
    if reused {
        return;
    }
    // Centred like the desktop switcher; Windows keeps its taskbar-anchored spot.
    #[cfg(not(target_os = "windows"))]
    let mut placement = NoticePlacement::capture_centred(cx, wanted);
    #[cfg(target_os = "windows")]
    let mut placement = match NoticePlacement::capture(cx, wanted) {
        Ok(placement) => placement,
        Err(error) => {
            warn!(%error, "could not locate the app switcher display");
            return;
        }
    };
    let background = window_background(&view);
    let alternatives = placement
        .openings()
        .into_iter()
        .map(|mut options| {
            options.window_background = background;
            vec![options]
        })
        .collect();
    let opened = crate::platform::open_first(alternatives, |options| {
        cx.open_window(options, |_, cx| {
            cx.new(|_| Panel {
                view: view.clone(),
                scale,
                frame: wanted,
                commands: commands.clone(),
                hovered: None,
                pressed: None,
                page_step_at: None,
            })
        })
    });
    let Some(handle) = opened else {
        return;
    };
    let placed = handle
        .update(cx, |_, window, cx| {
            placement.show(window).map(|()| window.bounds_changed(cx))
        })
        .and_then(std::convert::identity);
    if let Err(error) = placed {
        warn!(%error, "could not position the app switcher window");
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        Modifiers, Point, ScrollDelta, ScrollWheelEvent, TestAppContext, TouchPhase,
        VisualTestContext, point,
    };
    use openlogi_core::switcher_layout::{
        Density, MAX_USABLE_SHARE, Presentation, SwitcherLayout, SwitcherSources,
    };
    use tokio::sync::mpsc::{self, UnboundedReceiver};

    use super::*;

    /// A card with the sample sources and a page tab strip, drawn at scale 1.
    fn sample_view(presentation: Presentation) -> CanvasView {
        let mut layout = SwitcherLayout::default_layout();
        layout.presentation = presentation;
        let names = vec![String::new(), "Work".to_owned()];
        let mut view = layout.view_page(&SwitcherSources::sample(), &names, 0);
        view.interactive = true;
        view
    }

    #[test]
    fn a_card_is_its_layout_size_when_the_screen_has_room() {
        let view = sample_view(Presentation::Card);
        let (scale, size) = frame_in(&view, Size::new(px(4000.0), px(3000.0)));
        assert!(
            (scale - 1.0).abs() < f32::EPSILON,
            "a small layout is not enlarged"
        );
        assert_eq!(size, window_size(&view, 1.0));
    }

    #[test]
    fn a_card_is_capped_at_eighty_percent_of_the_usable_area() {
        let view = sample_view(Presentation::Card);
        let usable = Size::new(px(200.0), px(200.0));
        let (scale, size) = frame_in(&view, usable);
        // The cap is on the card; its shadow margin is added on top of it.
        let margin = 2.0 * shadow_margin(&view, scale);
        assert!(f32::from(size.width) - margin <= 200.0 * MAX_USABLE_SHARE + 0.5);
        assert!(f32::from(size.height) - margin <= 200.0 * MAX_USABLE_SHARE + 0.5);
    }

    #[test]
    fn a_card_window_is_the_card_plus_the_shadow_margin_on_every_side() {
        let view = sample_view(Presentation::Card);
        let card = card_size(&view, 1.0);
        let window = window_size(&view, 1.0);
        let margin = logical_px(SHADOW_MARGIN);
        assert_eq!(window.width, card.width + px(2.0 * margin));
        assert_eq!(window.height, card.height + px(2.0 * margin));
    }

    #[test]
    fn a_frosted_card_window_has_no_margin() {
        let mut view = sample_view(Presentation::Card);
        view.appearance.material = Material::Frosted;
        assert_eq!(window_size(&view, 1.0), card_size(&view, 1.0));
    }

    #[test]
    fn a_full_screen_card_fills_the_usable_area() {
        let view = sample_view(Presentation::FullScreen);
        let usable = Size::new(px(1440.0), px(900.0));
        let (_, size) = frame_in(&view, usable);
        assert_eq!(size, usable);
    }

    fn panel(view: CanvasView, commands: UnboundedSender<OverlayCommand>) -> Panel {
        Panel {
            view,
            scale: 1.0,
            frame: Size {
                width: px(0.0),
                height: px(0.0),
            },
            commands,
            hovered: None,
            pressed: None,
            page_step_at: None,
        }
    }

    /// Open a click-mode panel in a window sized to its card, so card points
    /// are window points.
    fn open(
        cx: &mut TestAppContext,
        view: CanvasView,
    ) -> (WindowHandle<Panel>, UnboundedReceiver<OverlayCommand>) {
        open_scaled(cx, view, 1.0)
    }

    /// [`open`] with the card drawn at `scale`.
    fn open_scaled(
        cx: &mut TestAppContext,
        view: CanvasView,
        scale: f32,
    ) -> (WindowHandle<Panel>, UnboundedReceiver<OverlayCommand>) {
        let (commands, received) = mpsc::unbounded_channel();
        let size = window_size(&view, scale);
        let handle = cx.add_window(move |_, _| {
            let mut panel = panel(view, commands);
            panel.scale = scale;
            panel.frame = size;
            panel
        });
        VisualTestContext::from_window(handle.into(), cx).simulate_resize(size);
        (handle, received)
    }

    /// A card point in the window: the card sits one shadow margin in from the
    /// window's edge at scale 1.
    fn in_window(at: Point<Pixels>) -> Point<Pixels> {
        point(
            at.x + px(logical_px(SHADOW_MARGIN)),
            at.y + px(logical_px(SHADOW_MARGIN)),
        )
    }

    fn click(cx: &mut VisualTestContext, at: Point<Pixels>) {
        cx.run_until_parked();
        cx.simulate_click(at, Modifiers::default());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn clicking_a_tile_picks_its_row_and_slot(cx: &mut TestAppContext) {
        let view = sample_view(Presentation::Card);
        let row = view
            .rows
            .iter()
            .find(|row| !row.tiles.is_empty())
            .expect("the sample view has a tile");
        let (row_id, rect) = (row.id, row.tiles[0].rect);
        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let centre = point(
            px(logical_px(rect.x + rect.w / 2)),
            px(logical_px(rect.y + rect.h / 2)),
        );
        click(&mut cx, in_window(centre));
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::PickSwitcherTile { row, slot: 0 }) if row == row_id
        ));
    }

    #[gpui::test]
    fn the_close_button_sends_close(cx: &mut TestAppContext) {
        let view = sample_view(Presentation::Card);
        let width = logical_px(view.w);
        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        // The button sits 10 px in from the top-right corner and is 26 px wide.
        click(&mut cx, in_window(point(px(width - 23.0), px(23.0))));
        assert!(matches!(sent.try_recv(), Ok(OverlayCommand::CloseSwitcher)));
    }

    /// The Close button's disc centre, in window points at `scale`: the disc
    /// sits its inset in from the top-right corner of the card, centred on the
    /// tab row (which starts at the density's padding), plus the margin.
    fn close_centre(view: &CanvasView, scale: f32) -> Point<Pixels> {
        let margin = shadow_margin(view, scale);
        let inset = logical_px(CLOSE_INSET) * scale;
        let radius = logical_px(CLOSE_SIZE) * scale / 2.0;
        let pad = logical_px(Metrics::of(view.appearance.density).pad) * scale;
        let card_w = logical_px(view.w) * scale;
        point(
            px(margin + card_w - inset - radius),
            px(margin + pad + radius),
        )
    }

    #[test]
    fn the_close_disc_is_centred_on_the_tab_row_at_every_density() {
        for density in [Density::Compact, Density::Regular, Density::Roomy] {
            let mut layout = SwitcherLayout::default_layout();
            layout.presentation = Presentation::Card;
            layout.density = density;
            let mut view = layout.view_page(
                &SwitcherSources::sample(),
                &[String::new(), "Work".to_owned()],
                0,
            );
            view.appearance.density = density;
            for scale in [0.75_f32, 1.0, 1.5] {
                let tab = view.tab_hit(0).expect("the first tab is in view");
                let row_mid = shadow_margin(&view, scale) + logical_px(tab.y + tab.h / 2) * scale;
                let disc_mid = f32::from(close_centre(&view, scale).y);
                assert!(
                    (disc_mid - row_mid).abs() < 0.01,
                    "{density:?} at {scale}: disc {disc_mid} vs row {row_mid}"
                );
            }
        }
    }

    #[gpui::test]
    fn the_close_button_hits_at_every_scale(cx: &mut TestAppContext) {
        for scale in [0.75_f32, 1.0, 1.5] {
            let view = sample_view(Presentation::Card);
            let at = close_centre(&view, scale);
            let (window, mut sent) = open_scaled(cx, view, scale);
            let mut cx = VisualTestContext::from_window(window.into(), cx);
            click(&mut cx, at);
            assert!(
                matches!(sent.try_recv(), Ok(OverlayCommand::CloseSwitcher)),
                "the Close disc is a target at scale {scale}"
            );
        }
    }

    #[gpui::test]
    fn a_click_in_the_shadow_margin_hits_nothing(cx: &mut TestAppContext) {
        let view = sample_view(Presentation::Card);
        let window_width = f32::from(window_size(&view, 1.0).width);
        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        // The window's top-right corner: inside the margin, outside the card.
        let corner = point(px(window_width - 1.0), px(1.0));
        click(&mut cx, corner);
        assert!(sent.try_recv().is_err(), "the margin is not the card");
    }

    /// The first tile of the sample view and its centre in window px.
    fn first_tile_centre(view: &CanvasView) -> Point<Pixels> {
        let rect = view
            .rows
            .iter()
            .flat_map(|row| row.tiles.iter())
            .next()
            .expect("the sample view has a tile")
            .rect;
        in_window(point(
            px(logical_px(rect.x + rect.w / 2)),
            px(logical_px(rect.y + rect.h / 2)),
        ))
    }

    #[gpui::test]
    fn a_tile_is_picked_on_the_release_over_it(cx: &mut TestAppContext) {
        let view = sample_view(Presentation::Card);
        let at = first_tile_centre(&view);
        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert!(sent.try_recv().is_err(), "a press alone picks nothing");
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::PickSwitcherTile { .. })
        ));
    }

    #[gpui::test]
    fn a_press_released_off_the_tile_cancels(cx: &mut TestAppContext) {
        let view = sample_view(Presentation::Card);
        let at = first_tile_centre(&view);
        // The Close disc is off every tile: releasing there must not pick.
        let away = close_centre(&view, 1.0);
        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        cx.simulate_mouse_up(away, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert!(
            sent.try_recv().is_err(),
            "a release elsewhere cancels the press"
        );
    }

    #[gpui::test]
    fn clicking_a_tab_sends_its_page(cx: &mut TestAppContext) {
        let view = sample_view(Presentation::Card);
        let tab = view.tab_hit(1).expect("the second tab is in view");
        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let centre = point(
            px(logical_px(tab.x + tab.w / 2)),
            px(logical_px(tab.y + tab.h / 2)),
        );
        click(&mut cx, in_window(centre));
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherPage { page: 1 })
        ));
    }

    /// Six pages with long names, page `page` shown: the strip scrolls.
    fn long_view(page: u8) -> CanvasView {
        let mut layout = SwitcherLayout::default_layout();
        layout.presentation = Presentation::Card;
        let names: Vec<String> = std::iter::once(String::new())
            .chain((1..6).map(|index| format!("{index}{}", "W".repeat(31))))
            .collect();
        let mut view = layout.view_page(&SwitcherSources::sample(), &names, page);
        view.interactive = true;
        view
    }

    #[gpui::test]
    fn a_click_on_a_visible_tab_picks_that_page_after_scrolling(cx: &mut TestAppContext) {
        let view = long_view(5);
        assert!(view.tab_scroll > 0, "the strip scrolled to show page 5");
        let shown = (0..view.tabs.len())
            .rev()
            .find(|&index| view.tab_hit(index).is_some())
            .expect("a tab is in view after scrolling");
        assert!(
            shown > 0,
            "the first tab is scrolled out, the last one shown"
        );
        let clipped = shown;
        let hit = view.tab_hit(clipped).expect("the tab is in view");
        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let centre = point(
            px(logical_px(hit.x + hit.w / 2)),
            px(logical_px(hit.y + hit.h / 2)),
        );
        click(&mut cx, in_window(centre));
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherPage { page }) if usize::from(page) == clipped
        ));
    }

    #[gpui::test]
    fn a_click_where_a_tab_is_clipped_at_the_close_side_does_nothing(cx: &mut TestAppContext) {
        let view = long_view(0);
        let strip = view.tab_strip;
        let x = strip.x + strip.w + 2;
        let y = strip.y + 5;
        let covered = (0..view.tabs.len()).any(|index| {
            let left =
                i64::from(strip.x) + i64::from(view.tabs[index].x) - i64::from(view.tab_scroll);
            let right = left + i64::from(view.tabs[index].w);
            left <= i64::from(x) && i64::from(x) < right
        });
        assert!(covered, "a tab runs under the point past the strip");
        assert_eq!(
            view.tab_at(x, y),
            None,
            "the clipped part of a tab is no target"
        );
        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        click(
            &mut cx,
            in_window(point(px(logical_px(x)), px(logical_px(y)))),
        );
        assert!(
            sent.try_recv().is_err(),
            "nothing is picked by the clipped part"
        );
    }

    #[gpui::test]
    fn the_wheel_turns_one_page_per_step(cx: &mut TestAppContext) {
        let view = sample_view(Presentation::Card);
        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        let turn = ScrollWheelEvent {
            position: point(px(50.0), px(50.0)),
            delta: ScrollDelta::Lines(point(0.0, -1.0)),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
        };
        cx.simulate_event(turn.clone());
        cx.run_until_parked();
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherPage { page: 1 })
        ));
        // A second turn inside the throttle window sends nothing.
        cx.simulate_event(turn);
        cx.run_until_parked();
        assert!(sent.try_recv().is_err(), "one flick is one page");
    }

    #[test]
    fn a_natural_full_screen_card_is_never_enlarged() {
        let mut view = sample_view(Presentation::FullScreen);
        view.full_scale = FullScale::Natural;
        let usable = Size::new(px(4000.0), px(3000.0));
        let (scale, frame) = frame_in(&view, usable);
        assert!(
            scale <= 1.0 + f32::EPSILON,
            "natural keeps its own size at most"
        );
        assert_eq!(frame, usable, "the window still covers the screen");
    }

    #[test]
    fn the_window_background_follows_the_material_and_presentation() {
        let mut view = sample_view(Presentation::Card);
        view.appearance.material = Material::Solid;
        assert_eq!(
            window_background(&view),
            WindowBackgroundAppearance::Transparent
        );
        view.appearance.material = Material::Translucent;
        assert_eq!(
            window_background(&view),
            WindowBackgroundAppearance::Transparent
        );
        view.appearance.material = Material::Frosted;
        assert_eq!(
            window_background(&view),
            WindowBackgroundAppearance::Transparent
        );
        view.presentation = Presentation::FullScreen;
        let frosted_full = window_background(&view);
        let expected = if cfg!(target_os = "macos") {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Transparent
        };
        assert_eq!(frosted_full, expected);
    }
}
