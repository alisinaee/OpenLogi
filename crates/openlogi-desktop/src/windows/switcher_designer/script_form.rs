//! The Widgets tab's Script form: a title, a command, how often to run it and an
//! optional command for when the tile is chosen. Builds a
//! [`ScriptWidget`] tile; the running of it belongs to the agent.

use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, IntoElement as _, ParentElement as _,
    Styled as _, Subscription, Window, div,
};
use gpui_kit::component::{
    Disableable as _, h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use openlogi_core::switcher_layout::{MAX_NAME_CHARS, ScriptWidget, TileContent, Widget};

use super::SwitcherDesignerView;
use crate::ui::components::{control_button, control_input, localize_placeholder};
use crate::ui::theme::{Palette, Typography as _};

/// Seconds between runs when the field is blank or not a number.
const DEFAULT_EVERY_S: u16 = 10;
/// Shortest and longest interval a script widget accepts, in seconds.
const EVERY_RANGE: (u16, u16) = (2, 3600);

/// A command the form can be filled with: `(title key, title, command)`.
const EXAMPLES: [(&str, &str, &str); 3] = [
    (
        "switcher_designer.script_example_wifi",
        "Wi-Fi",
        "networksetup -getairportnetwork en0 | sed 's/.*: //'",
    ),
    (
        "switcher_designer.script_example_uptime",
        "Uptime",
        "uptime | sed 's/.*up \\([^,]*\\),.*/\\1/'",
    ),
    (
        "switcher_designer.script_example_ip",
        "Public IP",
        "curl -s --max-time 2 https://ifconfig.me",
    ),
];

/// The Script form's inputs.
pub(super) struct ScriptForm {
    title: gpui::Entity<InputState>,
    command: gpui::Entity<InputState>,
    every: gpui::Entity<InputState>,
    on_choose: gpui::Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl ScriptForm {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SwitcherDesignerView>) -> Self {
        let title = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.script_title_hint"))
        });
        let command = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.script_command_hint"))
        });
        let every = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("switcher_designer.script_every_hint"))
                .default_value(DEFAULT_EVERY_S.to_string())
        });
        let on_choose = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.script_choose_hint"))
        });
        let subs = [&title, &command, &every, &on_choose]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .collect();
        Self {
            title,
            command,
            every,
            on_choose,
            _subs: subs,
        }
    }

    /// Refresh every script-form placeholder after a live language switch.
    pub(super) fn localize_placeholders(&self, window: &mut Window, cx: &mut App) {
        localize_placeholder(
            &self.title,
            tr!("switcher_designer.script_title_hint"),
            window,
            cx,
        );
        localize_placeholder(
            &self.command,
            tr!("switcher_designer.script_command_hint"),
            window,
            cx,
        );
        localize_placeholder(
            &self.every,
            tr!("switcher_designer.script_every_hint"),
            window,
            cx,
        );
        localize_placeholder(
            &self.on_choose,
            tr!("switcher_designer.script_choose_hint"),
            window,
            cx,
        );
    }
}

/// The tile a filled-in form makes. `None` while the command is blank. A blank
/// title becomes "Script", a long one is cut, and the interval is clamped to
/// `2..=3600` (blank or not a number: 10).
pub(super) fn script_content(
    title: &str,
    command: &str,
    every: &str,
    on_choose: &str,
) -> Option<TileContent> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    let title = title.trim();
    let title: String = if title.is_empty() {
        "Script".to_owned()
    } else {
        title.chars().take(MAX_NAME_CHARS).collect()
    };
    let every_s = every.trim().parse::<u64>().map_or(DEFAULT_EVERY_S, |n| {
        u16::try_from(n.clamp(u64::from(EVERY_RANGE.0), u64::from(EVERY_RANGE.1)))
            .unwrap_or(EVERY_RANGE.1)
    });
    Some(TileContent::Widget(Widget::Script(ScriptWidget {
        command: command.to_owned(),
        every_s,
        title,
        on_choose: on_choose.trim().to_owned(),
    })))
}

