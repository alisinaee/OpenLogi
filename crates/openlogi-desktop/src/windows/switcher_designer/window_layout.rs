//! The Actions tab's Window layout form: folders and apps that one tile opens
//! together, and how their windows share the screen.

use gpui::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement as _, ParentElement as _,
    PathPromptOptions, SharedString, Styled as _, div, px, relative,
};
use gpui_kit::component::{
    Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use openlogi_core::binding::recipe::{Arrangement, LayoutWindow, tiled_windows};
use openlogi_core::binding::{ActionRingEntry, ActionRingIcon, RingAction};
use openlogi_core::switcher_layout::TileContent;

use super::SwitcherDesignerView;
use crate::ui::components::control_button;
use crate::ui::theme::{self, Palette, Typography as _};

/// Most windows one layout opens.
const MAX_WINDOWS: usize = 9;
/// Longest tile label, in characters.
const LABEL_CHARS: usize = 24;

const ARRANGEMENTS: [(Arrangement, &str); 4] = [
    (Arrangement::Columns, "switcher_designer.arrange_columns"),
    (Arrangement::Rows, "switcher_designer.arrange_rows"),
    (Arrangement::Grid, "switcher_designer.arrange_grid"),
    (Arrangement::MainAndStack, "switcher_designer.arrange_main"),
];

/// The layout being put together: each window with the name it is listed under.
pub(super) struct WindowLayoutForm {
    arrangement: Arrangement,
    windows: Vec<(LayoutWindow, String)>,
}

impl WindowLayoutForm {
    pub(super) fn new() -> Self {
        Self {
            arrangement: Arrangement::Columns,
            windows: Vec::new(),
        }
    }

    fn add(&mut self, window: LayoutWindow, name: String) {
        if self.windows.len() < MAX_WINDOWS {
            self.windows.push((window, name));
        }
    }

    /// The tile that opens the layout, labelled by its windows. `None` without any.
    fn content(&self) -> Option<TileContent> {
        if self.windows.is_empty() {
            return None;
        }
        let windows: Vec<LayoutWindow> = self.windows.iter().map(|(w, _)| w.clone()).collect();
        let label = self
            .windows
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(" + ")
            .chars()
            .take(LABEL_CHARS)
            .collect::<String>();
        let action = RingAction::new(tiled_windows(self.arrangement, &windows)).ok()?;
        Some(TileContent::Action(
            ActionRingEntry::new(action)
                .with_label(label)
                .with_icon(ActionRingIcon::Grid),
        ))
    }
}

impl SwitcherDesignerView {
    fn add_layout_folders(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(tr!("switcher_designer.choose")),
        });
        self.picking = Some(cx.spawn(async move |view, cx| {
            let picked = receiver.await.ok().and_then(Result::ok).flatten();
            let _ = view.update(cx, |this, cx| {
                for path in picked.unwrap_or_default() {
                    let (Some(full), Some(name)) = (
                        path.to_str(),
                        path.file_name().and_then(|name| name.to_str()),
                    ) else {
                        continue;
                    };
                    this.window_layout
                        .add(LayoutWindow::Folder(full.to_owned()), name.to_owned());
                }
                cx.notify();
            });
        }));
    }

    fn add_window_layout(&mut self, cx: &mut Context<Self>) {
        if let Some(content) = self.window_layout.content() {
            self.window_layout.windows.clear();
            self.place_picked(content, cx);
            cx.notify();
        }
    }
}

