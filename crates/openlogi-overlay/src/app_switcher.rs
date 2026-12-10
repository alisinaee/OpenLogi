//! The app switcher: the rows of tiles drawn while the switcher button is held
//! and the mouse has moved, or left open by a tap in click mode.
//!
//! The agent decides what the card holds and which tile the pointer is on; this
//! module only places the card. The card is drawn by
//! [`openlogi_ui::switcher_card::canvas_card`], which the designer's preview also
//! uses, so the two stay identical. The card is shown at the layout's size,
//! scaled down to fit the display's usable area, and centred. A full-screen
//! layout scales up to fill that area instead, in a window over the whole usable
//! area with a dimmed backdrop; a click on the backdrop closes a click-mode card. A hold's card closes
//! when the agent stops sending the notice, which it does when the press ends. A
//! click-mode card stays until a tile is clicked or its Close button is pressed;
//! only then does it take a click target over each tile and a Close button.

use gpui::{
    Animation, AnimationExt as _, AnyElement, AnyWindowHandle, App, AppContext as _, BoxShadow,
    Context, FocusHandle, Hsla, InteractiveElement as _, IntoElement, MouseButton, ParentElement,
    Pixels, Render, ScrollDelta, ScrollEvent, SharedString, Size, SpringAnimation, SpringConfig,
    StatefulInteractiveElement as _, Styled, TouchPhase, Window, WindowBackgroundAppearance,
    WindowHandle, div, point, prelude::FluentBuilder as _, px, svg, white,
};
use openlogi_core::switcher_layout::{
    CLIPBOARD_PAGE_HISTORY_ROW, CLIPBOARD_PAGE_PINNED_ROW, CLIPBOARD_PAGE_RECENT_ROW, CanvasView,
    ClipboardSectionMode, FullScale, MAX_EDGE_BOUNCE_PX, Material, PageAnimation, PageScrollState,
    Presentation, RowKind, ScrollInput, ScrollPhase, ScrollUnit, ViewEntry, ViewRow, Widget, fit,
    fit_fill, logical_px,
};
use openlogi_ipc::{Notice, NoticeKind, SwitcherClipboardAction, SwitcherWorkspaceAction};
use openlogi_ui::action_icons::RING_CANCEL_ICON;
use openlogi_ui::switcher_card::{
    ClipboardLabels, Selected, TileFrame, canvas_card_rows, canvas_card_shell_with_height,
    card_radius, clip_card_radius, clip_control_radius, clip_hover_fill, clip_viewport,
    clipboard_scroll, clipboard_section_layout, tile_radius_scaled, widget_own_title,
    widget_title_key,
};
use openlogi_ui::switcher_palette::Palette;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;
use tracing::{info, warn};

use crate::ipc::OverlayCommand;
use crate::platform::NoticePlacement;
use crate::text::tr;

mod tile_menu;

/// How long the card takes to fade in when its window opens.
const OPEN_FADE: Duration = Duration::from_millis(140);

/// Snappy spring driving the 3D z-index lift when hovering a tile.
const TILE_HOVER_SPRING: SpringConfig = SpringConfig::new(420.0, 30.0, 1.0);

/// Gap in logical points between outgoing and incoming pages during Spaces-style slide.
const SLIDE_GAP_PT: f32 = 22.0;
/// Maximum pre-threshold pull excursion in logical points.
const MAX_PULL_PX: f32 = 84.0;
/// Duration of the Spaces-style slide transition.
const SLIDE_DURATION: Duration = Duration::from_millis(360);
/// Duration of the crossfade transition (and Reduce Motion fallback).
const FADE_DURATION: Duration = Duration::from_millis(140);
/// Exponential smoothing time constant (seconds) for pre-threshold pull feedback.
const PULL_SMOOTH_TAU_S: f32 = 0.032;
/// Exponential smoothing time constant (seconds) for edge rubber-band spring-back.
const BOUNCE_DECAY_TAU_S: f32 = 0.065;
/// Safety timeout for an optimistic pending page turn awaiting agent reply.
const PENDING_TURN_TIMEOUT: Duration = Duration::from_millis(250);
/// The share of the usable screen height the expanded Clipboard page may take.
const CLIPBOARD_FULL_HEIGHT_SHARE: f32 = 0.8;

/// Critically damped spring curve (`zeta = 1.0`, `omega = 14.5 rad/s`),
/// normalized so it starts at `0.0` and settles at `1.0` at `duration_s`.
fn spaces_ease(elapsed_s: f32, duration_s: f32) -> f32 {
    const OMEGA: f32 = 14.5;
    if duration_s <= 0.0 || elapsed_s >= duration_s {
        return 1.0;
    }
    if elapsed_s <= 0.0 {
        return 0.0;
    }
    let raw = |t: f32| 1.0 - (1.0 + OMEGA * t) * (-OMEGA * t).exp();
    let end = raw(duration_s);
    if end <= f32::EPSILON {
        return (elapsed_s / duration_s).clamp(0.0, 1.0);
    }
    (raw(elapsed_s) / end).clamp(0.0, 1.0)
}

/// Whether a scroll-wheel event is predominantly horizontal (matches `PageScrollState`).
pub(crate) fn is_horizontal_scroll(event: &ScrollEvent) -> bool {
    let (dx, dy) = match event.delta {
        ScrollDelta::Pixels(d) => (f32::from(d.x).abs(), f32::from(d.y).abs()),
        ScrollDelta::Lines(d) => (d.x.abs(), d.y.abs()),
    };
    dx > dy * 1.4
}

/// The most of the usable area a zoomed card may fill.
const MAX_ZOOM_FILL: f32 = 1.0;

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

/// The backdrop scrim of a full-screen card in dark and light themes.
const BACKDROP_DARK: f32 = 0.50;
const BACKDROP_LIGHT: f32 = 0.28;

/// Right-click context menu opened on an app tile in the click-mode switcher.
#[derive(Clone, Debug)]
struct AppContextMenu {
    app_id: String,
    app_name: String,
    at: gpui::Point<Pixels>,
    /// A click pins or unpins a placement instead of applying it.
    pin_mode: bool,
}

struct PendingPageTurn {
    from_page: u8,
    to_page: u8,
    started_at: Instant,
    from_pull_frac: f32,
}

struct SlideTransition {
    outgoing: CanvasView,
    from_tab_pos: f32,
    from_offset_px: f32,
    dir: i8,
    started_at: Instant,
}

/// The switcher window's view: the canvas, the scale it is drawn at, the
/// window it sits in, and the channel a click on it is sent to the agent through.
pub(crate) struct Panel {
    view: CanvasView,
    scale: f32,
    /// The window's size: the card's, or the usable area for a full-screen card.
    frame: Size<Pixels>,
    commands: UnboundedSender<OverlayCommand>,
    /// Keyboard focus of a click-mode card, so number keys 1–6 reach
    /// [`Panel::trigger_hovered_pin_digit`]. GPUI sends key events only along
    /// the focused element's path.
    focus: FocusHandle,
    /// The tile under the pointer, by row id and slot, on a click-mode card.
    hovered: Option<(u16, u16)>,
    /// The tile most recently unhovered, kept above resting siblings while its
    /// lift spring settles back to rest.
    settling: Option<(u16, u16)>,
    /// The page tab under the pointer on a click-mode card.
    hovered_tab: Option<u8>,
    /// Whether the pointer is hovering the top-right Close button.
    hovered_close: bool,
    /// Monotonic origin used to compute millisecond timestamps for [`PageScrollState`].
    epoch: Instant,
    /// Scroll-to-page threshold and momentum state machine.
    page_scroll: PageScrollState,
    /// Target normalized pre-threshold pull offset (`-1.0..=1.0`).
    pull_frac: f32,
    /// Exponentially smoothed pull offset currently rendered.
    visual_pull_frac: f32,
    /// Target boundary rubber-band offset in logical points.
    edge_bounce_px: f32,
    /// Exponentially smoothed rubber-band offset currently rendered.
    visual_bounce_px: f32,
    /// Last render timestamp for frame-rate-independent damping.
    last_frame_at: Instant,
    /// Optimistic page turn started immediately on threshold commit before IPC replies.
    pending_page_turn: Option<PendingPageTurn>,
    /// Active outgoing-to-incoming page transition.
    slide: Option<SlideTransition>,
    /// Timestamp when the last `SwitcherPage` command was sent (to measure IPC turnaround).
    pending_page_cmd_at: Option<Instant>,
    /// How far each Clipboard section is scrolled, by row id, in logical px.
    clip_scroll: BTreeMap<u16, f32>,
    /// The clipboard labels, rebuilt when the active locale changes.
    clipboard_labels: CachedLabels,
    /// Right-click display placement menu for an app tile, when open.
    app_menu: Option<AppContextMenu>,
    /// Selected workspace profile inspected in the Overlay's Workspaces page.
    pub(crate) ws_selected_profile: Option<uuid::Uuid>,
    /// Active Space selection per `(profile, display)` on the Overlay Workspaces page.
    pub(crate) ws_space_filter:
        BTreeMap<(uuid::Uuid, u8), crate::workspace_overlay_page::OverlaySpaceSelection>,
}

impl Panel {
    fn new_panel(
        view: CanvasView,
        scale: f32,
        frame: Size<Pixels>,
        commands: UnboundedSender<OverlayCommand>,
        focus: FocusHandle,
    ) -> Self {
        let page_scroll = PageScrollState::new(view.page_scroll);
        let now = Instant::now();
        Self {
            view,
            scale,
            frame,
            commands,
            focus,
            hovered: None,
            settling: None,
            hovered_tab: None,
            hovered_close: false,
            epoch: now,
            page_scroll,
            pull_frac: 0.0,
            visual_pull_frac: 0.0,
            edge_bounce_px: 0.0,
            visual_bounce_px: 0.0,
            last_frame_at: now,
            pending_page_turn: None,
            slide: None,
            pending_page_cmd_at: None,
            clip_scroll: BTreeMap::new(),
            clipboard_labels: CachedLabels::current(),
            app_menu: None,
            ws_selected_profile: None,
            ws_space_filter: BTreeMap::new(),
        }
    }

