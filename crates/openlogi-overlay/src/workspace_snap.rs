//! Click-through Snap-on-Drag Zone HUD for `openlogi-overlay`.
//!
//! Pure presentation layer over [`SnapOverlayState`] from `openlogi-workspaces-core`
//! (never imports `openlogi-workspaces` or OS APIs directly).

use gpui::{
    App, AppContext as _, Bounds, Context, IntoElement, ParentElement as _, Render, Styled as _,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, px, rgba,
};
use openlogi_workspaces_core::layout::SnapOverlayState;
use openlogi_workspaces_core::model::Rect;
use tracing::warn;

use crate::platform;

/// Project a global top-left zone rectangle into display-local coordinates
/// relative to `display_frame`.
#[must_use]
pub fn to_display_local(zone: Rect, display_frame: Rect) -> Rect {
    Rect::new(
        zone.x - display_frame.x,
        zone.y - display_frame.y,
        zone.width,
        zone.height,
    )
}

/// GPUI view rendering the translucent zone rectangles for an active drag-snap gesture.
pub struct WorkspaceSnapView {
    state: SnapOverlayState,
}

impl WorkspaceSnapView {
    /// Create a new Snap HUD view for `state`.
    #[must_use]
    pub const fn new(state: SnapOverlayState) -> Self {
        Self { state }
    }

    /// Replace the rendered state in-place.
    pub fn update_state(&mut self, state: SnapOverlayState, cx: &mut Context<Self>) {
        self.state = state;
        cx.notify();
    }
}

/// Show `overlay` on the display under the cursor, or hide the HUD when `None`.
///
/// The HUD window covers its display, does not take focus, and passes clicks
/// through, so the drag underneath keeps working.
pub(crate) fn present(cx: &mut App, overlay: Option<SnapOverlayState>) {
    let existing = cx
        .windows()
        .into_iter()
        .find_map(|handle| handle.downcast::<WorkspaceSnapView>());
    let Some(state) = overlay else {
        if let Some(handle) = existing {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        return;
    };
    if let Some(handle) = existing {
        let _ = handle.update(cx, |view, _, cx| view.update_state(state, cx));
        return;
    }
    let Some(display_id) = platform::cursor_display(cx) else {
        return;
    };
    let Some(display) = cx
        .displays()
        .into_iter()
        .find(|display| display.id() == display_id)
    else {
        return;
    };
    let options = window_options(display_id, display.bounds());
    let opened = cx.open_window(options, |_, cx| cx.new(|_| WorkspaceSnapView::new(state)));
    match opened {
        Ok(handle) => {
            let _ = handle.update(cx, |_, window, _| platform::set_click_through(window));
        }
        Err(error) => warn!(%error, "could not open the Snap HUD window"),
    }
}

fn window_options(display_id: gpui::DisplayId, bounds: Bounds<gpui::Pixels>) -> WindowOptions {
    WindowOptions {
        titlebar: None,
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("openlogi-snap-hud".to_string()),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id: Some(display_id),
        ..WindowOptions::default()
    }
}

impl Render for WorkspaceSnapView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().relative().size_full();
        for zone in &self.state.zones {
            let local = to_display_local(zone.frame, self.state.display_frame);
            let (bg, border) = if zone.is_highlighted {
                (rgba(0x3b82_f644), rgba(0x60a5_faee))
            } else {
                (rgba(0x1e29_3b33), rgba(0x94a3_b888))
            };
            let label = zone
                .label
                .clone()
                .unwrap_or_else(|| format!("{}", zone.index + 1));
            #[expect(
                clippy::cast_possible_truncation,
                reason = "display-local UI pixel geometry fits safely in f32"
            )]
            let (lx, ly, lw, lh) = (
                local.x as f32,
                local.y as f32,
                local.width as f32,
                local.height as f32,
            );
            root = root.child(
                div()
                    .absolute()
                    .left(px(lx))
                    .top(px(ly))
                    .w(px(lw))
                    .h(px(lh))
                    .rounded(px(12.0))
                    .border_2()
                    .border_color(border)
                    .bg(bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgba(0xffff_ffff))
                    .child(label),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_negative_secondary_display_origin_to_local_coords() {
        let display = Rect::new(-1920.0, 0.0, 1920.0, 1080.0);
        let zone = Rect::new(-960.0, 25.0, 952.0, 1047.0);
        let local = to_display_local(zone, display);
        assert!((local.x - 960.0).abs() < 0.01);
        assert!((local.y - 25.0).abs() < 0.01);
    }
}
