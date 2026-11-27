//! The desktop switcher: one box per desktop of the pointer's display, the
//! current one highlighted, shown after Previous or Next Desktop.
//!
//! A box is a bare number, or, when the agent sent a [`DesktopSchema`], a small
//! map of its desktop: an outline per window at its scaled frame, tinted per
//! app, with the icons of the apps that take the most room beside the number.
//! A full-screen desktop shows its app's icon and name instead. The schema
//! never holds window titles, and a missing or unreadable one just leaves the
//! numbers.
//!
//! The agent decides what shows and for how long (a
//! [`NoticeKind::DesktopSwitch`] notice that lives for the hold plus the fade);
//! this module only draws it. A newer switch updates the open window in place
//! and restarts the fade, so rolling through several desktops moves the
//! highlight without the window closing and opening again.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, AnyWindowHandle, App, AppContext as _, Background,
    BoxShadow, Context, FontFeatures, FontWeight, Hsla, IntoElement, ParentElement, Pixels, Render,
    SharedString, Size, Styled, Window, WindowHandle, div, hsla, img, linear_color_stop,
    linear_gradient, point, prelude::FluentBuilder as _, px, size,
};
use openlogi_core::config::DesktopSwitcherSize;
use openlogi_core::desktop_schema::{DesktopSchema, MAX_ICONS, SchemaApp, tint_hue};
use openlogi_ipc::{DESKTOP_SWITCH_FADE, DESKTOP_SWITCH_HOLD, Notice, NoticeKind};
use openlogi_ui::switcher_card::try_icon_palette;
use tracing::warn;

use crate::platform::NoticePlacement;

/// The most boxes drawn. macOS offers sixteen desktops at most.
const MAX_BOXES: u16 = 16;
const BOX_SIZE: f32 = 40.0;
const BOX_GAP: f32 = 8.0;
/// Padding of the card around the boxes, and clear space for its shadow.
const CARD_PAD: f32 = 14.0;
const INSET: f32 = 12.0;

/// A mapped box: the map of the windows, then a row with the number and icons.
const MAP_W: f32 = 96.0;
const MAP_H: f32 = 60.0;
const TILE_PAD: f32 = 6.0;
const TILE_W: f32 = MAP_W + 2.0 * TILE_PAD;
const ROW_H: f32 = 22.0;
const TILE_H: f32 = TILE_PAD + MAP_H + 4.0 + ROW_H + TILE_PAD;
const ICON: f32 = 18.0;
const BIG_ICON: f32 = 30.0;
/// A window outline is never thinner than this, so a sliver stays visible.
const MIN_OUTLINE: f32 = 3.0;
/// Past this many desktops the mapped row would outgrow a display, so the
/// boxes stay plain numbers.
const MAX_MAPPED_BOXES: u16 = 10;

const CARD: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.10,
    a: 0.94,
};
const IDLE_BOX: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.24,
    a: 1.0,
};
const IDLE_TEXT: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.70,
    a: 1.0,
};
const CURRENT_BOX: Hsla = Hsla {
    h: 0.58,
    s: 0.75,
    l: 0.56,
    a: 1.0,
};
/// Behind a desktop's window outlines.
const MAP_BACKDROP: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.15,
    a: 1.0,
};
/// Behind an idle box's number, in a mapped box.
const IDLE_TEXT_BACKING: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.32,
    a: 1.0,
};
const CURRENT_TEXT: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 1.0,
    a: 1.0,
};

/// What the switcher shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Switcher {
    /// The notice's id: new for every switch, so each one restarts the fade.
    pub(crate) serial: u64,
    pub(crate) count: u16,
    /// The current desktop, counted from 1.
    pub(crate) current: u16,
    /// What each desktop holds, when the agent could read it.
    pub(crate) schema: Option<Arc<DesktopSchema>>,
    /// How large the boxes and their map are drawn.
    pub(crate) size: DesktopSwitcherSize,
}

/// Take the switcher out of the agent's notices. Returns the newest one and
/// the other notices, which are cards for the notice shelf.
pub(crate) fn split(notices: Vec<Notice>) -> (Option<Switcher>, Vec<Notice>) {
    let mut switcher = None;
    let mut cards = Vec::with_capacity(notices.len());
    for notice in notices {
        match notice.kind {
            NoticeKind::DesktopSwitch {
                count,
                current,
                schema,
                size,
            } => {
                switcher = Some(Switcher {
                    serial: notice.id,
                    count,
                    current,
                    schema: schema.map(Arc::new),
                    size,
                });
            }
            NoticeKind::LowBattery { .. } | NoticeKind::ClipboardCopiedOnly { .. } => {
                cards.push(notice);
            }
            // Drawn by `app_switcher`, not here, until its module is wired in.
            NoticeKind::AppSwitcher { .. } | NoticeKind::AppCanvas { .. } => {}
        }
    }
    (switcher, cards)
}

