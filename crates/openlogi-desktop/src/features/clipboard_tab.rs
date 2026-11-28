//! Inline Clipboard History workspace view mounted inside the Main Window's
//! `Clipboard` tab (`MainSection::Clipboard`).

use gpui::{Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px};
use gpui_component::{IconName, Sizable as _, button::Button, h_flex, v_flex};

use crate::state::AppState;
use crate::ui::theme::{self, Typography as _};

/// Inline Clipboard History tab inside [`crate::app::AppView`].
pub struct ClipboardTabView;

impl ClipboardTabView {
    /// Construct the inline Clipboard tab view.
    #[must_use]
    pub const fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self
    }
}

impl Render for ClipboardTabView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = theme::palette(cx);
        let enabled = AppState::try_read(cx).is_some_and(|s| s.clipboard_settings().enabled);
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
                            .child(div().text_heading().child(tr!("nav.clipboard")))
                            .child(div().text_caption().text_color(pal.text_muted).child(
                                if enabled {
                                    "Clipboard history is active."
                                } else {
                                    "Clipboard history is currently off. Enable it in Settings."
                                },
                            )),
                    )
                    .child(
                        Button::new("clipboard-tab-settings")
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
                    .child(
                        div()
                            .text_body()
                            .child("Open the floating Clipboard panel or configure history rules in Settings."),
                    ),
            )
    }
}