    pub(crate) const fn scale(&self) -> f32 {
        self.scale
    }

    pub(crate) const fn view(&self) -> &CanvasView {
        &self.view
    }

    pub(crate) fn commands(&self) -> UnboundedSender<OverlayCommand> {
        self.commands.clone()
    }

    fn trigger_hovered_pin_digit(&self, digit_1_based: usize) -> bool {
        let Some((row_id, slot)) = self.hovered else {
            return false;
        };
        let Some(tile) = self
            .view
            .rows
            .iter()
            .find(|r| r.id == row_id)
            .and_then(|r| r.tiles.get(usize::from(slot)))
        else {
            return false;
        };
        let app_id = match &tile.entry {
            ViewEntry::App(app) => &app.app.id,
            ViewEntry::Window(win) => &win.app.id,
            _ => return false,
        };
        let pins = openlogi_core::workspaces::pinned_setups(&self.view.app_pinned_setups, app_id);
        let Some(pin) = pins.get(digit_1_based.saturating_sub(1)) else {
            return false;
        };
        let _ = self.commands.send(OverlayCommand::SwitcherWorkspace(
            SwitcherWorkspaceAction::ApplyAppPlacement {
                app_id: app_id.clone(),
                window_id: None,
                placement: pin.placement.clone(),
            },
        ));
        true
    }
}

impl Render for Panel {
    #[expect(
        clippy::too_many_lines,
        reason = "composes stationary card tabs, clipped page-slide viewport, pull pill, and click layers"
    )]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.clipboard_labels.refresh();
        if let Some(reset) = self.page_scroll.tick_idle(self.now_ms()) {
            self.pull_frac = reset.visual_offset_frac;
            self.edge_bounce_px = reset.edge_bounce_px;
        }
        let dt = self.last_frame_at.elapsed().as_secs_f32().clamp(0.0, 0.05);
        self.last_frame_at = Instant::now();
        let pull_alpha = if dt > 0.0 {
            1.0 - (-dt / PULL_SMOOTH_TAU_S).exp()
        } else {
            1.0
        };
        let bounce_alpha = if dt > 0.0 {
            1.0 - (-dt / BOUNCE_DECAY_TAU_S).exp()
        } else {
            1.0
        };
        self.visual_pull_frac += (self.pull_frac - self.visual_pull_frac) * pull_alpha;
        if (self.pull_frac - self.visual_pull_frac).abs() < 0.0005 {
            self.visual_pull_frac = self.pull_frac;
        }
        self.visual_bounce_px += (self.edge_bounce_px - self.visual_bounce_px) * bounce_alpha;
        if (self.edge_bounce_px - self.visual_bounce_px).abs() < 0.05 {
            self.visual_bounce_px = self.edge_bounce_px;
        }
        if (self.pull_frac - self.visual_pull_frac).abs() > 0.0005
            || (self.edge_bounce_px - self.visual_bounce_px).abs() > 0.05
            || self.visual_pull_frac.abs() > 0.001
            || self.visual_bounce_px.abs() > 0.1
        {
            window.request_animation_frame();
        }

        let size = window_size(&self.view, self.scale);
        let palette = Palette::of(&self.view.appearance);
        let mut layers: Vec<AnyElement> = Vec::new();
        if self.view.interactive {
            layers.extend(self.pick_targets(cx));
            layers.push(self.close_button(&palette, cx));
            if let Some(menu) = self.app_menu.clone() {
                layers.push(self.app_menu_layer(&menu, &palette, size, cx));
            }
        }
        let show_backdrop = self.view.presentation == Presentation::FullScreen;
        let commands = self.commands.clone();
        let interactive = self.view.interactive;
        let wheel = cx.listener(|this, event: &ScrollEvent, _, cx| {
            this.scroll_page(event);
            cx.notify();
        });
        let effective_anim = self.active_anim();
        let duration = Self::transition_duration(effective_anim);
        let duration_s = duration.as_secs_f32();
        let mut slide_progress: Option<f32> = None;
        let mut slide_finished = false;
        if let Some(slide) = self.slide.as_ref() {
            let elapsed = slide.started_at.elapsed();
            if elapsed < duration {
                window.request_animation_frame();
                slide_progress = Some(spaces_ease(elapsed.as_secs_f32(), duration_s));
            } else {
                self.slide = None;
                slide_finished = true;
            }
        }
        let mut pending_progress: Option<f32> = None;
        if self.slide.is_none()
            && let Some(pending) = self.pending_page_turn.as_ref()
        {
            let elapsed = pending.started_at.elapsed();
            if elapsed < PENDING_TURN_TIMEOUT {
                window.request_animation_frame();
                pending_progress = Some(spaces_ease(elapsed.as_secs_f32(), duration_s));
            } else {
                self.pending_page_turn = None;
            }
        }

        let cur_page_f = f32::from(self.view.page);
        let (tab_delta_tabs, card_h_px) =
            if let (Some(slide), Some(eased)) = (self.slide.as_ref(), slide_progress) {
                let delta = if effective_anim == PageAnimation::None {
                    0.0
                } else {
                    (slide.from_tab_pos + (cur_page_f - slide.from_tab_pos) * eased) - cur_page_f
                };
                let from_h = logical_px(slide.outgoing.h) * self.scale;
                let to_h = f32::from(size.height);
                let h = from_h + (to_h - from_h) * eased;
                (delta, h)
            } else if let (Some(pending), Some(eased)) =
                (self.pending_page_turn.as_ref(), pending_progress)
            {
                let delta = if effective_anim == PageAnimation::None {
                    0.0
                } else {
                    let from_tab = f32::from(pending.from_page) - pending.from_pull_frac * 0.45;
                    let to_tab = f32::from(pending.to_page);
                    (from_tab + (to_tab - from_tab) * eased) - cur_page_f
                };
                (delta, f32::from(size.height))
            } else {
                let delta = if self.visual_pull_frac.abs() > 0.001 {
                    -self.visual_pull_frac * 0.45
                } else {
                    -(self.visual_bounce_px / MAX_EDGE_BOUNCE_PX.max(1.0)) * 0.10
                };
                (delta, f32::from(size.height))
            };
        let card_size = Size::new(size.width, px(card_h_px));
        if slide_finished || (card_h_px - f32::from(size.height)).abs() > 0.5 {
            apply_glass_sized(window, &self.view, self.scale, self.frame, card_size);
        }
        let has_margin = self.frame != card_size;

        let view = self.effective_view();
        let clipboard_page = view.clipboard_page;
        let workspaces_page = view.workspaces_page;
        let hovered = self.hovered;
        let settling = self.settling;
        let scale = self.scale;
        let tile_z_tier = move |row_id: u16, slot: u16, selected: Selected| -> u8 {
            if (interactive && hovered == Some((row_id, slot))) || selected == Selected::Yes {
                2
            } else {
                u8::from(interactive && settling == Some((row_id, slot)))
            }
        };
        let wrap_tile = move |frame: &TileFrame, tile: gpui::Div| -> AnyElement {
            if !interactive || !frame.clickable {
                return tile.into_any_element();
            }
            animate_tile_hover(frame, tile, hovered, scale)
        };
        let backdrop_alpha = if palette.light {
            BACKDROP_LIGHT
        } else {
            BACKDROP_DARK
        };
        let page_title_fn = move |index: usize, name: &str| {
            page_title(index, name, clipboard_page, workspaces_page)
        };
        let clip_top = view
            .tabs
            .first()
            .map_or(0.0, |tab| (logical_px(tab.y + tab.h) + 6.0) * scale);
        let viewport_h = (card_h_px - clip_top).max(0.0);
        let card_w = f32::from(size.width);

        let mut viewport = div()
            .absolute()
            .left_0()
            .top(px(clip_top))
            .w(size.width)
            .h(px(viewport_h))
            .overflow_hidden();

        let render_rows_for = |target_view: &CanvasView| {
            canvas_card_rows(
                target_view,
                scale,
                &row_title,
                &widget_title,
                &widget_note,
                &tile_z_tier,
                &wrap_tile,
                &self.clipboard_labels.labels,
            )
        };

        if let (Some(slide), Some(eased)) = (self.slide.as_ref(), slide_progress) {
            match effective_anim {
                PageAnimation::Slide => {
                    let stride = card_w + SLIDE_GAP_PT * scale;
                    let dir = f32::from(slide.dir);
                    let out_x =
                        slide.from_offset_px + (-dir * stride - slide.from_offset_px) * eased;
                    let in_x = out_x + dir * stride;
                    viewport = viewport
                        .child(
                            div()
                                .absolute()
                                .left(px(out_x))
                                .top(px(-clip_top))
                                .w(size.width)
                                .h(px(logical_px(slide.outgoing.h) * scale))
                                .opacity(1.0 - 0.18 * eased)
                                .children(render_rows_for(&slide.outgoing)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(in_x))
                                .top(px(-clip_top))
                                .w(size.width)
                                .h(size.height)
                                .opacity(0.85 + 0.15 * eased)
                                .children(render_rows_for(view.as_ref())),
                        );
                }
                PageAnimation::Fade => {
                    viewport = viewport
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(-clip_top))
                                .w(size.width)
                                .h(px(logical_px(slide.outgoing.h) * scale))
                                .opacity(1.0 - eased)
                                .children(render_rows_for(&slide.outgoing)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(-clip_top))
                                .w(size.width)
                                .h(size.height)
                                .opacity(eased)
                                .children(render_rows_for(view.as_ref())),
                        );
                }
                PageAnimation::None => {
                    viewport = viewport.child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(-clip_top))
                            .w(size.width)
                            .h(size.height)
                            .children(render_rows_for(view.as_ref())),
                    );
                }
            }
        } else if let (Some(pending), Some(eased)) =
            (self.pending_page_turn.as_ref(), pending_progress)
        {
            let dir = if pending.to_page > pending.from_page {
                1.0
            } else {
                -1.0
            };
            let stride = card_w + SLIDE_GAP_PT * scale;
            let from_offset = pending.from_pull_frac * MAX_PULL_PX * scale;
            let (out_x, opacity) = match effective_anim {
                PageAnimation::Slide => (
                    from_offset + (-dir * stride - from_offset) * eased,
                    1.0 - 0.18 * eased,
                ),
                PageAnimation::Fade => (0.0, 1.0 - eased),
                PageAnimation::None => (0.0, 1.0),
            };
            viewport = viewport.child(
                div()
                    .absolute()
                    .left(px(out_x))
                    .top(px(-clip_top))
                    .w(size.width)
                    .h(size.height)
                    .opacity(opacity)
                    .children(render_rows_for(view.as_ref())),
            );
        } else {
            let offset_x =
                self.visual_pull_frac * MAX_PULL_PX * scale + self.visual_bounce_px * scale;
            viewport = viewport.child(
                div()
                    .absolute()
                    .left(px(offset_x))
                    .top(px(-clip_top))
                    .w(size.width)
                    .h(size.height)
                    .children(render_rows_for(view.as_ref())),
            );
        }

        let card = canvas_card_shell_with_height(
            view.as_ref(),
            self.scale,
            px(card_h_px),
            &page_title_fn,
            tab_delta_tabs,
        )
        .child(viewport);

        div()
            .size_full()
            .when(interactive, |root| {
                root.track_focus(&self.focus).on_scroll(wheel).on_key_down(cx.listener(
                    |this, event: &gpui::KeyDownEvent, _, cx| {
                        if event.keystroke.key == "escape" {
                            // The first Escape closes an open tile menu, the next the card.
                            if this.app_menu.take().is_some() {
                                cx.notify();
                            } else {
                                let _ = this.commands.send(OverlayCommand::CloseSwitcher);
                            }
                            return;
                        }
                        if let Some(idx) = match event.keystroke.key.as_str() {
                            "1" => Some(1),
                            "2" => Some(2),
                            "3" => Some(3),
                            "4" => Some(4),
                            "5" => Some(5),
                            "6" => Some(6),
                            _ => None,
                        } {
                            let _ = this.trigger_hovered_pin_digit(idx);
                        }
                    },
                ))
            })
            .flex()
            .items_center()
            .justify_center()
            .when(show_backdrop, |backdrop| {
                backdrop.bg(openlogi_ui::color::neutral(0.0, backdrop_alpha))
            })
            .when(has_margin && interactive, |backdrop| {
                backdrop.on_mouse_down(MouseButton::Left, move |_, _, _| {
                    let _ = commands.send(OverlayCommand::CloseSwitcher);
                })
            })
            .child(
                div()
                    .relative()
                    .w(card_size.width)
                    .h(card_size.height)
                    // A click on the card is not a click on the backdrop behind it.
                    .when(has_margin && interactive, |card| {
                        card.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    })
                    .child(card)
                    .children(layers),
            )
            // A fixed id: the ease-out fade runs once per window, not on in-place updates.
            .with_animation(
                "app-switcher-open",
                Animation::new(OPEN_FADE),
                |root, delta| {
                    let eased = 1.0 - (1.0 - delta).powi(2);
                    root.opacity(eased)
                },
            )
    }
}