/// The window's opacity `elapsed` after a switch: fully visible for the hold,
/// then fading linearly to nothing.
fn opacity(elapsed: Duration) -> f32 {
    let into_fade = elapsed.saturating_sub(DESKTOP_SWITCH_HOLD);
    (1.0 - into_fade.as_secs_f32() / DESKTOP_SWITCH_FADE.as_secs_f32()).clamp(0.0, 1.0)
}

fn boxes(switcher: &Switcher) -> u16 {
    switcher.count.clamp(1, MAX_BOXES)
}

/// Whether the boxes map their desktops.
fn mapped(switcher: &Switcher) -> bool {
    switcher.schema.is_some() && boxes(switcher) <= MAX_MAPPED_BOXES
}

/// What decides the window's size, with the size setting: two switchers with
/// the same shape and size fit the same window, so the open one is updated in
/// place. Whether a report carries
/// the schema is deliberately not part of it: a roll mixes mapped and plain
/// reports, and the window must never be replaced mid-roll. A row that can be
/// mapped always gets the mapped size; its plain boxes sit centred inside it.
fn shape(switcher: &Switcher) -> (u16, bool) {
    let boxes = boxes(switcher);
    (boxes, boxes <= MAX_MAPPED_BOXES)
}

/// The standard geometry scaled to one switcher size. The overlay draws every
/// length through it, so the whole switcher grows and shrinks together.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Scale(f32);

impl Scale {
    fn of(size: DesktopSwitcherSize) -> Self {
        Self(size.scale())
    }

    /// A standard length, scaled.
    fn len(self, standard: f32) -> f32 {
        standard * self.0
    }

    /// A standard length, scaled, as pixels.
    fn px(self, standard: f32) -> Pixels {
        px(self.len(standard))
    }
}

/// The width and height of one box.
fn tile_size(mapped: bool, scale: Scale) -> (f32, f32) {
    if mapped {
        (scale.len(TILE_W), scale.len(TILE_H))
    } else {
        (scale.len(BOX_SIZE), scale.len(BOX_SIZE))
    }
}

fn window_size((boxes, mapped): (u16, bool), scale: Scale) -> Size<Pixels> {
    let boxes = f32::from(boxes);
    let (tile_w, tile_h) = tile_size(mapped, scale);
    let gap = scale.len(BOX_GAP);
    let pad = scale.len(CARD_PAD + INSET);
    size(
        px(boxes * tile_w + (boxes - 1.0) * gap + 2.0 * pad),
        px(tile_h + 2.0 * pad),
    )
}

/// One window of a desktop's map.
#[derive(Clone, Debug, PartialEq)]
struct Outline {
    hue: f32,
    /// Two-stop `(primary, secondary)` palette auto-detected from the owning
    /// app's icon PNG when available on disk.
    palette: Option<(Hsla, Hsla)>,
    /// `[x, y, width, height]` in the map, in points.
    rect: [f32; 4],
}

/// What a mapped box draws besides its number.
#[derive(Clone, Debug, PartialEq)]
enum Contents {
    /// Window outlines, back to front, and the icons of the biggest apps.
    Windows {
        outlines: Vec<Outline>,
        icons: Vec<Option<PathBuf>>,
    },
    /// An app's full-screen desktop.
    Fullscreen { name: String, icon: Option<PathBuf> },
}

