//! Presentational Stage Manager thumbnail-strip lane rendered inside Studio
//! monitor cards (and showcased in `ui/gallery.rs`).

use gpui::{
    App, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::{h_flex, v_flex};
use openlogi_workspaces_core::stage_manager::{StageStripGroup, StripEdge};

use crate::ui::theme::{self, Palette};

/// Vertical strip lane displaying Stage Manager stage groups (`S1`, `S2`, ...)
/// along the configured [`StripEdge`] of a display.
#[derive(IntoElement)]
pub(crate) struct StageStripCard {
    groups: Vec<StageStripGroup>,
    edge: StripEdge,
    compact: bool,
}

impl StageStripCard {
    /// Construct a strip lane for `groups` along `edge`.
    #[must_use]
    pub(crate) const fn new(groups: Vec<StageStripGroup>, edge: StripEdge) -> Self {
        Self {
            groups,
            edge,
            compact: false,
        }
    }

    /// Use wider layout suitable for full-width gallery cards rather than monitor overlays.
    #[must_use]
    pub(crate) const fn gallery_preview(mut self) -> Self {
        self.compact = true;
        self
    }
}

impl RenderOnce for StageStripCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal: Palette = theme::palette(cx);
        let is_left = self.edge == StripEdge::Left;
        let lane_w = if self.compact { px(136.0) } else { px(66.0) };

        let mut lane = v_flex()
            .id(ElementId::Name("stage-strip-lane".into()))
            .w(lane_w)
            .p_1()
            .gap_1()
            .bg(pal.panel.opacity(0.92))
            .border_color(pal.border)
            .when(is_left, gpui::Styled::border_r_1)
            .when(!is_left, gpui::Styled::border_l_1)
            .child(
                div()
                    .text_size(px(8.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::accent())
                    .child("SM Strip"),
            );

        for grp in self.groups.iter().take(5) {
            let lead = grp
                .items
                .first()
                .map_or("App", |item| item.app_name.as_str());
            let extra = grp.items.len().saturating_sub(1);
            let title = if extra > 0 {
                format!("{lead} +{extra}")
            } else {
                lead.to_owned()
            };
            lane = lane.child(
                v_flex()
                    .w_full()
                    .px_1()
                    .py_0p5()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(pal.border)
                    .bg(pal.control)
                    .gap_0()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(8.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(format!("S{}", grp.group)),
                            )
                            .child(
                                div()
                                    .text_size(px(8.0))
                                    .text_color(pal.text_muted)
                                    .child(grp.items.len().to_string()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(pal.text_muted)
                            .truncate()
                            .child(title),
                    ),
            );
        }

        lane
    }
}