impl Panel {
    /// The view drawn by [`canvas_card`]: in click mode, pointer hover drives
    /// the card's tile selection so the hovered tile renders as selected.
    fn effective_view(&self) -> Cow<'_, CanvasView> {
        let hover = self.view.interactive && (self.hovered.is_some() || self.hovered_tab.is_some());
        let scrolled = self.clip_scroll.values().any(|px| *px > 0.0);
        if !hover && !scrolled {
            return Cow::Borrowed(&self.view);
        }
        let mut view = self.view.clone();
        if hover {
            view.cursor = self.hovered;
            view.tab_cursor = self.hovered_tab;
        }
        for row in &mut view.rows {
            let (skip, shift) = self.clip_position(row);
            if let Some(clip) = row.clipboard.as_mut()
                && (skip > 0 || shift > 0)
            {
                let skip = usize::try_from(skip)
                    .unwrap_or(usize::MAX)
                    .min(clip.items.len());
                clip.items.drain(..skip);
                clip.offset = u32::try_from(skip).unwrap_or(u32::MAX);
                clip.shift = shift;
            }
        }
        Cow::Owned(view)
    }

    /// Where the Clipboard section `row` (as the agent sent it) is scrolled
    /// to: the items scrolled past, and the px of the next row out of view.
    fn clip_position(&self, row: &ViewRow) -> (u32, u32) {
        let Some(at) = self.clip_scroll.get(&row.id) else {
            return (0, 0);
        };
        let scroll = clipboard_scroll(row);
        let at = at.clamp(0.0, scroll.max);
        let steps = (at / scroll.step).floor();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "non-negative and bounded by the history's height"
        )]
        let (steps, shift) = (steps as u32, (at - steps * scroll.step).round() as u32);
        (steps * scroll.per, shift)
    }

    /// A wheel or trackpad turn over the Clipboard section `row_id` scrolls
    /// it by the pixel, momentum included.
    fn scroll_clipboard(&mut self, row_id: u16, event: &ScrollEvent) {
        /// What one notch of a line-based mouse wheel moves, in logical px.
        const LINE_PX: f32 = 36.0;
        let Some(row) = self.view.rows.iter().find(|row| row.id == row_id) else {
            return;
        };
        let turn = match event.delta {
            ScrollDelta::Pixels(delta) => f32::from(delta.y) / self.scale.max(0.1),
            ScrollDelta::Lines(delta) => delta.y * LINE_PX,
        };
        let max = clipboard_scroll(row).max;
        let at = self.clip_scroll.entry(row_id).or_insert(0.0);
        *at = (*at - turn).clamp(0.0, max);
    }

    /// Monotonic milliseconds elapsed since this panel was constructed.
    fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn active_anim(&self) -> PageAnimation {
        match self.view.page_scroll.animation {
            PageAnimation::Slide if crate::platform::reduce_motion_enabled() => PageAnimation::Fade,
            other => other,
        }
    }

    const fn transition_duration(anim: PageAnimation) -> Duration {
        match anim {
            PageAnimation::Slide => SLIDE_DURATION,
            PageAnimation::Fade => FADE_DURATION,
            PageAnimation::None => Duration::ZERO,
        }
    }

    fn current_tab_pos(&self, effective_anim: PageAnimation) -> f32 {
        let duration_s = Self::transition_duration(effective_anim).as_secs_f32();
        if let Some(slide) = &self.slide {
            let eased = spaces_ease(slide.started_at.elapsed().as_secs_f32(), duration_s);
            let cur_f = f32::from(self.view.page);
            return slide.from_tab_pos + (cur_f - slide.from_tab_pos) * eased;
        }
        if let Some(pending) = &self.pending_page_turn {
            let eased = spaces_ease(pending.started_at.elapsed().as_secs_f32(), duration_s);
            let from_f = f32::from(pending.from_page) - pending.from_pull_frac * 0.45;
            let to_f = f32::from(pending.to_page);
            return from_f + (to_f - from_f) * eased;
        }
        f32::from(self.view.page) - self.visual_pull_frac * 0.45
    }

    /// Update the panel in place for `next`, clearing a hover target that no
    /// longer applies on the new page or layout.
    fn apply_view(&mut self, next: CanvasView, scale: f32, wanted: Size<Pixels>) {
        if self.view.page_scroll != next.page_scroll {
            self.page_scroll.set_settings(next.page_scroll);
        }
        let page_changed = self.view.page != next.page;
        if page_changed {
            if let Some(sent_at) = self.pending_page_cmd_at.take() {
                info!(
                    elapsed_ms = sent_at.elapsed().as_millis(),
                    from = self.view.page,
                    to = next.page,
                    "switcher page turnaround"
                );
            }
            let pending = self.pending_page_turn.take();
            if next.page_scroll.animation == PageAnimation::None {
                self.slide = None;
            } else {
                let dir = if next.page > self.view.page { 1 } else { -1 };
                let (from_tab_pos, from_offset_px, started_at) = match pending {
                    Some(p) if p.to_page == next.page => (
                        f32::from(p.from_page) - p.from_pull_frac * 0.45,
                        p.from_pull_frac * MAX_PULL_PX * scale,
                        p.started_at,
                    ),
                    _ => {
                        let anim = self.active_anim();
                        let from_tab_pos = self.current_tab_pos(anim);
                        let from_offset_px = self.visual_pull_frac * MAX_PULL_PX * scale;
                        (from_tab_pos, from_offset_px, Instant::now())
                    }
                };
                self.slide = Some(SlideTransition {
                    outgoing: self.view.clone(),
                    from_tab_pos,
                    from_offset_px,
                    dir,
                    started_at,
                });
            }
            self.pull_frac = 0.0;
            self.visual_pull_frac = 0.0;
            self.edge_bounce_px = 0.0;
            self.visual_bounce_px = 0.0;
        }
        if page_changed
            || !next.interactive
            || self
                .hovered
                .is_some_and(|(row_id, slot)| !tile_is_clickable(&next, row_id, slot))
        {
            self.hovered = None;
        }
        if page_changed
            || !next.interactive
            || self
                .settling
                .is_some_and(|(row_id, slot)| !tile_is_clickable(&next, row_id, slot))
        {
            self.settling = None;
        }
        // Turning a page keeps the pointer on the tab it clicked.
        if !next.interactive
            || self
                .hovered_tab
                .is_some_and(|tab| usize::from(tab) >= next.tabs.len())
        {
            self.hovered_tab = None;
        }
        if !next.interactive {
            self.hovered_close = false;
        }
        if page_changed {
            self.clip_scroll.clear();
        }
        self.view = next;
        self.scale = scale;
        self.frame = wanted;
    }

    /// Feed scroll/trackpad events through the configured [`PageScrollState`]
    /// threshold, updating pre-threshold pull / rubber-band feedback and
    /// committing a page change only when crossed.
    fn scroll_page(&mut self, event: &ScrollEvent) {
        let Ok(page_count) = u8::try_from(self.view.tabs.len()) else {
            return;
        };
        if page_count < 2 {
            return;
        }
        let (dx, dy, unit, phase) = match event.delta {
            ScrollDelta::Pixels(delta) => {
                let phase = match event.touch_phase {
                    TouchPhase::Started => ScrollPhase::Began,
                    TouchPhase::Moved => ScrollPhase::Moved,
                    TouchPhase::Ended | TouchPhase::Cancelled => ScrollPhase::Ended,
                };
                (
                    f32::from(delta.x) / self.scale.max(0.1),
                    f32::from(delta.y) / self.scale.max(0.1),
                    ScrollUnit::Pixels,
                    phase,
                )
            }
            ScrollDelta::Lines(delta) => {
                (delta.x, delta.y, ScrollUnit::Lines, ScrollPhase::Discrete)
            }
        };
        let step = self.page_scroll.feed(
            ScrollInput {
                dx,
                dy,
                unit,
                phase,
                now_ms: self.now_ms(),
            },
            self.view.page,
            page_count,
        );
        if let Some(delta) = step.commit_delta {
            let current = i16::from(self.view.page);
            let max_page = i16::from(page_count.saturating_sub(1));
            let next = (current + i16::from(delta)).clamp(0, max_page);
            if next != current
                && let Ok(page) = u8::try_from(next)
            {
                self.pending_page_turn = Some(PendingPageTurn {
                    from_page: self.view.page,
                    to_page: page,
                    started_at: Instant::now(),
                    from_pull_frac: self.visual_pull_frac,
                });
                self.pull_frac = 0.0;
                self.edge_bounce_px = 0.0;
                self.pending_page_cmd_at = Some(Instant::now());
                let _ = self.commands.send(OverlayCommand::SwitcherPage { page });
                return;
            }
        }
        self.pull_frac = step.visual_offset_frac;
        self.edge_bounce_px = step.edge_bounce_px;
    }

    /// The click targets of a Clipboard section's view controls.
    fn clipboard_header_targets(
        &self,
        row: &ViewRow,
        clip_layout: &openlogi_ui::switcher_card::ClipboardSectionLayout,
    ) -> Vec<AnyElement> {
        let (Some(header), Some(clip)) = (clip_layout.header, row.clipboard.as_ref()) else {
            return Vec::new();
        };
        let page = self.view.page;
        let view = |mode, pinned_only| SwitcherClipboardAction::SetView {
            page,
            row: row.id,
            mode,
            pinned_only,
        };
        let list = view(ClipboardSectionMode::List, clip.pinned_only);
        let grid = view(ClipboardSectionMode::Grid, clip.pinned_only);
        let pinned = view(clip.mode, !clip.pinned_only);
        let look = ClipHover::control(&Palette::of(&self.view.appearance), self.scale, false);
        let mut items = vec![
            ("switcher-clip-list", header.list, list),
            ("switcher-clip-grid", header.grid, grid),
            ("switcher-clip-pinned", header.pinned, pinned),
            (
                "switcher-clip-panel",
                header.open_panel,
                SwitcherClipboardAction::OpenPanel,
            ),
        ];
        if let Some(full_height) = header.full_height {
            items.push((
                "switcher-clip-full-height",
                full_height,
                SwitcherClipboardAction::ToggleFullHeight,
            ));
        }
        items
            .into_iter()
            .map(|(id, rect, action)| {
                clip_target((id, u32::from(row.id)), rect, self.scale, look)
                    .on_mouse_down(MouseButton::Left, clip_send(self.commands.clone(), action))
                    .into_any_element()
            })
            .collect()
    }

    /// The click targets of one Clipboard section: its view controls, each
    /// item, and each item's pin, delete and paste buttons.
    fn clipboard_targets(
        &self,
        row: &ViewRow,
        clip_layout: &openlogi_ui::switcher_card::ClipboardSectionLayout,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let scale = self.scale;
        let palette = Palette::of(&self.view.appearance);
        let control = ClipHover::control(&palette, scale, false);
        let send = |action| clip_send(self.commands.clone(), action);
        let row_key = u32::from(row.id);
        let row_id = row.id;
        let mut targets = Vec::new();
        // Horizontal wheel/trackpad gestures bubble up to turn switcher pages;
        // vertical wheel scrolls the section only when it actually overflows.
        let body = row.body;
        let can_scroll_y = clipboard_scroll(row).max > 0.0;
        let at = |v: u32| px(logical_px(v) * scale);
        targets.push(
            div()
                .id(("switcher-clip-body", row_key))
                .absolute()
                .left(at(body.x))
                .top(at(body.y))
                .w(at(body.w))
                .h(at(body.h))
                .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                    if !is_horizontal_scroll(event) && can_scroll_y {
                        cx.stop_propagation();
                        this.scroll_clipboard(row_id, event);
                        cx.notify();
                    }
                }))
                .into_any_element(),
        );
        if let Some(more) = clip_layout.more_btn {
            let page = self.view.page;
            targets.push(
                clip_target(("switcher-clip-more", row_key), more, scale, control)
                    .on_mouse_down(
                        MouseButton::Left,
                        send(SwitcherClipboardAction::ShowMore { page }),
                    )
                    .into_any_element(),
            );
        }
        targets.extend(self.clipboard_header_targets(row, clip_layout));
        if let Some(btn) = clip_layout.open_panel_btn {
            targets.push(
                clip_target(("switcher-clip-open", row_key), btn, scale, control)
                    .on_mouse_down(MouseButton::Left, send(SwitcherClipboardAction::OpenPanel))
                    .into_any_element(),
            );
        }
        // The items scroll: their targets sit in the same clipped viewport,
        // shifted by the same px, as the items drawn under them.
        let area = clip_layout.items_area;
        let shift = row.clipboard.as_ref().map_or(0, |clip| clip.shift);
        let item_targets = clip_layout
            .items
            .iter()
            .flat_map(|item| self.clip_item_targets(item, &palette))
            .collect();
        targets.push(clip_viewport(area, shift, scale, item_targets));
        targets
    }

    /// The click targets of one Clipboard item: the card (paste), then its
    /// pin, delete and copy buttons, each with its own hover wash.
    fn clip_item_targets(
        &self,
        item: &openlogi_ui::switcher_card::ClipboardItemRects,
        palette: &Palette,
    ) -> Vec<AnyElement> {
        let scale = self.scale;
        let control = ClipHover::control(palette, scale, false);
        let send = |action| clip_send(self.commands.clone(), action);
        let mut targets = Vec::new();
        let id = item.id;
        // By item, not by position: a target keeps its hover state while
        // the list scrolls under the pointer.
        let base_id = u32::try_from(id & u64::from(u32::MAX)).unwrap_or(u32::MAX);
        let commands_paste = self.commands.clone();
        let commands_copy = self.commands.clone();
        targets.push(
            clip_target(
                ("switcher-clip-card", base_id),
                item.card,
                scale,
                ClipHover::card(palette, item.card, scale),
            )
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                cx.stop_propagation();
                let plain = event.modifiers.alt;
                let _ = commands_paste.send(OverlayCommand::SwitcherClipboard(
                    SwitcherClipboardAction::Paste { id, plain },
                ));
            })
            .into_any_element(),
        );
        for (name, rect, action, danger) in [
            (
                "switcher-clip-pin",
                item.pin_btn,
                SwitcherClipboardAction::TogglePin { id },
                false,
            ),
            (
                "switcher-clip-delete",
                item.delete_btn,
                SwitcherClipboardAction::Delete { id },
                true,
            ),
        ] {
            let look = ClipHover::control(palette, scale, danger);
            targets.push(
                clip_target((name, base_id), rect, scale, look)
                    .on_mouse_down(MouseButton::Left, send(action))
                    .into_any_element(),
            );
        }
        targets.push(
            clip_target(
                ("switcher-clip-copy", base_id),
                item.copy_btn,
                scale,
                control,
            )
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                cx.stop_propagation();
                let plain = event.modifiers.alt;
                let _ = commands_copy.send(OverlayCommand::SwitcherClipboard(
                    SwitcherClipboardAction::Copy { id, plain },
                ));
            })
            .into_any_element(),
        );
        targets
    }

    /// One transparent click target over each clickable tile and page tab,
    /// tracking hover and sending clicks to the agent.
    #[expect(
        clippy::too_many_lines,
        reason = "renders interactive overlay hit targets, right-click display menus, and row scroll/close handlers"
    )]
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
                    .on_hover(cx.listener(move |this, hovered, _, cx| {
                        let next = match (*hovered, this.hovered_tab) {
                            (true, _) => Some(page),
                            (false, Some(tab)) if tab == page => None,
                            (false, other) => other,
                        };
                        if next != this.hovered_tab {
                            this.hovered_tab = next;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, move |_, _, _| {
                        let _ = commands.send(OverlayCommand::SwitcherPage { page });
                    })
                    .into_any_element(),
            );
        }
        let scrolled = self.effective_view();
        let palette = Palette::of(&self.view.appearance);
        for row in &self.view.rows {
            if row.kind == RowKind::Clipboard {
                let shown = scrolled.rows.iter().find(|r| r.id == row.id).unwrap_or(row);
                if let Some(clip_layout) = clipboard_section_layout(shown) {
                    targets.extend(self.clipboard_targets(shown, &clip_layout, cx));
                }
                continue;
            }
            if row.kind == RowKind::Workspaces {
                targets.push(self.workspace_targets(row, &palette, cx));
                continue;
            }
            for (index, tile) in row.tiles.iter().enumerate() {
                if !is_clickable(&tile.entry) {
                    continue;
                }
                let Ok(slot) = u16::try_from(index) else {
                    continue;
                };
                let key = (row.id, slot);
                let commands = self.commands.clone();
                let app_target = match &tile.entry {
                    ViewEntry::Window(win) => {
                        Some((win.app.id.clone(), win.app.display_name.clone()))
                    }
                    ViewEntry::App(app) => Some((app.app.id.clone(), app.app.display_name.clone())),
                    _ => None,
                };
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
                                if let Some(prev) = this.hovered {
                                    this.settling = Some(prev);
                                }
                                this.hovered = Some(key);
                                cx.notify();
                            } else if !*hovered && this.hovered == Some(key) {
                                this.settling = Some(key);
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
                        .when_some(app_target, |el, (app_id, app_name)| {
                            el.on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.app_menu = Some(AppContextMenu {
                                        app_id: app_id.clone(),
                                        app_name: app_name.clone(),
                                        at: event.position,
                                        pin_mode: false,
                                    });
                                    cx.notify();
                                }),
                            )
                        })
                        .into_any_element(),
                );
            }
        }
        targets
    }

    /// Interactive 2-column Workspaces Command Center rendered inside `row.body`.
    fn workspace_targets(
        &self,
        row: &openlogi_core::switcher_layout::ViewRow,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        crate::workspace_overlay_page::render_workspaces_page(self, row, palette, cx)
    }

    /// The Close button of a click-mode card, in its top-right corner.
    fn close_button(&self, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let commands = self.commands.clone();
        let scale = self.scale;
        let rect = self.view.close_rect();
        let icon_px = (14.0 * scale).max(7.0);
        let hovered = self.hovered_close;
        let bg = if hovered {
            palette.alert
        } else {
            palette.tab_active
        };
        let border = if hovered {
            palette.alert
        } else {
            palette.tile_border
        };
        let icon_color = if hovered { white() } else { palette.text };
        div()
            .id("switcher-close-button")
            .absolute()
            .left(px(logical_px(rect.x) * scale))
            .top(px(logical_px(rect.y) * scale))
            .size(px(logical_px(rect.w) * scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(bg)
            .border_1()
            .border_color(border)
            .cursor_pointer()
            .on_hover(cx.listener(|this, is_hovered, _, cx| {
                if this.hovered_close != *is_hovered {
                    this.hovered_close = *is_hovered;
                    cx.notify();
                }
            }))
            .child(
                svg()
                    .path(RING_CANCEL_ICON)
                    .size(px(icon_px))
                    .text_color(icon_color),
            )
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                let _ = commands.send(OverlayCommand::CloseSwitcher);
            })
            .into_any_element()
    }
}

