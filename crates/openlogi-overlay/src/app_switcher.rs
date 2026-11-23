//! The app switcher: the rows of tiles drawn while the switcher button is held
//! and the mouse has moved, or left open by a tap in click mode.
//!
//! The agent decides what the card holds and which tile the pointer is on; this
//! module only places the card. The card is drawn by
//! [`openlogi_ui::switcher_card::canvas_card`], which the designer's preview also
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
    WindowBackgroundAppearance, WindowHandle, div, hsla,
    prelude::FluentBuilder as _, px, white,
};
use openlogi_core::switcher_layout::{
    CLOSE_INSET, CLOSE_SIZE, CanvasView, FullScale, Material, Presentation, RowKind, ViewEntry,
    ViewRow, Widget, fit, fit_fill, logical_px,
};
use openlogi_ipc::{Notice, NoticeKind};
use openlogi_ui::switcher_card::{canvas_card, tile_radius_scaled, widget_title_key};
use openlogi_ui::switcher_palette::Palette;
use std::borrow::Cow;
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

/// The backdrop of a full-screen card.
const BACKDROP: f32 = 0.45;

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
    /// When the last wheel page step was sent; see [`PAGE_STEP`].
    page_step_at: Option<Instant>,
}

impl Render for Panel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window_size(&self.view, self.scale);
        let mut layers: Vec<AnyElement> = Vec::new();
        if self.view.interactive {
            layers.extend(self.pick_targets(cx));
            layers.push(close_button(self.scale, &self.commands));
        }
        let full = self.frame != size;
        let commands = self.commands.clone();
        let interactive = self.view.interactive;
        let wheel = cx.listener(|this, event: &ScrollWheelEvent, _, _| this.scroll_page(event));
        let view = self.effective_view();
        div()
            .size_full()
            .when(interactive, |root| root.on_scroll_wheel(wheel))
            .flex()
            .items_center()
            .justify_center()
            .when(full, |backdrop| {
                backdrop.bg(hsla(0.0, 0.0, 0.0, BACKDROP)).when(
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
                    .child(canvas_card(
                        view.as_ref(),
                        self.scale,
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
    /// The view drawn by [`canvas_card`]: in click mode, pointer hover drives
    /// the card's tile selection so the hovered tile renders as selected.
    fn effective_view(&self) -> Cow<'_, CanvasView> {
        if self.view.interactive && self.hovered.is_some() {
            Cow::Owned(CanvasView {
                cursor: self.hovered,
                ..self.view.clone()
            })
        } else {
            Cow::Borrowed(&self.view)
        }
    }

    /// Update the panel in place for `next`, clearing a hover target that no
    /// longer applies on the new page or layout.
    fn apply_view(&mut self, next: CanvasView, scale: f32, wanted: Size<Pixels>) {
        if self.view.page != next.page
            || !next.interactive
            || self
                .hovered
                .is_some_and(|(row_id, slot)| !tile_is_clickable(&next, row_id, slot))
        {
            self.hovered = None;
        }
        self.view = next;
        self.scale = scale;
        self.frame = wanted;
    }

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

    /// One transparent click target over each clickable tile and page tab,
    /// tracking hover and sending clicks to the agent.
    fn pick_targets(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let scale = self.scale;
        let radius_scale = Palette::of(&self.view.appearance).radius_scale;
        let at = |v: u32| px(logical_px(v) * scale);
        let mut targets = Vec::new();
        for (index, rect) in self.view.tabs.iter().enumerate() {
            let Ok(page) = u8::try_from(index) else {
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
                if !is_clickable(&tile.entry) {
                    continue;
                }
                let Ok(slot) = u16::try_from(index) else {
                    continue;
                };
                let key = (row.id, slot);
                let commands = self.commands.clone();
                targets.push(
                    div()
                        .id(("switcher-tile", u32::from(row.id) << 16 | u32::from(slot)))
                        .absolute()
                        .left(at(tile.rect.x))
                        .top(at(tile.rect.y))
                        .w(at(tile.rect.w))
                        .h(at(tile.rect.h))
                        .rounded(tile_radius_scaled(
                            logical_px(tile.rect.w) * scale,
                            logical_px(tile.rect.h) * scale,
                            scale,
                            radius_scale,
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
                        .on_mouse_down(MouseButton::Left, move |_, _, _| {
                            let _ = commands.send(OverlayCommand::PickSwitcherTile {
                                row: key.0,
                                slot: key.1,
                            });
                        })
                        .into_any_element(),
                );
            }
        }
        targets
    }
}

/// Whether clicking `entry` does anything in click mode.
fn is_clickable(entry: &ViewEntry) -> bool {
    match entry {
        ViewEntry::EmptySlot => false,
        ViewEntry::Widget(view) => match &view.widget {
            Widget::NowPlaying | Widget::KeyboardLayout => true,
            Widget::Script(script) => !script.on_choose.is_empty(),
            Widget::Clock(_)
            | Widget::Cpu
            | Widget::Memory
            | Widget::Storage
            | Widget::Network
            | Widget::DeviceBattery => false,
        },
        ViewEntry::Window(_) | ViewEntry::App(_) | ViewEntry::Action(_) => true,
    }
}

/// Whether `(row_id, slot)` in `view` exists and is clickable.
fn tile_is_clickable(view: &CanvasView, row_id: u16, slot: u16) -> bool {
    view.rows
        .iter()
        .find(|row| row.id == row_id)
        .and_then(|row| row.tiles.get(usize::from(slot)))
        .is_some_and(|tile| is_clickable(&tile.entry))
}

/// The Close button of a click-mode card, in its top-right corner.
fn close_button(scale: f32, commands: &UnboundedSender<OverlayCommand>) -> AnyElement {
    let commands = commands.clone();
    div()
        .absolute()
        .top(px(logical_px(CLOSE_INSET) * scale))
        .right(px(logical_px(CLOSE_INSET) * scale))
        .size(px(logical_px(CLOSE_SIZE) * scale))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(hsla(0.0, 0.0, 0.0, 0.35))
        .text_size(px((13.0 * scale).max(6.0)))
        .text_color(white())
        .cursor_pointer()
        .child("✕")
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

/// The window size of `view` at `scale`.
fn window_size(view: &CanvasView, scale: f32) -> Size<Pixels> {
    Size {
        width: px(logical_px(view.w) * scale),
        height: px(logical_px(view.h) * scale),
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

/// The window's background for `view`'s material. Cards have rounded corners
/// and full-screen layouts draw a dimmed backdrop, so both need a transparent
/// window behind them; only a full-screen frosted card on macOS blurs the
/// whole window.
fn window_background(view: &CanvasView) -> WindowBackgroundAppearance {
    match (view.appearance.material, view.presentation) {
        (Material::Frosted, Presentation::FullScreen) if cfg!(target_os = "macos") => {
            WindowBackgroundAppearance::Blurred
        }
        _ => WindowBackgroundAppearance::Transparent,
    }
}

/// Show `shown`, or close the switcher when it is `None` or holds neither
/// tiles nor page tabs.
///
/// A new view of the same size, background, and display updates the open window
/// in place, so moving the pointer does not close and reopen it; otherwise the
/// window is replaced.
pub(crate) fn present(
    cx: &mut App,
    shown: Option<CanvasView>,
    commands: &UnboundedSender<OverlayCommand>,
) {
    let open = open_windows(cx);
    let Some(view) = shown.filter(|view| !view.is_empty() || !view.tabs.is_empty()) else {
        for handle in open {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        return;
    };
    let (scale, wanted) = frame_for(cx, &view);
    let background = window_background(&view);
    let here = crate::platform::cursor_display(cx);
    let mut reused = false;
    for handle in open {
        if !reused {
            let next = view.clone();
            let did_reuse = handle
                .update(cx, |panel, window, cx| {
                    // GPUI caches the window's display and refreshes it only on
                    // a bounds change, which an unchanged window never gets.
                    window.bounds_changed(cx);
                    let live = window.display(cx).map(|d| d.id());
                    let same_window = panel.frame == wanted
                        && window_background(&panel.view) == background
                        && here.is_none_or(|here| live == Some(here));
                    if !same_window {
                        return false;
                    }
                    panel.apply_view(next, scale, wanted);
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if did_reuse {
                reused = true;
                continue;
            }
        }
        let _ = handle.update(cx, |_, window, _| window.remove_window());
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
                page_step_at: None,
            })
        })
    });
    let Some(handle) = opened else {
        return;
    };
    let placed = handle
        .update(cx, |_, window, cx| {
            #[cfg(target_os = "windows")]
            let shown = placement.show(window).map(|()| window.bounds_changed(cx));
            #[cfg(not(target_os = "windows"))]
            let shown = {
                window.bounds_changed(cx);
                anyhow::Ok(())
            };
            shown
        })
        .and_then(std::convert::identity);
    if let Err(error) = placed {
        warn!(%error, "could not position the app switcher window");
        let _ = handle.update(cx, |_, window, _| window.remove_window());
        return;
    }
    #[cfg(not(target_os = "windows"))]
    cx.defer(|_| crate::platform::configure_windows());
}

/// Whether any open app switcher window is in interactive click mode.
pub(crate) fn has_interactive(cx: &App) -> bool {
    open_windows(cx)
        .into_iter()
        .any(|handle| handle.read(cx).is_ok_and(|panel| panel.view.interactive))
}

/// Dismiss any open interactive click-mode app switcher window and notify the
/// agent, leaving hold-mode cards untouched.
pub(crate) fn dismiss_interactive(cx: &mut App, commands: &UnboundedSender<OverlayCommand>) {
    let mut dismissed = false;
    for handle in open_windows(cx) {
        let removed = handle
            .update(cx, |panel, window, _| {
                if !panel.view.interactive {
                    return false;
                }
                window.remove_window();
                true
            })
            .unwrap_or(false);
        dismissed |= removed;
    }
    if dismissed {
        let _ = commands.send(OverlayCommand::CloseSwitcher);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        Modifiers, Point, ScrollDelta, ScrollWheelEvent, TestAppContext, TouchPhase,
        VisualTestContext, point,
    };
    use openlogi_core::switcher_layout::{
        ClockStyle, MAX_USABLE_SHARE, Presentation, Reading, ScriptWidget, SwitcherLayout,
        SwitcherSources, WidgetView,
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
        assert!((scale - 1.0).abs() < f32::EPSILON, "a small layout is not enlarged");
        assert_eq!(size, window_size(&view, 1.0));
    }

    #[test]
    fn a_card_is_capped_at_eighty_percent_of_the_usable_area() {
        let view = sample_view(Presentation::Card);
        let usable = Size::new(px(200.0), px(200.0));
        let (_, size) = frame_in(&view, usable);
        assert!(f32::from(size.width) <= 200.0 * MAX_USABLE_SHARE + 0.5);
        assert!(f32::from(size.height) <= 200.0 * MAX_USABLE_SHARE + 0.5);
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
            page_step_at: None,
        }
    }

    /// Open a click-mode panel in a window sized to its card at `scale`, so card
    /// coordinates multiplied by `scale` are window points.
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

    /// Open a click-mode panel in a window sized to its card, so card points
    /// are window points.
    fn open(
        cx: &mut TestAppContext,
        view: CanvasView,
    ) -> (WindowHandle<Panel>, UnboundedReceiver<OverlayCommand>) {
        open_scaled(cx, view, 1.0)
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
        click(&mut cx, centre);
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
        click(&mut cx, point(px(width - 23.0), px(23.0)));
        assert!(matches!(sent.try_recv(), Ok(OverlayCommand::CloseSwitcher)));
    }

    #[gpui::test]
    fn the_close_button_scales_with_the_card(cx: &mut TestAppContext) {
        let view = sample_view(Presentation::Card);
        let scale = 0.5;
        let width = logical_px(view.w) * scale;
        let (window, mut sent) = open_scaled(cx, view, scale);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        // At 0.5x scale the button sits 5 px in from the corner and is 13 px wide,
        // so its centre is 11.5 px from the top-right corner (outside the unscaled 23 px spot).
        click(&mut cx, point(px(width - 23.0), px(23.0)));
        assert!(
            sent.try_recv().is_err(),
            "unscaled close offset misses at 0.5x scale"
        );
        let offset = (logical_px(CLOSE_INSET) + logical_px(CLOSE_SIZE) / 2.0) * scale;
        click(&mut cx, point(px(width - offset), px(offset)));
        assert!(matches!(sent.try_recv(), Ok(OverlayCommand::CloseSwitcher)));
    }

    #[gpui::test]
    fn clicking_a_tab_sends_its_page(cx: &mut TestAppContext) {
        let view = sample_view(Presentation::Card);
        let tab = view.tabs[1];
        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let centre = point(
            px(logical_px(tab.x + tab.w / 2)),
            px(logical_px(tab.y + tab.h / 2)),
        );
        click(&mut cx, centre);
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherPage { page: 1 })
        ));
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

    #[gpui::test]
    fn empty_multipage_switcher_stays_open_while_empty_single_page_closes(cx: &mut TestAppContext) {
        let (commands, _sent) = mpsc::unbounded_channel();
        let mut empty_multipage = sample_view(Presentation::Card);
        for row in &mut empty_multipage.rows {
            row.tiles.clear();
        }
        empty_multipage.page = 1;
        assert!(empty_multipage.is_empty());
        assert!(!empty_multipage.tabs.is_empty());

        cx.update(|cx| present(cx, Some(empty_multipage.clone()), &commands));
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| open_windows(cx)).len(),
            1,
            "an empty page with tabs stays open so the user can switch pages"
        );

        let mut empty_single = empty_multipage;
        empty_single.tabs.clear();
        cx.update(|cx| present(cx, Some(empty_single), &commands));
        cx.run_until_parked();
        assert!(
            cx.update(|cx| open_windows(cx)).is_empty(),
            "an empty switcher without tabs closes"
        );
    }

    #[test]
    fn hover_is_cleared_when_switching_pages_or_losing_a_clickable_tile() {
        let (commands, _sent) = mpsc::unbounded_channel();
        let view = sample_view(Presentation::Card);
        let row_id = view
            .rows
            .iter()
            .find(|row| !row.tiles.is_empty())
            .expect("sample view has a tile")
            .id;
        let frame = window_size(&view, 1.0);
        let mut panel = panel(view.clone(), commands);
        panel.frame = frame;
        panel.hovered = Some((row_id, 0));

        // Same page with the same clickable tile keeps the hover.
        panel.apply_view(view.clone(), 1.0, frame);
        assert_eq!(panel.hovered, Some((row_id, 0)));

        // Switching to another page clears hover even if the same `(row_id, 0)` exists there.
        let mut next_page = view.clone();
        next_page.page = 1;
        panel.apply_view(next_page, 1.0, frame);
        assert_eq!(panel.hovered, None);

        // Same page where the hovered tile becomes non-clickable clears hover.
        panel.hovered = Some((row_id, 0));
        let mut readonly_tile = view;
        let row = readonly_tile
            .rows
            .iter_mut()
            .find(|row| row.id == row_id)
            .expect("row exists");
        row.tiles[0].entry = ViewEntry::Widget(WidgetView {
            widget: Widget::Clock(ClockStyle::H24),
            reading: Reading::default(),
        });
        panel.apply_view(readonly_tile, 1.0, frame);
        assert_eq!(panel.hovered, None);
    }

    #[gpui::test]
    fn read_only_widgets_have_no_click_target_while_interactive_widgets_do(
        cx: &mut TestAppContext,
    ) {
        let mut view = sample_view(Presentation::Card);
        let row = view
            .rows
            .iter_mut()
            .find(|row| row.tiles.len() >= 2)
            .expect("sample view has at least two tiles in a row");
        let row_id = row.id;
        row.tiles[0].entry = ViewEntry::Widget(WidgetView {
            widget: Widget::Clock(ClockStyle::H24),
            reading: Reading::default(),
        });
        row.tiles[1].entry = ViewEntry::Widget(WidgetView {
            widget: Widget::NowPlaying,
            reading: Reading::default(),
        });
        let clock_rect = row.tiles[0].rect;
        let playing_rect = row.tiles[1].rect;

        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);

        click(
            &mut cx,
            point(
                px(logical_px(clock_rect.x + clock_rect.w / 2)),
                px(logical_px(clock_rect.y + clock_rect.h / 2)),
            ),
        );
        assert!(
            sent.try_recv().is_err(),
            "read-only Clock widget must not emit a click command"
        );

        click(
            &mut cx,
            point(
                px(logical_px(playing_rect.x + playing_rect.w / 2)),
                px(logical_px(playing_rect.y + playing_rect.h / 2)),
            ),
        );
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::PickSwitcherTile { row, slot: 1 }) if row == row_id
        ));
    }

    #[test]
    fn clickable_entries_exclude_empty_slots_and_read_only_widgets() {
        let widget_entry = |widget: Widget| {
            ViewEntry::Widget(WidgetView {
                widget,
                reading: Reading::default(),
            })
        };
        assert!(!is_clickable(&ViewEntry::EmptySlot));
        assert!(!is_clickable(&widget_entry(Widget::Clock(ClockStyle::H24))));
        assert!(!is_clickable(&widget_entry(Widget::Cpu)));
        assert!(!is_clickable(&widget_entry(Widget::Memory)));
        assert!(!is_clickable(&widget_entry(Widget::Storage)));
        assert!(!is_clickable(&widget_entry(Widget::Network)));
        assert!(!is_clickable(&widget_entry(Widget::DeviceBattery)));
        assert!(!is_clickable(&widget_entry(Widget::Script(ScriptWidget {
            command: "date".to_owned(),
            every_s: 5,
            title: "Date".to_owned(),
            on_choose: String::new(),
        }))));

        assert!(is_clickable(&widget_entry(Widget::NowPlaying)));
        assert!(is_clickable(&widget_entry(Widget::KeyboardLayout)));
        assert!(is_clickable(&widget_entry(Widget::Script(ScriptWidget {
            command: "date".to_owned(),
            every_s: 5,
            title: "Date".to_owned(),
            on_choose: "echo hi".to_owned(),
        }))));
    }

    #[gpui::test]
    fn hovering_a_tile_drives_selected_cursor_in_click_mode(cx: &mut TestAppContext) {
        let mut view = sample_view(Presentation::Card);
        view.cursor = None;
        let row = view
            .rows
            .iter()
            .find(|row| !row.tiles.is_empty())
            .expect("the sample view has a tile");
        let (row_id, rect) = (row.id, row.tiles[0].rect);
        let (window, _sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();

        let centre = point(
            px(logical_px(rect.x + rect.w / 2)),
            px(logical_px(rect.y + rect.h / 2)),
        );
        cx.simulate_mouse_move(centre, None, Modifiers::default());
        cx.run_until_parked();

        let effective = window
            .read_with(&cx, |panel, _| panel.effective_view().cursor)
            .expect("panel is readable");
        assert_eq!(effective, Some((row_id, 0)));

        // Moving away clears hovered and restores the underlying cursor.
        cx.simulate_mouse_move(point(px(0.0), px(0.0)), None, Modifiers::default());
        cx.run_until_parked();
        let effective = window
            .read_with(&cx, |panel, _| panel.effective_view().cursor)
            .expect("panel is readable");
        assert_eq!(effective, None);
    }

    #[test]
    fn a_natural_full_screen_card_is_never_enlarged() {
        let mut view = sample_view(Presentation::FullScreen);
        view.full_scale = FullScale::Natural;
        let usable = Size::new(px(4000.0), px(3000.0));
        let (scale, frame) = frame_in(&view, usable);
        assert!(scale <= 1.0 + f32::EPSILON, "natural keeps its own size at most");
        assert_eq!(frame, usable, "the window still covers the screen");
    }

    #[test]
    fn the_window_background_follows_the_material_and_presentation() {
        let mut view = sample_view(Presentation::Card);
        view.appearance.material = Material::Solid;
        assert_eq!(window_background(&view), WindowBackgroundAppearance::Transparent);
        view.appearance.material = Material::Translucent;
        assert_eq!(window_background(&view), WindowBackgroundAppearance::Transparent);
        view.appearance.material = Material::Frosted;
        assert_eq!(window_background(&view), WindowBackgroundAppearance::Transparent);
        view.presentation = Presentation::FullScreen;
        view.appearance.material = Material::Solid;
        assert_eq!(window_background(&view), WindowBackgroundAppearance::Transparent);
        view.appearance.material = Material::Frosted;
        let frosted_full = window_background(&view);
        let expected = if cfg!(target_os = "macos") {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Transparent
        };
        assert_eq!(frosted_full, expected);
    }

    #[gpui::test]
    fn dismiss_interactive_closes_click_mode_cards_and_leaves_hold_cards(
        cx: &mut TestAppContext,
    ) {
        let (commands, mut sent) = mpsc::unbounded_channel();
        let mut hold_view = sample_view(Presentation::Card);
        hold_view.interactive = false;
        cx.update(|cx| present(cx, Some(hold_view), &commands));
        cx.run_until_parked();
        assert!(!cx.update(|cx| has_interactive(cx)));

        cx.update(|cx| dismiss_interactive(cx, &commands));
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| open_windows(cx)).len(),
            1,
            "a hold-mode card is not dismissed by click-away"
        );
        assert!(sent.try_recv().is_err());

        let click_view = sample_view(Presentation::Card);
        cx.update(|cx| present(cx, Some(click_view), &commands));
        cx.run_until_parked();
        assert!(cx.update(|cx| has_interactive(cx)));

        cx.update(|cx| dismiss_interactive(cx, &commands));
        cx.run_until_parked();
        assert!(!cx.update(|cx| has_interactive(cx)));
        assert!(cx.update(|cx| open_windows(cx)).is_empty());
        assert!(matches!(sent.try_recv(), Ok(OverlayCommand::CloseSwitcher)));
    }
}
