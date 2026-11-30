//! Click-through Snap-on-Drag Zone HUD for `openlogi-overlay`.
//!
//! Pure presentation layer over [`SnapOverlayState`] from `openlogi-workspaces-core`
//! (never imports `openlogi-workspaces` or OS APIs directly).

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "HUD view is mounted by the overlay snap-on-drag IPC observer"
    )
)]

use gpui::{Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px, rgba};
use openlogi_workspaces_core::layout::SnapOverlayState;
use openlogi_workspaces_core::model::Rect;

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
#[expect(
    dead_code,
    reason = "snap-zone translucent HUD view retained for live drag-snap overlay integration"
)]
pub struct WorkspaceSnapView {
    state: SnapOverlayState,
}

#[expect(
    dead_code,
    reason = "snap-zone HUD constructors retained for live drag-snap overlay integration"
)]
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