/// Spring-animate a clickable tile's 3D z-index lift on pointer hover: slight
/// centered expansion, upward elevation, and a layered depth shadow.
fn animate_tile_hover(
    frame: &TileFrame,
    tile: gpui::Div,
    hovered: Option<(u16, u16)>,
    scale: f32,
) -> AnyElement {
    let key = (frame.row_id, frame.slot);
    let target = if hovered == Some(key) { 1.0 } else { 0.0 };
    let id = (
        "switcher-tile-lift",
        (u32::from(frame.row_id) << 16) | u32::from(frame.slot),
    );
    let base_x = frame.x;
    let base_y = frame.y;
    let base_w = frame.w;
    let base_h = frame.h;
    let corner = frame.corner;
    let shadow_color = frame.shadow;
    let glow_color = frame.glow;
    let expand = (base_w.min(base_h) * 0.05).clamp(2.0 * scale, 5.0 * scale);
    let lift_y = 3.5 * scale;
    tile.with_spring(
        id,
        SpringAnimation::new(TILE_HOVER_SPRING).to(target),
        move |el, progress| {
            let p = progress.clamp(0.0, 1.25);
            if p <= 0.001 {
                return el;
            }
            let dw = expand * p;
            let dh = expand * p;
            let mut el = el
                .left(px(base_x - dw * 0.5))
                .top(px(base_y - dh * 0.5 - lift_y * p))
                .w(px(base_w + dw))
                .h(px(base_h + dh))
                .rounded(corner);
            let shadow_p = p.clamp(0.0, 1.0);
            if shadow_p > 0.01 {
                el = el.shadow(vec![
                    BoxShadow {
                        color: Hsla {
                            a: (shadow_color.a * 0.55 * shadow_p).clamp(0.0, 1.0),
                            ..shadow_color
                        },
                        offset: point(px(0.0), px((5.0 * scale * shadow_p).max(0.5))),
                        blur_radius: px((10.0 * scale * shadow_p).max(1.0)),
                        spread_radius: px(0.0),
                        inset: false,
                    },
                    BoxShadow {
                        color: Hsla {
                            a: (shadow_color.a * 0.45 * shadow_p).clamp(0.0, 1.0),
                            ..shadow_color
                        },
                        offset: point(px(0.0), px((12.0 * scale * shadow_p).max(1.0))),
                        blur_radius: px((24.0 * scale * shadow_p).max(2.0)),
                        spread_radius: px((1.0 * scale * shadow_p).max(0.0)),
                        inset: false,
                    },
                    BoxShadow {
                        color: Hsla {
                            a: (glow_color.a * shadow_p).clamp(0.0, 1.0),
                            ..glow_color
                        },
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px((14.0 * scale * shadow_p).max(2.0)),
                        spread_radius: px(0.5 * shadow_p),
                        inset: false,
                    },
                ]);
            }
            el
        },
    )
    .into_any_element()
}