/// The Window layout form of the Actions tab.
#[expect(clippy::too_many_lines, reason = "one flat form, read top to bottom")]
pub(super) fn section(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut Context<SwitcherDesignerView>,
) -> AnyElement {
    let form = &view.window_layout;
    let full = form.windows.len() >= MAX_WINDOWS;
    let caption = |text: SharedString| div().text_caption().text_color(pal.text_muted).child(text);

    let mut arrangements = h_flex().gap_1p5();
    for (index, (arrangement, key)) in ARRANGEMENTS.into_iter().enumerate() {
        let selected = form.arrangement == arrangement;
        arrangements = arrangements.child(
            div().flex_1().min_w_0().child(
                control_button(("window-arrange", index))
                    .outline()
                    .w_full()
                    .px_1()
                    .label(tr!(key))
                    .selected(selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.window_layout.arrangement = arrangement;
                        cx.notify();
                    })),
            ),
        );
    }

    let mut apps = h_flex().gap_1p5().flex_wrap();
    for (id, name) in super::capture::open_apps(&view.sources) {
        let label = name.clone();
        apps = apps.child(
            Button::new(ElementId::Name(format!("window-layout-app-{id}").into()))
                .xsmall()
                .outline()
                .label(label)
                .disabled(full)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.window_layout
                        .add(LayoutWindow::App(id.clone()), name.clone());
                    cx.notify();
                })),
        );
    }

    let mut list = v_flex().gap_1();
    for (index, (_, name)) in form.windows.iter().enumerate() {
        list = list.child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().text_caption().child(format!("{}", index + 1)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_body()
                        .child(name.clone()),
                )
                .child(
                    Button::new(("window-layout-up", index))
                        .xsmall()
                        .ghost()
                        .label("\u{2191}")
                        .tooltip(tr!("app.pinned_apps_move_up"))
                        .disabled(index == 0)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let Some(prev) = index.checked_sub(1) else {
                                return;
                            };
                            this.window_layout.windows.swap(prev, index);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(("window-layout-remove", index))
                        .xsmall()
                        .ghost()
                        .label("\u{00d7}")
                        .tooltip(tr!("switcher_designer.remove"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.window_layout.windows.remove(index);
                            cx.notify();
                        })),
                ),
        );
    }

    let mut form_column = v_flex()
        .debug_selector(|| "window-layout-form".into())
        .gap_2()
        .child(caption(tr!("switcher_designer.window_layout")))
        .child(caption(tr!("switcher_designer.window_layout_hint")))
        .child(arrangements)
        .child(
            control_button("window-layout-folder")
                .outline()
                .w_full()
                .label(tr!("switcher_designer.window_layout_folders"))
                .disabled(full)
                .on_click(cx.listener(|this, _, _, cx| this.add_layout_folders(cx))),
        )
        .child(apps);
    if !form.windows.is_empty() {
        form_column = form_column.child(preview(form, pal)).child(list);
    }
    form_column
        .child(
            control_button("window-layout-add")
                .primary()
                .w_full()
                .label(tr!("switcher_designer.window_layout_add"))
                .disabled(form.windows.is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.add_window_layout(cx))),
        )
        .into_any_element()
}

/// A small screen with every window where it will open.
fn preview(form: &WindowLayoutForm, pal: Palette) -> AnyElement {
    let mut screen = div()
        .relative()
        .w_full()
        .h(px(130.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(pal.border)
        .overflow_hidden();
    let places = form.arrangement.places(form.windows.len());
    for ([x, y, w, h], (_, name)) in places.into_iter().zip(&form.windows) {
        screen = screen.child(
            div()
                .absolute()
                .left(relative(share(x)))
                .top(relative(share(y)))
                .w(relative(share(w)))
                .h(relative(share(h)))
                .p(px(3.0))
                .child(
                    h_flex()
                        .size_full()
                        .justify_center()
                        .items_center()
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(theme::accent())
                        .bg(theme::accent_tint())
                        .text_caption()
                        .child(div().px_1().truncate().child(name.clone())),
                ),
        );
    }
    screen.into_any_element()
}

/// Thousandths as a fraction.
fn share(thousandths: usize) -> f32 {
    f32::from(u16::try_from(thousandths).unwrap_or(1000)) / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_tile_is_named_after_its_windows_and_needs_one() {
        let mut form = WindowLayoutForm::new();
        assert!(form.content().is_none());
        form.add(
            LayoutWindow::Folder("/a/Downloads".into()),
            "Downloads".into(),
        );
        form.add(
            LayoutWindow::Folder("/a/Documents".into()),
            "Documents".into(),
        );
        let Some(TileContent::Action(entry)) = form.content() else {
            panic!("an action tile");
        };
        assert_eq!(entry.custom_label(), Some("Downloads + Documents"));
    }
}