impl SwitcherDesignerView {
    fn add_script(&mut self, cx: &mut Context<Self>) {
        let form = &self.script;
        let content = script_content(
            form.title.read(cx).value().as_ref(),
            form.command.read(cx).value().as_ref(),
            form.every.read(cx).value().as_ref(),
            form.on_choose.read(cx).value().as_ref(),
        );
        if let Some(content) = content {
            self.place_picked(content, cx);
        }
    }

    fn fill_script_example(
        &mut self,
        title: &str,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = &self.script;
        form.title
            .update(cx, |input, cx| input.set_value(title, window, cx));
        form.command
            .update(cx, |input, cx| input.set_value(command, window, cx));
        form.every.update(cx, |input, cx| {
            input.set_value(DEFAULT_EVERY_S.to_string(), window, cx);
        });
        form.on_choose
            .update(cx, |input, cx| input.set_value("", window, cx));
    }
}

fn field_group(
    pal: Palette,
    label: gpui::SharedString,
    control: impl gpui::IntoElement,
) -> impl gpui::IntoElement {
    v_flex()
        .gap_1()
        .child(div().text_caption().text_color(pal.text_muted).child(label))
        .child(control)
}

/// The Script form, separated cleanly under the built-in widget list.
pub(super) fn section(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut Context<SwitcherDesignerView>,
) -> AnyElement {
    let form = &view.script;
    let ready = script_content("", form.command.read(cx).value().as_ref(), "", "").is_some();
    let mut examples = h_flex().gap_1p5().flex_wrap();
    for (index, (key, title, command)) in EXAMPLES.into_iter().enumerate() {
        examples = examples.child(
            control_button(ElementId::Name(format!("script-example-{index}").into()))
                .outline()
                .label(tr!(key).to_string())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.fill_script_example(title, command, window, cx);
                })),
        );
    }
    v_flex()
        .gap_2p5()
        .pt_3()
        .border_t_1()
        .border_color(pal.border)
        .child(super::sidebar::heading(
            pal,
            tr!("switcher_designer.script").to_string().into(),
        ))
        .child(field_group(
            pal,
            tr!("switcher_designer.script_examples"),
            examples,
        ))
        .child(field_group(
            pal,
            tr!("switcher_designer.script_title"),
            control_input(&form.title),
        ))
        .child(field_group(
            pal,
            tr!("switcher_designer.script_command"),
            control_input(&form.command),
        ))
        .child(field_group(
            pal,
            tr!("switcher_designer.script_every"),
            control_input(&form.every),
        ))
        .child(field_group(
            pal,
            tr!("switcher_designer.script_choose"),
            control_input(&form.on_choose),
        ))
        .child(
            control_button("add-script-widget")
                .w_full()
                .outline()
                .disabled(!ready)
                .label(tr!("switcher_designer.add").to_string())
                .on_click(cx.listener(|this, _, _, cx| this.add_script(cx))),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(content: Option<TileContent>) -> ScriptWidget {
        match content {
            Some(TileContent::Widget(Widget::Script(script))) => script,
            other => panic!("not a script tile: {other:?}"),
        }
    }

    #[test]
    fn a_blank_command_makes_no_tile() {
        assert_eq!(script_content("t", "", "10", ""), None);
        assert_eq!(script_content("t", "  \n", "10", ""), None);
    }

    #[test]
    fn the_interval_is_clamped_and_defaults() {
        let every = |text: &str| script(script_content("t", "date", text, "")).every_s;
        assert_eq!(every("1"), 2);
        assert_eq!(every("0"), 2);
        assert_eq!(every("2"), 2);
        assert_eq!(every("3600"), 3600);
        assert_eq!(every("99999999999"), 3600);
        assert_eq!(every(""), 10);
        assert_eq!(every("abc"), 10);
        assert_eq!(every(" 30 "), 30);
    }

    #[test]
    fn the_title_defaults_and_is_cut() {
        assert_eq!(script(script_content("", "date", "5", "")).title, "Script");
        let long = "x".repeat(50);
        assert_eq!(
            script(script_content(&long, "date", "5", ""))
                .title
                .chars()
                .count(),
            MAX_NAME_CHARS
        );
        assert_eq!(
            script(script_content("t", "date", "5", " say hi ")).on_choose,
            "say hi"
        );
    }
}