/// Whether `entry` does anything in click mode.
fn is_clickable(entry: &ViewEntry) -> bool {
    match entry {
        ViewEntry::EmptySlot => false,
        ViewEntry::Widget(view) => view.widget.is_clickable(),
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

/// The title of a row, in the overlay's language: the built-in rows are
/// translated, and a list shows the name the user gave it.
fn row_title(row: &ViewRow) -> SharedString {
    let key = match row.kind {
        RowKind::Windows => "app_switcher.windows",
        RowKind::Recent => "app_switcher.recent",
        RowKind::MostUsed => "app_switcher.most_used",
        // The clipboard page names its two sections.
        RowKind::Clipboard => match row.id {
            _ if row.name.is_empty() => "app_switcher.clipboard",
            CLIPBOARD_PAGE_PINNED_ROW => "app_switcher.pinned",
            CLIPBOARD_PAGE_HISTORY_ROW => "app_switcher.clipboard_history",
            CLIPBOARD_PAGE_RECENT_ROW => "app_switcher.clipboard_recent",
            _ => "app_switcher.clipboard",
        },
        RowKind::Workspaces => "nav.workspaces",
        RowKind::List => return SharedString::from(row.name.clone()),
    };
    tr(key)
}

/// How a Clipboard click target answers the pointer: its corners and the
/// washes it lays over the control drawn under it on hover and on press.
#[derive(Clone, Copy)]
struct ClipHover {
    radius: gpui::Pixels,
    hover: gpui::Hsla,
    press: gpui::Hsla,
}

impl ClipHover {
    /// A control (icon button, segment, Paste, Show more); `danger` for delete.
    fn control(palette: &Palette, scale: f32, danger: bool) -> Self {
        Self {
            radius: clip_control_radius(scale, palette.radius_scale),
            hover: clip_hover_fill(palette, danger, false),
            press: clip_hover_fill(palette, danger, true),
        }
    }

    /// A whole item card `rect`: a fainter wash, so its buttons stay apart.
    fn card(palette: &Palette, rect: openlogi_core::switcher_layout::Rect, scale: f32) -> Self {
        let wash = clip_hover_fill(palette, false, false);
        Self {
            radius: clip_card_radius(rect, scale, palette.radius_scale),
            hover: gpui::Hsla {
                a: wash.a * 0.5,
                ..wash
            },
            press: wash,
        }
    }
}

/// A transparent, hover-lit click target over `rect` of a Clipboard section.
fn clip_target(
    id: (&'static str, u32),
    rect: openlogi_core::switcher_layout::Rect,
    scale: f32,
    look: ClipHover,
) -> gpui::Stateful<gpui::Div> {
    let at = |v: u32| px(logical_px(v) * scale);
    div()
        .id(id)
        .absolute()
        .left(at(rect.x))
        .top(at(rect.y))
        .w(at(rect.w))
        .h(at(rect.h))
        .rounded(look.radius)
        .cursor_pointer()
        .hover(move |style| style.bg(look.hover))
        .active(move |style| style.bg(look.press))
}

/// A mouse-down handler that sends `action` to the agent.
fn clip_send(
    commands: UnboundedSender<OverlayCommand>,
    action: SwitcherClipboardAction,
) -> impl Fn(&gpui::MouseDownEvent, &mut Window, &mut App) + 'static {
    move |_, _, cx| {
        cx.stop_propagation();
        let _ = commands.send(OverlayCommand::SwitcherClipboard(action));
    }
}

/// The clipboard labels, built for the locale they were translated into.
struct CachedLabels {
    locale: String,
    labels: ClipboardLabels,
}

impl CachedLabels {
    fn current() -> Self {
        Self {
            locale: rust_i18n::locale().to_string(),
            labels: clipboard_labels(),
        }
    }

    /// Rebuilds the labels when the overlay has switched locale since they were built.
    fn refresh(&mut self) {
        let stale = self.locale != *rust_i18n::locale();
        if stale {
            *self = Self::current();
        }
    }
}

/// The clipboard labels in the active locale.
fn clipboard_labels() -> ClipboardLabels {
    ClipboardLabels {
        copy: tr("clipboard.copy"),
        disabled: tr("app_switcher.clipboard_disabled"),
        empty: tr("app_switcher.clipboard_empty"),
        open_panel: tr("app_switcher.clipboard_open_panel"),
        image: tr("app_switcher.clipboard_image"),
        empty_pinned: tr("app_switcher.clipboard_empty_pinned"),
        paused: tr("app_switcher.clipboard_paused"),
        items: tr("app_switcher.clipboard_items"),
        range: tr("app_switcher.clipboard_range"),
        show_more: tr("app_switcher.clipboard_show_more"),
        search_all: tr("app_switcher.clipboard_search_all"),
    }
}

/// The text of a page tab: the first page has no name of its own and shows
/// "Main" in the overlay's language.
fn page_title(
    index: usize,
    name: &str,
    clipboard_page: Option<u8>,
    workspaces_page: Option<u8>,
) -> SharedString {
    if index == 0 && name.is_empty() {
        tr("app_switcher.page_main")
    } else if clipboard_page.is_some_and(|page| usize::from(page) == index) {
        tr("app_switcher.clipboard")
    } else if workspaces_page.is_some_and(|page| usize::from(page) == index) {
        SharedString::from("Workspaces")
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
    tr(key)
}

/// The title of a widget tile in the overlay's language; a script widget
/// shows its own.
fn widget_title(widget: &Widget) -> SharedString {
    match widget_title_key(widget) {
        Some(key) => tr(key),
        None => SharedString::from(widget_own_title(widget).to_owned()),
    }
}

/// Give a click-mode card the keyboard, so number keys 1–6 reach the hovered
/// tile's pinned setups. Like the clipboard panel it becomes key without
/// activating OpenLogi, and the app in front gets the keyboard back when the
/// card closes. A hold-mode card never takes it: the agent's hook owns the
/// keys while the switcher modifier is held.
fn take_keyboard(handle: WindowHandle<Panel>, cx: &mut App) {
    let _ = handle.update(cx, |panel, window, cx| window.focus(&panel.focus, cx));
    cx.spawn(async move |cx| {
        let taker = handle.update(cx, |_, window, _| crate::platform::keyboard_taker(window));
        if let Ok(Some(take)) = taker {
            take();
        }
    })
    .detach();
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

/// Prepare `view` for display: compute `(view, scale, frame)` on this display,
/// expanding the Clipboard page vertically when `clipboard_full_height` is set
/// while keeping scale and window frame identical across tabs.
fn prepare_view(cx: &App, view: CanvasView) -> (CanvasView, f32, Size<Pixels>) {
    let Some(usable) = crate::platform::cursor_usable(cx) else {
        let wanted = window_size(&view, 1.0);
        return (view, 1.0, wanted);
    };
    prepare_view_in(view, usable)
}

/// [`prepare_view`] with the usable area already known.
fn prepare_view_in(mut view: CanvasView, usable: Size<Pixels>) -> (CanvasView, f32, Size<Pixels>) {
    let (scale, mut wanted) = frame_in(&view, usable);
    // Only the Clipboard page grows: the other pages keep their own size, so
    // opening the Clipboard tab is what makes the switcher tall.
    if view.clipboard_full_height && view.clipboard_page == Some(view.page) {
        let tallest = f32::from(usable.height) * CLIPBOARD_FULL_HEIGHT_SHARE;
        if view.presentation == Presentation::Card {
            wanted.height = wanted.height.max(px(tallest));
        }
        let target_px = tallest.max(logical_px(view.h) * scale);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "bounded screen height divided by positive scale fits u32"
        )]
        let target_logical_h = (target_px / scale.max(0.1)).floor() as u32;
        view.stretch_clipboard_height(target_logical_h);
    }
    (view, scale, wanted)
}

/// [`frame_for`] with the usable area already known.
fn frame_in(view: &CanvasView, usable: Size<Pixels>) -> (f32, Size<Pixels>) {
    let (usable_w, usable_h) = (
        f32::from(usable.width).max(1.0),
        f32::from(usable.height).max(1.0),
    );
    // The user's zoom, kept within the usable area.
    let largest = (usable_w / logical_px(view.w).max(1.0))
        .min(usable_h / logical_px(view.h).max(1.0))
        * MAX_ZOOM_FILL;
    let zoomed = |scale: f32| (scale * f32::from(view.window_scale) / 100.0).min(largest);
    match view.presentation {
        Presentation::Card => {
            let scale = zoomed(fit(view.w, view.h, usable_w, usable_h).scale);
            (scale, window_size(view, scale))
        }
        Presentation::FullScreen => {
            let scale = match view.full_scale {
                FullScale::Fill => fit_fill(view.w, view.h, usable_w, usable_h).scale,
                // Never larger than the layout's own size; `fit` caps at 1.
                FullScale::Natural => fit(view.w, view.h, usable_w, usable_h).scale,
            };
            (zoomed(scale), usable)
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

/// Put the system's glass behind the card of `view`, or take it away when the
/// material is another one.
fn apply_glass(window: &gpui::Window, view: &CanvasView, scale: f32, frame: Size<Pixels>) {
    apply_glass_sized(window, view, scale, frame, window_size(view, scale));
}

fn apply_glass_sized(
    window: &gpui::Window,
    view: &CanvasView,
    scale: f32,
    frame: Size<Pixels>,
    card: Size<Pixels>,
) {
    let glass = (view.appearance.material == Material::LiquidGlass).then(|| {
        let palette = Palette::of(&view.appearance);
        crate::platform::Glass {
            x: (f32::from(frame.width) - f32::from(card.width)) / 2.0,
            y: (f32::from(frame.height) - f32::from(card.height)) / 2.0,
            w: f32::from(card.width),
            h: f32::from(card.height),
            radius: card_radius(scale, palette.radius_scale),
            light: palette.light,
        }
    });
    crate::platform::set_glass(window, glass);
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
    let (view, scale, wanted) = prepare_view(cx, view);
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
                    apply_glass(window, &next, scale, wanted);
                    panel.apply_view(next, scale, wanted);
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if did_reuse {
                reused = true;
                if view.interactive {
                    take_keyboard(handle, cx);
                }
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
            cx.new(|cx| {
                Panel::new_panel(
                    view.clone(),
                    scale,
                    wanted,
                    commands.clone(),
                    cx.focus_handle(),
                )
            })
        })
    });
    let Some(handle) = opened else {
        return;
    };
    if view.interactive {
        take_keyboard(handle, cx);
    }
    let placed = handle
        .update(cx, |_, window, cx| {
            apply_glass(window, &view, scale, wanted);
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
        Modifiers, Point, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, VisualTestContext,
        point,
    };
    use openlogi_core::switcher_layout::{
        ClockStyle, MAX_USABLE_SHARE, Presentation, Reading, ScriptWidget, SwitcherLayout,
        SwitcherSources, WidgetView,
    };
    use tokio::sync::mpsc::{self, UnboundedReceiver};

    use openlogi_core::workspaces::{
        DesktopTarget, DisplayRole, SizeTarget, TilePinnedSetup, WindowPlacement,
        default_window_size_presets,
    };
    use openlogi_workspaces_core::menu::{
        self as ws_menu, MenuCommand, MenuContext, MenuDisplayInfo, MenuTarget,
    };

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
    fn a_card_never_exceeds_the_usable_area() {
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

    fn panel(
        view: CanvasView,
        commands: UnboundedSender<OverlayCommand>,
        focus: FocusHandle,
    ) -> Panel {
        Panel::new_panel(
            view,
            1.0,
            Size {
                width: px(0.0),
                height: px(0.0),
            },
            commands,
            focus,
        )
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
        let handle = cx.add_window(move |_, cx| {
            let mut panel = panel(view, commands, cx.focus_handle());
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
    #[expect(
        clippy::too_many_lines,
        reason = "one GPUI render or dispatch unit whose builder chain reads top to bottom; splitting it would scatter shared captures"
    )]
    fn right_clicking_an_app_tile_orders_pins_first_and_emits_placement_and_pin(
        cx: &mut TestAppContext,
    ) {
        let mut view = sample_view(Presentation::Card);
        let pin_id = uuid::Uuid::from_u128(0x5151);
        view.size_presets = default_window_size_presets();
        view.displays = vec![openlogi_core::switcher_layout::SwitcherDisplayItem {
            uuid: "DISP-2".to_owned(),
            name: "Display 2".to_owned(),
            is_main: false,
            desktops: 2,
        }];
        view.app_pinned_setups.insert(
            "com.apple.safari".to_owned(),
            vec![TilePinnedSetup {
                id: pin_id,
                title: Some("Pinned Reading".to_owned()),
                placement: WindowPlacement {
                    display: DisplayRole::Current,
                    desktop: DesktopTarget::Current,
                    size: SizeTarget::Preset(openlogi_core::workspaces::PRESET_MAXIMIZE_ID),
                },
            }],
        );
        // Ensure a Safari App tile exists on page 0.
        let (app_id, rect) = view
            .rows
            .iter()
            .flat_map(|r| r.tiles.iter())
            .find_map(|t| match &t.entry {
                ViewEntry::App(app) => Some((app.app.id.clone(), t.rect)),
                ViewEntry::Window(win) => Some((win.app.id.clone(), t.rect)),
                _ => None,
            })
            .expect("sample view has an app/window tile");
        view.app_pinned_setups.insert(
            openlogi_core::workspaces::pinned_setup_key(&app_id),
            vec![TilePinnedSetup {
                id: pin_id,
                title: Some("Pinned Reading".to_owned()),
                placement: WindowPlacement {
                    display: DisplayRole::Current,
                    desktop: DesktopTarget::Current,
                    size: SizeTarget::Preset(openlogi_core::workspaces::PRESET_MAXIMIZE_ID),
                },
            }],
        );

        let (window, mut sent) = open(cx, view);
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        let centre = point(
            px(logical_px(rect.x + rect.w / 2)),
            px(logical_px(rect.y + rect.h / 2)),
        );
        vcx.run_until_parked();
        vcx.simulate_mouse_down(centre, MouseButton::Right, Modifiers::default());
        vcx.run_until_parked();

        // The menu must paint on the card, not below it outside the window.
        let menu = vcx
            .debug_bounds("switcher-app-menu")
            .expect("the tile menu is painted");
        let viewport = vcx.update(|window, _| window.viewport_size());
        assert!(
            menu.origin.y >= px(0.0)
                && menu.origin.x >= px(0.0)
                && menu.origin.y < viewport.height
                && menu.origin.x < viewport.width,
            "menu at {menu:?} lies outside the {viewport:?} window"
        );

        // Menu entries order: pinned setup comes before Pin current / Size / Open on / Full Screen on.
        let ordered_cmds: Vec<MenuCommand> = window
            .read_with(&vcx, |panel, _| {
                let menu = panel.app_menu.as_ref().expect("app menu opened");
                let app_key = openlogi_core::workspaces::pinned_setup_key(&menu.app_id);
                let ctx = MenuContext {
                    displays: panel
                        .view
                        .displays
                        .iter()
                        .map(|d| MenuDisplayInfo {
                            uuid: d.uuid.clone(),
                            name: d.name.clone(),
                            desktop_count: 2,
                        })
                        .collect(),
                    size_presets: panel.view.size_presets.clone(),
                    pinned_setups: openlogi_core::workspaces::pinned_setups(
                        &panel.view.app_pinned_setups,
                        &app_key,
                    )
                    .to_vec(),
                    ..MenuContext::default()
                };
                ws_menu::build(MenuTarget::SwitcherAppTile { app_key }, &ctx)
                    .into_iter()
                    .map(|e| e.command)
                    .collect()
            })
            .expect("read panel");
        assert!(matches!(
            ordered_cmds.first(),
            Some(MenuCommand::SwitcherApplyPin { pin_id: id, .. }) if *id == pin_id
        ));

        // With a tile hovered, a real "1" key press on the focused card applies
        // its first pin: the key event must reach the panel's handler.
        window
            .update(&mut vcx, |panel, window, cx| {
                panel.app_menu = None;
                panel.hovered = panel.view.rows.iter().find_map(|r| {
                    r.tiles
                        .iter()
                        .position(|t| matches!(t.entry, ViewEntry::App(_) | ViewEntry::Window(_)))
                        .map(|idx| (r.id, u16::try_from(idx).unwrap_or(0)))
                });
                window.focus(&panel.focus, cx);
            })
            .expect("hover a tile and focus the card");
        vcx.run_until_parked();
        vcx.simulate_keystrokes("1");
        vcx.run_until_parked();
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherWorkspace(
                SwitcherWorkspaceAction::ApplyAppPlacement { .. }
            ))
        ));
    }

    fn open_tile_menu(
        cx: &mut TestAppContext,
    ) -> (
        WindowHandle<Panel>,
        VisualTestContext,
        UnboundedReceiver<OverlayCommand>,
    ) {
        let mut view = sample_view(Presentation::Card);
        view.size_presets = default_window_size_presets();
        view.displays = vec![openlogi_core::switcher_layout::SwitcherDisplayItem {
            uuid: "DISP-2".to_owned(),
            name: "Display 2".to_owned(),
            is_main: false,
            desktops: 1,
        }];
        let (window, sent) = open(cx, view);
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        window
            .update(&mut vcx, |panel, _, cx| {
                panel.app_menu = Some(AppContextMenu {
                    app_id: "com.apple.Safari".to_owned(),
                    app_name: "Safari".to_owned(),
                    at: point(px(10.0), px(10.0)),
                    pin_mode: false,
                });
                cx.notify();
            })
            .expect("open a tile menu");
        vcx.run_until_parked();
        (window, vcx, sent)
    }

    /// The menu's first size entry, as the overlay builds it.
    /// The title a pinned size is stored under in these tests.
    const SETUP_TITLE: &str = "Test setup";

    fn first_size(panel: &Panel) -> ws_menu::MenuEntry {
        let menu = panel.app_menu.as_ref().expect("menu open");
        let ctx = panel.tile_menu_context(menu);
        ws_menu::build(
            MenuTarget::SwitcherAppTile {
                app_key: menu.app_id.clone(),
            },
            &ctx,
        )
        .into_iter()
        .find(|e| e.label_key == "workspaces.menu.size")
        .and_then(|e| e.children.into_iter().next())
        .expect("a size")
    }

    #[gpui::test]
    fn the_pins_switch_turns_pin_mode_on_and_off(cx: &mut TestAppContext) {
        let (window, mut vcx, _sent) = open_tile_menu(cx);
        let switch = vcx
            .debug_bounds("switcher-app-menu-pin-mode")
            .expect("the Pins switch is painted");
        click(&mut vcx, switch.center());
        let on = window
            .read_with(&vcx, |p, _| p.app_menu.as_ref().map(|m| m.pin_mode))
            .expect("read panel");
        assert_eq!(on, Some(true), "the menu stays open, in pin mode");
        click(&mut vcx, switch.center());
        let off = window
            .read_with(&vcx, |p, _| p.app_menu.as_ref().map(|m| m.pin_mode))
            .expect("read panel");
        assert_eq!(off, Some(false));
    }

    #[gpui::test]
    fn in_pin_mode_a_size_pins_then_unpins_and_the_menu_stays_open(cx: &mut TestAppContext) {
        let (window, mut vcx, mut sent) = open_tile_menu(cx);
        window
            .update(&mut vcx, |panel, _, _| {
                panel.app_menu.as_mut().expect("menu").pin_mode = true;
                let size = first_size(panel);
                assert_eq!(size.checked, Some(false));
                panel.activate_tile_menu_entry(&size, SETUP_TITLE);
            })
            .expect("pin a size");
        let Ok(OverlayCommand::SwitcherWorkspace(SwitcherWorkspaceAction::PinAppSetup {
            setup,
            ..
        })) = sent.try_recv()
        else {
            panic!("pinning sends PinAppSetup");
        };
        assert_eq!(setup.title.as_deref(), Some(SETUP_TITLE));
        window
            .update(&mut vcx, |panel, _, _| {
                assert!(panel.app_menu.is_some(), "the menu stays open");
                let size = first_size(panel);
                assert_eq!(size.checked, Some(true), "the star fills at once");
                panel.activate_tile_menu_entry(&size, SETUP_TITLE);
            })
            .expect("unpin it");
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherWorkspace(SwitcherWorkspaceAction::UnpinAppSetup { setup_id, .. }))
                if setup_id == setup.id
        ));
        let left = window
            .read_with(&vcx, |p, _| pinned_setups_of(p, "com.apple.Safari"))
            .expect("read panel");
        assert_eq!(left, 0);
    }

    fn pinned_setups_of(panel: &Panel, app: &str) -> usize {
        openlogi_core::workspaces::pinned_setups(&panel.view.app_pinned_setups, app).len()
    }

    #[gpui::test]
    fn outside_pin_mode_a_size_is_applied_and_the_menu_closes(cx: &mut TestAppContext) {
        let (window, mut vcx, mut sent) = open_tile_menu(cx);
        window
            .update(&mut vcx, |panel, _, _| {
                let size = first_size(panel);
                assert_eq!(size.checked, None, "no stars outside pin mode");
                panel.activate_tile_menu_entry(&size, SETUP_TITLE);
                assert!(panel.app_menu.is_none());
            })
            .expect("apply a size");
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherWorkspace(
                SwitcherWorkspaceAction::ApplyAppPlacement { .. }
            ))
        ));
    }

    #[gpui::test]
    fn escape_closes_the_tile_menu_then_the_card(cx: &mut TestAppContext) {
        let view = sample_view(Presentation::Card);
        let (window, mut sent) = open(cx, view);
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        window
            .update(&mut vcx, |panel, window, cx| {
                panel.app_menu = Some(AppContextMenu {
                    app_id: "com.apple.Safari".to_owned(),
                    app_name: "Safari".to_owned(),
                    at: point(px(10.0), px(10.0)),
                    pin_mode: false,
                });
                window.focus(&panel.focus, cx);
            })
            .expect("open a tile menu and focus the card");
        vcx.run_until_parked();
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        let menu_open = window
            .read_with(&vcx, |panel, _| panel.app_menu.is_some())
            .expect("read panel");
        assert!(!menu_open, "the first Escape closes the menu");
        assert!(sent.try_recv().is_err(), "the card stays open");
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(matches!(sent.try_recv(), Ok(OverlayCommand::CloseSwitcher)));
    }

    #[gpui::test]
    fn the_close_button_scales_with_the_card(cx: &mut TestAppContext) {
        let view = sample_view(Presentation::Card);
        let scale = 0.5;
        let close = view.close_rect();
        let centre = point(
            px(logical_px(close.x) + logical_px(close.w) / 2.0),
            px(logical_px(close.y) + logical_px(close.h) / 2.0),
        );
        let (window, mut sent) = open_scaled(cx, view, scale);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        click(&mut cx, centre);
        assert!(
            sent.try_recv().is_err(),
            "unscaled close offset misses at 0.5x scale"
        );
        click(&mut cx, point(centre.x * scale, centre.y * scale));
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
        let mut view = sample_view(Presentation::Card);
        view.page_scroll.enabled = true;
        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        let turn = ScrollEvent {
            position: point(px(50.0), px(50.0)),
            delta: ScrollDelta::Lines(point(0.0, -1.0)),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        };
        // One line notch (40 px) is below the 120 px threshold: no page change yet.
        cx.simulate_event(turn.clone());
        cx.run_until_parked();
        assert!(
            sent.try_recv().is_err(),
            "sub-threshold scroll must not turn page"
        );
        // Two more notches (120 px total) cross the threshold once.
        cx.simulate_event(turn.clone());
        cx.run_until_parked();
        sent.try_recv().unwrap_err();
        cx.simulate_event(turn.clone());
        cx.run_until_parked();
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherPage { page: 1 })
        ));
        // Further ticks inside the same gesture are absorbed.
        cx.simulate_event(turn);
        cx.run_until_parked();
        assert!(
            sent.try_recv().is_err(),
            "one gesture turns at most one page"
        );
    }

    #[gpui::test]
    fn disabled_page_scroll_never_pages(cx: &mut TestAppContext) {
        let mut view = sample_view(Presentation::Card);
        view.page_scroll.enabled = false;
        let (window, mut sent) = open(cx, view);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        let big_turn = ScrollEvent {
            position: point(px(50.0), px(50.0)),
            delta: ScrollDelta::Lines(point(0.0, -5.0)),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        };
        cx.simulate_event(big_turn);
        cx.run_until_parked();
        assert!(
            sent.try_recv().is_err(),
            "disabled page scroll must not turn page"
        );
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

    #[gpui::test]
    fn hover_is_cleared_when_switching_pages_or_losing_a_clickable_tile(cx: &mut TestAppContext) {
        let (commands, _sent) = mpsc::unbounded_channel();
        let view = sample_view(Presentation::Card);
        let row_id = view
            .rows
            .iter()
            .find(|row| !row.tiles.is_empty())
            .expect("sample view has a tile")
            .id;
        let frame = window_size(&view, 1.0);
        let mut panel = panel(view.clone(), commands, cx.update(|cx| cx.focus_handle()));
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

        // Moving away clears hovered and remembers the tile while it settles.
        cx.simulate_mouse_move(point(px(0.0), px(0.0)), None, Modifiers::default());
        cx.run_until_parked();
        let (effective, settling) = window
            .read_with(&cx, |panel, _| {
                (panel.effective_view().cursor, panel.settling)
            })
            .expect("panel is readable");
        assert_eq!(effective, None);
        assert_eq!(settling, Some((row_id, 0)));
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
        view.appearance.material = Material::Solid;
        assert_eq!(
            window_background(&view),
            WindowBackgroundAppearance::Transparent
        );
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
    fn dismiss_interactive_closes_click_mode_cards_and_leaves_hold_cards(cx: &mut TestAppContext) {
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
        sent.try_recv().unwrap_err();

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

    #[gpui::test]
    fn apply_view_starts_slide_on_page_change_and_honors_none(cx: &mut TestAppContext) {
        let (commands, _sent) = mpsc::unbounded_channel();
        let mut layout = SwitcherLayout::default_layout();
        let names = vec![String::new(), "Work".to_owned()];
        let page0 = layout.view_page(&SwitcherSources::sample(), &names, 0);
        let page1 = layout.view_page(&SwitcherSources::sample(), &names, 1);

        let mut p = panel(page0.clone(), commands, cx.update(|cx| cx.focus_handle()));
        let scale = p.scale;
        let frame = p.frame;
        assert!(p.slide.is_none());

        p.apply_view(page1, scale, frame);
        let slide = p.slide.as_ref().expect("page change retains outgoing view");
        assert_eq!(slide.dir, 1);

        layout.page_scroll.animation = PageAnimation::None;
        let mut page0_none = layout.view_page(&SwitcherSources::sample(), &names, 0);
        page0_none.page_scroll.animation = PageAnimation::None;
        p.apply_view(page0_none, scale, frame);
        assert!(p.slide.is_none(), "PageAnimation::None skips slide state");
    }

    #[test]
    fn spaces_ease_is_bounded_and_strictly_monotonic() {
        assert_eq!(spaces_ease(0.0, 0.36), 0.0);
        assert_eq!(spaces_ease(0.36, 0.36), 1.0);
        assert_eq!(spaces_ease(0.5, 0.36), 1.0);
        let mut prev = 0.0;
        for step in 1_u16..=36 {
            let v = spaces_ease(f32::from(step) * 0.01, 0.36);
            assert!(
                v > prev,
                "expected monotonic increase at step {step}: {v} <= {prev}"
            );
            assert!(v <= 1.0);
            prev = v;
        }
    }

    #[gpui::test]
    fn crossing_scroll_threshold_creates_pending_turn_that_apply_view_inherits(
        cx: &mut TestAppContext,
    ) {
        let (commands, mut sent) = mpsc::unbounded_channel();
        let layout = SwitcherLayout::default_layout();
        let names = vec![String::new(), "Work".to_owned()];
        let mut page0 = layout.view_page(&SwitcherSources::sample(), &names, 0);
        let mut page1 = layout.view_page(&SwitcherSources::sample(), &names, 1);
        page0.page_scroll.enabled = true;
        page1.page_scroll.enabled = true;

        let mut p = panel(page0, commands, cx.update(|cx| cx.focus_handle()));
        let scale = p.scale;
        let frame = p.frame;

        let sub = ScrollEvent {
            position: point(px(50.0), px(50.0)),
            delta: ScrollDelta::Pixels(point(px(0.0), px(-60.0))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        };
        p.scroll_page(&sub);
        p.visual_pull_frac = p.pull_frac;
        assert!(p.pending_page_turn.is_none());

        let commit = ScrollEvent {
            position: point(px(50.0), px(50.0)),
            delta: ScrollDelta::Pixels(point(px(0.0), px(-80.0))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        };
        p.scroll_page(&commit);
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherPage { page: 1 })
        ));
        let pending = p.pending_page_turn.as_ref().expect("pending turn recorded");
        assert_eq!((pending.from_page, pending.to_page), (0, 1));
        assert!(pending.from_pull_frac < 0.0);
        let started_at = pending.started_at;

        p.apply_view(page1, scale, frame);
        assert!(p.pending_page_turn.is_none());
        let slide = p.slide.as_ref().expect("slide started");
        assert_eq!(slide.started_at, started_at);
        assert!(slide.from_offset_px < 0.0);
        assert!(slide.from_tab_pos > 0.0);
    }

    fn clipboard_page_view(items_count: u64) -> CanvasView {
        use openlogi_core::clipboard::{ClipKind, ClipSummary, TextDirection};
        use openlogi_core::switcher_layout::CardSize;
        let first = SwitcherLayout::default_layout();
        let clip_layout = SwitcherLayout::clipboard_page(&first, 0, 0);
        let mut sources = SwitcherSources::default();
        sources.clipboard.enabled = true;
        sources.clipboard.items = (1..=items_count)
            .map(|id| ClipSummary {
                id,
                kind: ClipKind::Text,
                preview: format!("item {id}"),
                direction: TextDirection::default(),
                source_app_id: None,
                source_app_name: None,
                first_copied_ms: 0,
                last_copied_ms: 0,
                copy_count: 1,
                byte_size: 8,
                pin_key: None,
                custom_title: None,
                image_size: None,
                file_count: 0,
                swatch: None,
                thumbnail_path: None,
                preview_matches: Vec::new(),
                title_matches: Vec::new(),
                last_used_ms: None,
            })
            .collect();
        let names = vec![String::new(), String::new()];
        let mut view = clip_layout.view_page(&sources, &names, 1);
        view.interactive = true;
        view.clipboard_page = Some(1);
        let base_size = CardSize {
            w: view.w,
            h: view.h,
        };
        view.finish_clipboard_page(base_size);
        view
    }

    #[gpui::test]
    fn clicking_clipboard_item_pastes_and_copy_button_copies(cx: &mut TestAppContext) {
        let view = clipboard_page_view(3);
        let row = view
            .rows
            .iter()
            .find(|r| r.id == CLIPBOARD_PAGE_HISTORY_ROW)
            .expect("history row");
        let clip_layout = clipboard_section_layout(row).expect("layout");
        let first = clip_layout.items[0];
        let header = clip_layout.header.expect("header");
        let fh_rect = header.full_height.expect("full_height button");

        let (window, mut sent) = open(cx, view);
        let mut vcx = VisualTestContext::from_window(window.into(), cx);

        // Clicking item card (away from buttons) sends Paste.
        let card_left = point(
            px(logical_px(first.card.x + 12)),
            px(logical_px(first.card.y + first.card.h / 2)),
        );
        click(&mut vcx, card_left);
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherClipboard(
                SwitcherClipboardAction::Paste { id, plain: false }
            )) if id == first.id
        ));

        // Option-clicking item card sends Paste { plain: true }.
        vcx.run_until_parked();
        vcx.simulate_click(card_left, Modifiers::alt());
        vcx.run_until_parked();
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherClipboard(
                SwitcherClipboardAction::Paste { id, plain: true }
            )) if id == first.id
        ));

        // Clicking copy_btn sends Copy.
        click(
            &mut vcx,
            point(
                px(logical_px(first.copy_btn.x + first.copy_btn.w / 2)),
                px(logical_px(first.copy_btn.y + first.copy_btn.h / 2)),
            ),
        );
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherClipboard(
                SwitcherClipboardAction::Copy { id, plain: false }
            )) if id == first.id
        ));

        // Clicking header full-height button sends ToggleFullHeight.
        click(
            &mut vcx,
            point(
                px(logical_px(fh_rect.x + fh_rect.w / 2)),
                px(logical_px(fh_rect.y + fh_rect.h / 2)),
            ),
        );
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherClipboard(
                SwitcherClipboardAction::ToggleFullHeight
            ))
        ));
    }

    #[test]
    fn prepare_view_in_stretches_only_the_clipboard_page_to_80_percent() {
        let usable = Size::new(px(1440.0), px(900.0));
        let mut clip_view = clipboard_page_view(5);
        clip_view.presentation = Presentation::Card;
        clip_view.clipboard_full_height = true;
        let orig_h = clip_view.h;

        let mut main_view = clip_view.clone();
        main_view.page = 0;

        let (prepared_main, main_scale, main_frame) = prepare_view_in(main_view, usable);
        let (prepared_clip, clip_scale, clip_frame) = prepare_view_in(clip_view, usable);

        assert!((main_scale - clip_scale).abs() < f32::EPSILON);
        // On the Clipboard tab the card takes 80% of the screen's height; the
        // other pages keep their own size.
        assert_eq!(clip_frame.height, px(720.0));
        assert!(main_frame.height < clip_frame.height);
        assert_eq!(main_frame.width, clip_frame.width);
        assert_eq!(prepared_main.h, orig_h);
        assert!(prepared_clip.h > orig_h);
        assert!(logical_px(prepared_clip.h) * clip_scale <= 720.0);
        let history = prepared_clip
            .rows
            .iter()
            .find(|r| r.id == CLIPBOARD_PAGE_HISTORY_ROW)
            .expect("history row");
        assert!(history.body.h > 400);
    }

    #[gpui::test]
    fn horizontal_scroll_over_clipboard_section_turns_page_while_vertical_scrolls_items(
        cx: &mut TestAppContext,
    ) {
        let mut view = clipboard_page_view(30);
        view.page_scroll.enabled = true;
        let row = view
            .rows
            .iter()
            .find(|r| r.id == CLIPBOARD_PAGE_HISTORY_ROW)
            .expect("history row");
        let body = row.body;
        let over_body = point(
            px(logical_px(body.x + body.w / 2)),
            px(logical_px(body.y + body.h / 2)),
        );

        let (window, mut sent) = open(cx, view);
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();

        // Vertical wheel scrolls clipboard items, not the switcher page.
        vcx.simulate_event(ScrollEvent {
            position: over_body,
            delta: ScrollDelta::Lines(point(0.0, -3.0)),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        vcx.run_until_parked();
        sent.try_recv().unwrap_err();
        let scrolled = window
            .read_with(&vcx, |panel, _| {
                panel
                    .clip_scroll
                    .get(&CLIPBOARD_PAGE_HISTORY_ROW)
                    .copied()
                    .unwrap_or(0.0)
            })
            .expect("read panel");
        assert!(scrolled > 0.0, "vertical wheel must scroll clipboard list");

        // Predominantly horizontal scroll bubbles up to turn the switcher page back to 0.
        vcx.simulate_event(ScrollEvent {
            position: over_body,
            delta: ScrollDelta::Pixels(point(px(150.0), px(0.0))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        vcx.run_until_parked();
        assert!(matches!(
            sent.try_recv(),
            Ok(OverlayCommand::SwitcherPage { page: 0 })
        ));
    }
}