/// What desktop `index` (from 0) draws. An empty desktop is an empty map.
fn contents(schema: &DesktopSchema, index: usize) -> Contents {
    let top = schema.top_apps(index, MAX_ICONS);
    let icon_of = |app: &SchemaApp| app.icon.as_ref().map(PathBuf::from);
    let space = schema.spaces.get(index);
    if space.is_some_and(|space| space.fullscreen)
        && let Some(app) = top.first()
    {
        return Contents::Fullscreen {
            name: app.name.clone(),
            icon: icon_of(app),
        };
    }
    let outlines = space
        .map(|space| {
            // The schema is front-most first; painted back to front.
            space
                .windows
                .iter()
                .rev()
                .filter_map(|window| {
                    let app = schema.app(window.app)?;
                    let palette = try_icon_palette(app.icon.as_deref());
                    let hue = palette.map_or_else(|| tint_hue(&app.id), |(primary, _)| primary.h);
                    Some(Outline {
                        hue,
                        palette,
                        rect: window.frame.scaled(MAP_W, MAP_H, MIN_OUTLINE),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Contents::Windows {
        outlines,
        icons: top.into_iter().map(icon_of).collect(),
    }
}

fn tnum() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

fn icon_element(path: &Path, side: f32) -> AnyElement {
    let color_path = path.with_extension("color.png");
    let chosen = if color_path.is_file() {
        color_path
    } else {
        path.to_path_buf()
    };
    img(chosen).w(px(side)).h(px(side)).into_any_element()
}

/// The dominant two-stop app-icon palette for a desktop tile, extracted from
/// its fullscreen app icon or its frontmost / largest windows' app icons.
fn dominant_palette(contents: &Contents) -> Option<(Hsla, Hsla)> {
    match contents {
        Contents::Fullscreen { icon, .. } => {
            try_icon_palette(icon.as_deref().and_then(Path::to_str))
        }
        Contents::Windows { outlines, icons } => {
            let primary_pair = icons
                .iter()
                .flatten()
                .find_map(|path| try_icon_palette(path.to_str()))
                .or_else(|| outlines.last().and_then(|outline| outline.palette))
                .or_else(|| {
                    outlines.last().map(|outline| {
                        (
                            hsla(outline.hue, 0.76, 0.54, 1.0),
                            hsla((outline.hue + 0.06).fract(), 0.80, 0.42, 1.0),
                        )
                    })
                })?;
            let (c1, default_c2) = primary_pair;
            let distinct_second = outlines
                .iter()
                .rev()
                .filter_map(|outline| outline.palette.map(|(p, _)| p))
                .chain(
                    icons
                        .iter()
                        .flatten()
                        .filter_map(|path| try_icon_palette(path.to_str()).map(|(p, _)| p)),
                )
                .find(|p| {
                    let diff = (p.h - c1.h).abs();
                    diff.min(1.0 - diff) > 0.055
                });
            Some((c1, distinct_second.unwrap_or(default_c2)))
        }
    }
}

/// Renders one scaled window outline inside a desktop's mini-map using the
/// owning app's extracted original icon colour palette.
fn window_outline_element(outline: &Outline, is_current: bool, scale: Scale) -> impl IntoElement {
    let [x, y, width, height] = outline.rect;
    let (c1, c2) = outline.palette.unwrap_or_else(|| {
        (
            hsla(outline.hue, 0.78, 0.56, 1.0),
            hsla((outline.hue + 0.05).fract(), 0.80, 0.44, 1.0),
        )
    });
    let (fill_a1, fill_a2) = if is_current {
        (0.88, 0.70)
    } else {
        (0.54, 0.38)
    };
    let fill = linear_gradient(
        135.0,
        linear_color_stop(
            Hsla {
                s: c1.s.clamp(0.66, 0.95),
                l: c1.l.clamp(0.45, 0.60),
                a: fill_a1,
                ..c1
            },
            0.0,
        ),
        linear_color_stop(
            Hsla {
                s: c2.s.clamp(0.62, 0.92),
                l: c2.l.clamp(0.35, 0.52),
                a: fill_a2,
                ..c2
            },
            1.0,
        ),
    );
    div()
        .absolute()
        .left(scale.px(x))
        .top(scale.px(y))
        .w(scale.px(width))
        .h(scale.px(height))
        .rounded(scale.px(2.5))
        .overflow_hidden()
        // Fill alone tells the windows apart; a frame around each one, inside
        // the map's and the tile's, reads as boxes in boxes.
        .bg(fill)
        .when(height >= 8.0, |window_box| {
            window_box.child(div().w_full().h(px(1.0)).bg(hsla(
                0.0,
                0.0,
                1.0,
                if is_current { 0.30 } else { 0.16 },
            )))
        })
}

/// A 135° diagonal gradient blending `c1` and `c2` at controlled saturation,
/// lightness, and alpha.
fn diagonal_wash(c1: Hsla, c2: Hsla, sat_scale: f32, l1: f32, l2: f32, alpha: f32) -> Background {
    linear_gradient(
        135.0,
        linear_color_stop(
            Hsla {
                s: (c1.s * sat_scale).clamp(0.10, 0.96),
                l: l1,
                a: alpha,
                ..c1
            },
            0.0,
        ),
        linear_color_stop(
            Hsla {
                s: (c2.s * (sat_scale * 0.94)).clamp(0.08, 0.92),
                l: l2,
                a: alpha,
                ..c2
            },
            1.0,
        ),
    )
}

/// The inner mini-map or full-screen stage of a mapped desktop tile.
fn mapped_face(
    contents: &Contents,
    dominant: Option<(Hsla, Hsla)>,
    is_current: bool,
    scale: Scale,
) -> AnyElement {
    match contents {
        Contents::Windows { outlines, .. } => {
            let map_bg: Background = match (dominant, is_current) {
                (Some((c1, c2)), true) => diagonal_wash(c1, c2, 0.72, 0.22, 0.15, 1.0),
                (Some((c1, c2)), false) => diagonal_wash(c1, c2, 0.22, 0.14, 0.11, 1.0),
                (None, _) => MAP_BACKDROP.into(),
            };
            div()
                .relative()
                .w(scale.px(MAP_W))
                .h(scale.px(MAP_H))
                .rounded(scale.px(5.0))
                .overflow_hidden()
                .bg(map_bg)
                .children(
                    outlines
                        .iter()
                        .map(|outline| window_outline_element(outline, is_current, scale)),
                )
                .into_any_element()
        }
        Contents::Fullscreen { name, icon } => {
            // No box of its own: the icon and name sit on the tile, whose wash
            // already carries the app's colours.
            div()
                .w(scale.px(MAP_W))
                .h(scale.px(MAP_H))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(scale.px(3.0))
                .children(
                    icon.as_ref()
                        .map(|icon| icon_element(icon, scale.len(BIG_ICON))),
                )
                .child(
                    div()
                        .max_w(scale.px(MAP_W - 8.0))
                        .truncate()
                        .font_weight(if is_current {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_size(scale.px(10.0))
                        .text_color(if is_current { CURRENT_TEXT } else { IDLE_TEXT })
                        .child(SharedString::from(name.clone())),
                )
                .into_any_element()
        }
    }
}

/// The desktop number badge pill in the bottom bar of a mapped tile.
fn number_pill(
    number: u16,
    is_current: bool,
    dominant: Option<(Hsla, Hsla)>,
    scale: Scale,
) -> impl IntoElement {
    let pill_bg: Background = if is_current {
        dominant.map_or_else(
            || CURRENT_BOX.into(),
            |(c1, c2)| {
                linear_gradient(
                    135.0,
                    linear_color_stop(
                        Hsla {
                            s: c1.s.clamp(0.75, 0.98),
                            l: c1.l.clamp(0.48, 0.60),
                            ..c1
                        },
                        0.0,
                    ),
                    linear_color_stop(
                        Hsla {
                            s: c2.s.clamp(0.70, 0.94),
                            l: c2.l.clamp(0.38, 0.52),
                            ..c2
                        },
                        1.0,
                    ),
                )
            },
        )
    } else {
        IDLE_TEXT_BACKING.into()
    };
    let text = if is_current { CURRENT_TEXT } else { IDLE_TEXT };
    div()
        .min_w(scale.px(ROW_H))
        .h(scale.px(ROW_H - 4.0))
        .px(scale.px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(scale.px(7.0))
        .font_weight(if is_current {
            FontWeight::BOLD
        } else {
            FontWeight::SEMIBOLD
        })
        .font_features(tnum())
        .text_size(scale.px(12.0))
        .bg(pill_bg)
        .text_color(text)
        .child(number.to_string())
}

/// One mapped box.
fn mapped_tile(
    number: u16,
    is_current: bool,
    contents: &Contents,
    scale: Scale,
) -> impl IntoElement {
    let dominant = dominant_palette(contents);
    let face = mapped_face(contents, dominant, is_current, scale);
    let icons: &[Option<PathBuf>] = match contents {
        Contents::Windows { icons, .. } => icons,
        Contents::Fullscreen { .. } => &[],
    };
    let tile_bg: Background = match (dominant, is_current) {
        (Some((c1, c2)), true) => diagonal_wash(
            c1,
            c2,
            0.94,
            c1.l.clamp(0.40, 0.52),
            c2.l.clamp(0.28, 0.40),
            0.98,
        ),
        (Some((c1, c2)), false) => diagonal_wash(c1, c2, 0.22, 0.20, 0.16, 0.94),
        (None, true) => linear_gradient(
            135.0,
            linear_color_stop(hsla(0.58, 0.72, 0.44, 0.98), 0.0),
            linear_color_stop(hsla(0.60, 0.68, 0.32, 0.98), 1.0),
        ),
        (None, false) => IDLE_BOX.into(),
    };
    let border_colour = if is_current {
        dominant.map_or(hsla(0.58, 0.90, 0.72, 1.0), |(c1, _)| Hsla {
            s: (c1.s + 0.14).min(1.0),
            l: (c1.l + 0.26).clamp(0.72, 0.88),
            a: 1.0,
            ..c1
        })
    } else {
        dominant.map_or(hsla(0.0, 0.0, 1.0, 0.09), |(c1, _)| Hsla {
            s: (c1.s * 0.35).clamp(0.12, 0.40),
            l: 0.34,
            a: 0.28,
            ..c1
        })
    };
    let glow_colour = dominant.map_or(CURRENT_BOX, |(c1, _)| c1);
    div()
        .relative()
        .w(scale.px(TILE_W))
        .h(scale.px(TILE_H))
        .p(scale.px(TILE_PAD))
        .flex()
        .flex_col()
        .gap(scale.px(4.0))
        .rounded(scale.px(9.0))
        // One frame in the whole card: the ring of the desktop you are on.
        .when(is_current, |tile| tile.border(px(2.0)).border_color(border_colour))
        .bg(tile_bg)
        .opacity(if is_current { 1.0 } else { 0.82 })
        .when(is_current, |tile| {
            tile.shadow(vec![
                BoxShadow {
                    color: Hsla {
                        a: 0.52,
                        ..glow_colour
                    },
                    offset: point(px(0.0), px(3.0)),
                    blur_radius: scale.px(14.0),
                    spread_radius: px(0.5),
                    inset: false,
                },
                BoxShadow {
                    color: hsla(0.0, 0.0, 0.0, 0.38),
                    offset: point(px(0.0), px(2.0)),
                    blur_radius: scale.px(6.0),
                    spread_radius: px(0.0),
                    inset: false,
                },
            ])
        })
        .child(face)
        .child(
            div()
                .h(scale.px(ROW_H))
                .flex()
                .flex_row()
                .items_center()
                .gap(scale.px(4.0))
                .child(number_pill(number, is_current, dominant, scale))
                .children(icons.iter().filter_map(|icon| {
                    icon.as_ref()
                        .map(|icon| icon_element(icon, scale.len(ICON)))
                })),
        )
}

/// The switcher window's view.
pub(crate) struct SwitcherView {
    switcher: Switcher,
}

impl Render for SwitcherView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let (serial, current) = (self.switcher.serial, self.switcher.current);
        let scale = Scale::of(self.switcher.size);
        let schema = self
            .switcher
            .schema
            .clone()
            .filter(|_| mapped(&self.switcher));
        let row = div()
            .relative()
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_center()
            .gap(scale.px(BOX_GAP))
            .p(scale.px(CARD_PAD))
            .rounded(scale.px(15.0))
            .border_1()
            .border_color(hsla(0.0, 0.0, 1.0, 0.13))
            .bg(CARD)
            .shadow(vec![
                BoxShadow {
                    color: hsla(0.0, 0.0, 0.0, 0.45),
                    offset: point(px(0.0), px(10.0)),
                    blur_radius: px(24.0),
                    spread_radius: px(-2.0),
                    inset: false,
                },
                BoxShadow {
                    color: hsla(0.0, 0.0, 0.0, 0.25),
                    offset: point(px(0.0), px(2.0)),
                    blur_radius: px(6.0),
                    spread_radius: px(0.0),
                    inset: false,
                },
            ])
            .child(
                div()
                    .absolute()
                    .left(scale.px(12.0))
                    .right(scale.px(12.0))
                    .top(px(0.0))
                    .h(px(1.0))
                    .bg(hsla(0.0, 0.0, 1.0, 0.20)),
            )
            .children((1..=boxes(&self.switcher)).map(|number| {
                let is_current = number == current;
                if let Some(schema) = &schema {
                    let contents = contents(schema, usize::from(number - 1));
                    return mapped_tile(number, is_current, &contents, scale).into_any_element();
                }
                div()
                    .w(scale.px(BOX_SIZE))
                    .h(scale.px(BOX_SIZE))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(scale.px(9.0))
                    .when(is_current, |tile| {
                        tile.border(px(2.0))
                            .border_color(hsla(0.58, 0.85, 0.70, 1.0))
                    })
                    .font_weight(FontWeight::SEMIBOLD)
                    .font_features(tnum())
                    .bg(if is_current {
                        linear_gradient(
                            135.0,
                            linear_color_stop(CURRENT_BOX, 0.0),
                            linear_color_stop(hsla(0.61, 0.78, 0.44, 1.0), 1.0),
                        )
                    } else {
                        IDLE_BOX.into()
                    })
                    .text_color(if is_current { CURRENT_TEXT } else { IDLE_TEXT })
                    .child(number.to_string())
                    .into_any_element()
            }));
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(row)
            // A new serial is a new animation: each switch holds the box fully
            // visible again before it fades.
            .with_animation(
                ("desktop-switch", serial),
                Animation::new(DESKTOP_SWITCH_HOLD + DESKTOP_SWITCH_FADE),
                |element, progress| {
                    let total = DESKTOP_SWITCH_HOLD + DESKTOP_SWITCH_FADE;
                    element.opacity(opacity(total.mul_f32(progress)))
                },
            )
    }
}

fn open_windows(cx: &App) -> Vec<WindowHandle<SwitcherView>> {
    cx.windows()
        .iter()
        .filter_map(AnyWindowHandle::downcast::<SwitcherView>)
        .collect()
}

/// Hide a switcher window so the next switch can show it again, or close it
/// where the platform cannot hide a window.
fn park_or_close(cx: &mut App, view: &WindowHandle<SwitcherView>) {
    let parked = view
        .update(cx, |_, window, _| {
            crate::platform::set_window_visible(window, false)
        })
        .unwrap_or(false);
    if !parked {
        let _ = view.update(cx, |_, window, _| window.remove_window());
    }
}

/// Show `shown`, or hide the switcher when it is `None`.
///
/// A switch that leaves the number of desktops as it was updates the open
/// window in place; otherwise the window is replaced.
pub(crate) fn present(cx: &mut App, shown: Option<Switcher>) {
    let open = open_windows(cx);
    let Some(switcher) = shown else {
        for view in open {
            park_or_close(cx, &view);
        }
        return;
    };
    let here = crate::platform::cursor_display(cx);
    tracing::info!(
        count = switcher.count,
        current = switcher.current,
        cursor_display = ?here,
        open_windows = open.len(),
        "desktop switcher: present"
    );
    let mut reused = false;
    for view in open {
        // A window must be on the cursor's display to be reused. Ask the window
        // where it is now rather than where it opened: a parked window keeps its
        // global frame when displays are plugged in or rearranged, so the display
        // it opened on can since have moved out from under it.
        let (window_display, same_row) = view
            .update(cx, |view, window, cx| {
                // GPUI caches the window's display and refreshes it only on a
                // bounds change, which a hidden window never gets.
                window.bounds_changed(cx);
                let live = window.display(cx).map(|display| display.id());
                let same_row = shape(&view.switcher) == shape(&switcher)
                    && view.switcher.size == switcher.size
                    // Windows cannot tell displays apart (`here` is `None`).
                    && here.is_none_or(|here| live == Some(here));
                (Some(live), same_row)
            })
            .unwrap_or((None, false));
        tracing::info!(
            window_display = ?window_display,
            reused = same_row && !reused,
            "desktop switcher: existing window"
        );
        if same_row && !reused {
            let next = switcher.clone();
            let updated = view
                .update(cx, |view, _, cx| {
                    view.switcher = next;
                    cx.notify();
                })
                .is_ok();
            if updated {
                // Ordering the window front re-enters GPUI through AppKit, which
                // panics with "RefCell already borrowed" inside this update, so
                // show it once the update has returned.
                cx.defer(move |cx| {
                    let _ = view.update(cx, |_, window, _| {
                        crate::platform::set_window_visible(window, true);
                    });
                });
            }
            reused = updated;
        } else {
            park_or_close(cx, &view);
        }
    }
    if reused {
        return;
    }
    // Centred like the system app switcher; Windows keeps its taskbar-anchored notice spot.
    #[cfg(not(target_os = "windows"))]
    let scale = Scale::of(switcher.size);
    let mut placement = NoticePlacement::capture_centred(cx, window_size(shape(&switcher), scale));
    #[cfg(target_os = "windows")]
    let mut placement = match NoticePlacement::capture(cx, window_size(shape(&switcher), scale)) {
        Ok(placement) => placement,
        Err(error) => {
            warn!(%error, "could not locate the desktop switcher display");
            return;
        }
    };
    let alternatives = placement
        .openings()
        .into_iter()
        .map(|options| vec![options])
        .collect();
    let opened = crate::platform::open_first(alternatives, |options| {
        cx.open_window(options, |_, cx| {
            cx.new(|_| SwitcherView {
                switcher: switcher.clone(),
            })
        })
    });
    let Some(handle) = opened else {
        return;
    };
    let placed = handle
        .update(cx, |_, window, cx| {
            // macOS: the window is already a PopUp that joins every Space, so
            // there is nothing to restyle here (restyling inside this update is
            // what re-entered GPUI).
            #[cfg(target_os = "windows")]
            let shown = placement.show(window).map(|()| window.bounds_changed(cx));
            #[cfg(not(target_os = "windows"))]
            let shown = {
                window.bounds_changed(cx);
                Ok(())
            };
            shown
        })
        .and_then(std::convert::identity);
    if let Err(error) = placed {
        warn!(%error, "could not position the desktop switcher window");
        let _ = handle.update(cx, |_, window, _| window.remove_window());
        return;
    }
    // Outside the update above, as the app switcher does: without it macOS
    // keeps the window's own shadow and outline, a second frame around the
    // card as big as the whole window.
    #[cfg(not(target_os = "windows"))]
    cx.defer(|_| crate::platform::configure_windows());
}

#[cfg(test)]
mod tests {
    use openlogi_core::config::DesktopSwitcherSize;
    use openlogi_core::desktop_schema::{SchemaWindow, SpaceSchema, UnitRect};
    use openlogi_core::device::{BatteryInfo, BatteryLevel, BatteryStatus, DeviceKind};

    use super::*;

    fn low_battery(id: u64) -> Notice {
        Notice {
            id,
            kind: NoticeKind::LowBattery {
                name: None,
                kind: DeviceKind::Mouse,
                battery: BatteryInfo {
                    percentage: Some(10),
                    level: BatteryLevel::Low,
                    status: BatteryStatus::Discharging,
                },
            },
        }
    }

    fn switch(id: u64, count: u16, current: u16) -> Notice {
        Notice {
            id,
            kind: NoticeKind::DesktopSwitch {
                count,
                current,
                schema: None,
                size: DesktopSwitcherSize::Medium,
            },
        }
    }

    #[test]
    fn the_switcher_is_kept_apart_from_the_cards() {
        let (switcher, cards) = split(vec![low_battery(1), switch(2, 4, 3), switch(3, 4, 2)]);
        assert_eq!(
            switcher,
            Some(Switcher {
                serial: 3,
                count: 4,
                current: 2,
                schema: None,
                size: DesktopSwitcherSize::Medium,
            }),
            "the newest switch shows"
        );
        assert_eq!(cards, vec![low_battery(1)]);
        assert_eq!(split(Vec::new()), (None, Vec::new()));
    }

    #[test]
    fn it_holds_then_fades_to_nothing() {
        assert!((opacity(Duration::ZERO) - 1.0).abs() < f32::EPSILON);
        assert!((opacity(DESKTOP_SWITCH_HOLD) - 1.0).abs() < f32::EPSILON);
        let midway = opacity(DESKTOP_SWITCH_HOLD + DESKTOP_SWITCH_FADE / 2);
        assert!((midway - 0.5).abs() < 0.01, "{midway}");
        assert!(opacity(DESKTOP_SWITCH_HOLD + DESKTOP_SWITCH_FADE).abs() < f32::EPSILON);
    }

    fn plain(count: u16) -> Switcher {
        Switcher {
            serial: 1,
            count,
            current: 2,
            schema: None,
            size: DesktopSwitcherSize::Medium,
        }
    }

    #[test]
    fn the_row_never_exceeds_the_boxes_macos_offers() {
        assert_eq!(boxes(&plain(40)), MAX_BOXES);
        assert_eq!(boxes(&plain(0)), 1);
    }

    fn app(id: &str, name: &str, icon: Option<&str>) -> SchemaApp {
        SchemaApp {
            id: id.into(),
            name: name.into(),
            icon: icon.map(str::to_owned),
        }
    }

    fn window(app: u16, x: u16, y: u16, width: u16, height: u16) -> SchemaWindow {
        SchemaWindow {
            app,
            frame: UnitRect {
                x,
                y,
                width,
                height,
            },
        }
    }

    fn schema() -> DesktopSchema {
        DesktopSchema {
            apps: vec![
                app("com.a", "A", Some("/icons/a.png")),
                app("com.b", "B", None),
            ],
            spaces: vec![
                SpaceSchema {
                    fullscreen: false,
                    windows: vec![window(1, 500, 0, 500, 1000), window(0, 0, 0, 600, 1000)],
                },
                SpaceSchema {
                    fullscreen: true,
                    windows: vec![window(1, 0, 0, 1000, 1000)],
                },
                SpaceSchema::default(),
            ],
        }
    }

    #[test]
    fn a_desktop_maps_its_windows_back_to_front_with_the_biggest_icons() {
        let Contents::Windows { outlines, icons } = contents(&schema(), 0) else {
            panic!("a windowed desktop maps its windows");
        };
        assert_eq!(outlines.len(), 2);
        // Painted back to front: the schema's last (rear) window first.
        assert_eq!(outlines[0].rect, [0.0, 0.0, 0.6 * MAP_W, MAP_H]);
        assert_eq!(outlines[1].rect, [0.5 * MAP_W, 0.0, 0.5 * MAP_W, MAP_H]);
        assert!((outlines[0].hue - tint_hue("com.a")).abs() < f32::EPSILON);
        assert_eq!(icons, vec![Some(PathBuf::from("/icons/a.png")), None]);
    }

    #[test]
    fn a_fullscreen_desktop_shows_its_app() {
        assert_eq!(
            contents(&schema(), 1),
            Contents::Fullscreen {
                name: "B".into(),
                icon: None
            }
        );
    }

    #[test]
    fn an_empty_or_unknown_desktop_is_an_empty_map() {
        for index in [2, 9] {
            assert_eq!(
                contents(&schema(), index),
                Contents::Windows {
                    outlines: Vec::new(),
                    icons: Vec::new()
                }
            );
        }
    }

    #[test]
    fn a_window_naming_an_app_outside_the_table_is_not_drawn() {
        let mut hostile = schema();
        hostile.spaces[0].windows.push(window(77, 0, 0, 1000, 1000));
        let Contents::Windows { outlines, .. } = contents(&hostile, 0) else {
            panic!("windowed");
        };
        assert_eq!(outlines.len(), 2);
    }

    #[test]
    fn consecutive_reports_with_and_without_schema_reuse_one_window() {
        let with = Switcher {
            schema: Some(Arc::new(schema())),
            ..plain(4)
        };
        for count in 1..=MAX_MAPPED_BOXES + 3 {
            let (plain_report, mapped_report) = (
                Switcher {
                    count,
                    ..plain(count)
                },
                Switcher {
                    count,
                    ..with.clone()
                },
            );
            assert_eq!(shape(&plain_report), shape(&mapped_report), "{count}");
            assert_eq!(
                window_size(shape(&plain_report), Scale::of(DesktopSwitcherSize::Medium)),
                window_size(
                    shape(&mapped_report),
                    Scale::of(DesktopSwitcherSize::Medium)
                )
            );
        }
    }

    #[test]
    fn mapped_boxes_size_the_window_and_too_many_stay_plain() {
        let mut mapped_switcher = plain(4);
        mapped_switcher.schema = Some(Arc::new(schema()));
        assert_eq!(shape(&mapped_switcher), (4, true));
        assert_eq!(
            shape(&plain(4)),
            (4, true),
            "schema presence keeps the size"
        );
        let wide = Switcher {
            count: MAX_MAPPED_BOXES + 1,
            ..mapped_switcher
        };
        assert_eq!(shape(&wide), (MAX_MAPPED_BOXES + 1, false));
        let medium = Scale::of(DesktopSwitcherSize::Medium);
        let (plain_w, mapped_w) = (
            window_size((3, false), medium).width,
            window_size((3, true), medium).width,
        );
        assert!(mapped_w > plain_w);
    }

    #[test]
    fn the_size_setting_scales_the_whole_switcher() {
        let width = |size| window_size((3, true), Scale::of(size)).width;
        let widths = DesktopSwitcherSize::ALL.map(width);
        assert!(
            widths.windows(2).all(|pair| pair[0] < pair[1]),
            "{widths:?} must grow from the smallest size to the largest"
        );
        assert_eq!(
            width(DesktopSwitcherSize::Medium),
            window_size((3, true), Scale(1.0)).width
        );
    }

    #[test]
    fn real_app_icons_drive_window_outline_and_desktop_tile_colours() {
        let fallback = contents(&schema(), 0);
        let Some((dom_c1, _)) = dominant_palette(&fallback) else {
            panic!("windowed desktop resolves a dominant palette");
        };
        assert!((dom_c1.h - tint_hue("com.b")).abs() < f32::EPSILON);
    }
}
