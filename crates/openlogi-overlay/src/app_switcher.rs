//! The app switcher: the rows of tiles drawn while the switcher button is held
//! and the mouse has moved.
//!
//! The agent decides what the card holds and which tile the pointer is on; this
//! module only places the card. The card is drawn by
//! [`openlogi_ui::switcher_card::canvas_card`], which the designer's preview also
//! uses, so the two stay identical. The card is shown at the layout's size,
//! capped at 80% of the display's usable area, and centred. It closes when the
//! agent stops sending the notice, which it does when the press ends.

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, IntoElement, ParentElement, Pixels, Render,
    SharedString, Size, Styled, Window, WindowHandle, div, px,
};
use openlogi_core::switcher_layout::{CanvasView, RowKind, ViewRow, fit, logical_px};
use openlogi_ipc::{Notice, NoticeKind};
use openlogi_ui::switcher_card::canvas_card;
use tracing::warn;

use crate::platform::NoticePlacement;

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

/// The switcher window's view: the canvas and the scale it is drawn at.
pub(crate) struct Panel {
    view: CanvasView,
    scale: f32,
}

impl Render for Panel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(canvas_card(&self.view, self.scale, &row_title))
    }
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

/// The scale `view` is drawn at on this display: the layout's own size, capped
/// at 80% of the usable area. Falls back to the layout's size when the display
/// is not known.
fn scale_for(cx: &App, view: &CanvasView) -> f32 {
    match crate::platform::cursor_usable(cx) {
        Some(usable) => {
            fit(
                view.w,
                view.h,
                f32::from(usable.width).max(1.0),
                f32::from(usable.height).max(1.0),
            )
            .scale
        }
        None => 1.0,
    }
}

/// Show `shown`, or close the switcher when it is `None` or holds no cell.
///
/// A new view of the same size updates the open window in place, so moving
/// the pointer does not close and reopen it; a view of another size replaces it.
pub(crate) fn present(cx: &mut App, shown: Option<CanvasView>) {
    let open = open_windows(cx);
    let Some(view) = shown.filter(|view| !view.is_empty()) else {
        for handle in open {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        return;
    };
    let scale = scale_for(cx, &view);
    let wanted = window_size(&view, scale);
    let mut reused = false;
    for handle in open {
        let same_size = handle
            .read(cx)
            .is_ok_and(|panel| window_size(&panel.view, panel.scale) == wanted);
        if same_size && !reused {
            let next = Panel {
                view: view.clone(),
                scale,
            };
            reused = handle
                .update(cx, |panel, _, cx| {
                    panel.view = next.view;
                    panel.scale = next.scale;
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
    let alternatives = placement
        .openings()
        .into_iter()
        .map(|options| vec![options])
        .collect();
    let opened = crate::platform::open_first(alternatives, |options| {
        cx.open_window(options, |_, cx| {
            cx.new(|_| Panel {
                view: view.clone(),
                scale,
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
