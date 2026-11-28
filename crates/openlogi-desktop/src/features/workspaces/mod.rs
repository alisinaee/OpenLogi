//! Native Workspaces & Window Management view mounted inline inside the
//! Main Window's `Workspaces` tab (`MainSection::Workspaces`).
//!
//! Pure IPC client: all Accessibility, SkyLight, restore, and persistence work
//! lives in `openlogi-agent`. This initial M0 shell is expanded into the full
//! Workspace Studio and Zone Layout Editor across M1–M3.

use gpui::{Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px};
use gpui_component::{IconName, Sizable as _, button::Button, h_flex, v_flex};

use crate::ui::theme::{self, Typography as _};

/// Inline Workspaces workspace view mounted inside [`crate::app::AppView`].
pub struct WorkspacesView;

impl WorkspacesView {
    /// Construct the inline Workspaces view.
    #[must_use]
    pub const fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self
    }
}

impl Render for WorkspacesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = theme::palette(cx);
        v_flex()
            .flex_1()
            .size_full()
            .p_6()
            .gap_4()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(div().text_heading().child(tr!("nav.workspaces")))
                            .child(
                                div()
                                    .text_caption()
                                    .text_color(pal.text_muted)
                                    .child(
                                        "Save, compare, and restore multi-monitor window layouts natively in OpenLogi.",
                                    ),
                            ),
                    )
                    .child(
                        Button::new("workspaces-open-settings")
                            .outline()
                            .small()
                            .icon(IconName::Settings)
                            .label(tr!("app.settings"))
                            .on_click(|_, _, cx| crate::windows::settings::open(cx)),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(pal.border)
                    .bg(pal.panel)
                    .gap_2()
                    .child(div().text_body().child("No saved workspace profiles yet"))
                    .child(
                        div()
                            .text_caption()
                            .text_color(pal.text_muted)
                            .child(
                                "Workspace capture, restore, and visual Studio editing connect in M1–M3.",
                            ),
                    ),
            )
    }
}
