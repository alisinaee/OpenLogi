//! Recipes: the Actions tab rows that build a smart Launch tile from a few fields
//! (a Terminal command, an Apple Shortcut, a URL), and the helpers that restyle
//! an action tile's label and icon. The text building itself lives in
//! [`openlogi_core::binding::recipe`].

use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, IntoElement as _, ParentElement as _,
    Styled as _, Subscription, Task, Window, div, px,
};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{InputEvent, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use openlogi_core::binding::KeyCombo;
use openlogi_core::binding::recipe::{apple_shortcut, shortcut_in_app, terminal_command};
use openlogi_core::binding::{
    Action, ActionRingEntry, ActionRingIcon, ApplicationTarget, RingAction,
};
use openlogi_core::switcher_layout::TileContent;

use super::SwitcherDesignerView;
use super::stage::lucide;
use crate::ui::components::{control_button, control_input, localize_placeholder};
use crate::ui::theme::{Palette, Typography as _};

/// Longest tile label a recipe derives from typed text.
const LABEL_CHARS: usize = 24;

/// How many apps the chord row's picker lists at once; the search narrows the rest.
const CHORD_APP_ROWS: usize = 5;

/// How many Apple Shortcuts the list shows at once; the search narrows the rest.
const SHORTCUT_ROWS: usize = 30;

/// The Apple Shortcuts the Mac has, read once in the background.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Shortcuts {
    /// Not requested yet.
    Idle,
    /// `shortcuts list` is running.
    Loading,
    /// The names it printed, in order.
    Ready(Vec<String>),
}

/// The recipe inputs and the Apple Shortcut list of the designer window.
pub(super) struct Recipes {
    pub(super) terminal: gpui::Entity<InputState>,
    pub(super) url: gpui::Entity<InputState>,
    pub(super) shortcut_search: gpui::Entity<InputState>,
    pub(super) chord_app_search: gpui::Entity<InputState>,
    pub(super) chord: gpui::Entity<InputState>,
    /// The app the chord row targets: `(bundle id, name)`.
    chord_app: Option<(String, String)>,
    pub(super) shortcuts: Shortcuts,
    task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl Recipes {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SwitcherDesignerView>) -> Self {
        let terminal = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.recipe_terminal_hint"))
        });
        let url = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.recipe_url_hint"))
        });
        let shortcut_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.recipe_shortcut_hint"))
        });
        let chord_app_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.recipe_chord_app_hint"))
        });
        let chord = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.recipe_chord_hint"))
        });
        let subs = [&terminal, &url, &shortcut_search, &chord_app_search, &chord]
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
            terminal,
            url,
            shortcut_search,
            chord_app_search,
            chord,
            chord_app: None,
            shortcuts: Shortcuts::Idle,
            task: None,
            _subs: subs,
        }
    }

    /// Refresh every recipe input placeholder after a live language switch.
    pub(super) fn localize_placeholders(&self, window: &mut Window, cx: &mut App) {
        localize_placeholder(
            &self.terminal,
            tr!("switcher_designer.recipe_terminal_hint"),
            window,
            cx,
        );
        localize_placeholder(
            &self.url,
            tr!("switcher_designer.recipe_url_hint"),
            window,
            cx,
        );
        localize_placeholder(
            &self.shortcut_search,
            tr!("switcher_designer.recipe_shortcut_hint"),
            window,
            cx,
        );
        localize_placeholder(
            &self.chord_app_search,
            tr!("switcher_designer.recipe_chord_app_hint"),
            window,
            cx,
        );
        localize_placeholder(
            &self.chord,
            tr!("switcher_designer.recipe_chord_hint"),
            window,
            cx,
        );
    }
}

impl SwitcherDesignerView {
    /// Read the Apple Shortcut names once, on a background task. Only macOS has
    /// Shortcuts; elsewhere nothing is read and the row stays hidden.
    pub(super) fn ensure_shortcuts(&mut self, cx: &mut Context<Self>) {
        if !cfg!(target_os = "macos") || self.recipes.shortcuts != Shortcuts::Idle {
            return;
        }
        self.recipes.shortcuts = Shortcuts::Loading;
        self.recipes.task = Some(cx.spawn(async move |view, cx| {
            let names = cx
                .background_executor()
                .spawn(async { read_shortcuts() })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.recipes.shortcuts = Shortcuts::Ready(names);
                cx.notify();
            });
        }));
    }

    fn add_terminal(&mut self, cx: &mut Context<Self>) {
        let text = self.recipes.terminal.read(cx).value().to_string();
        if let Some(content) = terminal_content(&text) {
            self.place_picked(content, cx);
        }
    }

    fn add_url(&mut self, cx: &mut Context<Self>) {
        let text = self.recipes.url.read(cx).value().to_string();
        if let Some(content) = url_content(&text) {
            self.place_picked(content, cx);
        }
    }

    fn add_chord(&mut self, cx: &mut Context<Self>) {
        let text = self.recipes.chord.read(cx).value().to_string();
        let Some((id, name)) = self.recipes.chord_app.clone() else {
            return;
        };
        if let Some(content) = chord_content(&id, &name, &text) {
            self.place_picked(content, cx);
        }
    }

    /// Rewrite the action tile at `(row, index)` with a restyled copy of its entry.
    /// Goes through `set_tile_content`, so undo restores the old look.
    pub(super) fn restyle_tile(
        &mut self,
        row: u16,
        index: usize,
        change: impl FnOnce(&ActionRingEntry) -> Option<ActionRingEntry>,
        cx: &mut Context<Self>,
    ) {
        let Some(TileContent::Action(entry)) = self
            .draft()
            .rows
            .iter()
            .find(|candidate| candidate.id == row)
            .and_then(|candidate| candidate.tiles.get(index))
            .map(|tile| tile.content.clone())
        else {
            return;
        };
        let Some(next) = change(&entry) else {
            return;
        };
        if next != entry {
            let _ = self.edit(cx, |layout| {
                layout.set_tile_content(row, index, TileContent::Action(next))
            });
        }
    }
}

/// The Recipes section of the Actions tab.
#[expect(clippy::too_many_lines, reason = "one flat form, read top to bottom")]
pub(super) fn section(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut Context<SwitcherDesignerView>,
) -> AnyElement {
    let terminal_ok = terminal_content(view.recipes.terminal.read(cx).value().as_ref()).is_some();
    let url_ok = url_content(view.recipes.url.read(cx).value().as_ref()).is_some();
    let chord_text = view.recipes.chord.read(cx).value().to_string();
    let chord_blank = chord_text.trim().is_empty();
    let chord_ok = view
        .recipes
        .chord_app
        .as_ref()
        .is_some_and(|(id, name)| chord_content(id, name, &chord_text).is_some());

    let mut column = v_flex()
        .gap_3()
        .pt_3()
        .border_t_1()
        .border_color(pal.border)
        .child(super::sidebar::heading(
            pal,
            tr!("switcher_designer.recipes").to_string().into(),
        ))
        .child(
            v_flex()
                .gap_1p5()
                .child(label(pal, tr!("switcher_designer.recipe_terminal")))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(control_input(&view.recipes.terminal)),
                        )
                        .child(
                            control_button("add-recipe-terminal")
                                .outline()
                                .disabled(!terminal_ok)
                                .label(tr!("switcher_designer.add").to_string())
                                .on_click(cx.listener(|this, _, _, cx| this.add_terminal(cx))),
                        ),
                ),
        )
        .child(
            v_flex()
                .gap_1p5()
                .child(label(pal, tr!("switcher_designer.recipe_url")))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(control_input(&view.recipes.url)),
                        )
                        .child(
                            control_button("add-recipe-url")
                                .outline()
                                .disabled(!url_ok)
                                .label(tr!("switcher_designer.add").to_string())
                                .on_click(cx.listener(|this, _, _, cx| this.add_url(cx))),
                        ),
                ),
        );

    let mut chord_block = v_flex()
        .gap_1p5()
        .child(chord_app_picker(view, pal, cx))
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(control_input(&view.recipes.chord)),
                )
                .child(
                    control_button("add-recipe-chord")
                        .outline()
                        .disabled(!chord_ok)
                        .label(tr!("switcher_designer.add").to_string())
                        .on_click(cx.listener(|this, _, _, cx| this.add_chord(cx))),
                ),
        );
    if !chord_blank && chord_text.parse::<KeyCombo>().is_err() {
        chord_block = chord_block.child(
            div()
                .text_caption()
                .text_color(pal.text_danger)
                .child(tr!("switcher_designer.recipe_chord_invalid").to_string()),
        );
    }
    column = column.child(chord_block);

    if cfg!(target_os = "macos") {
        column = column
            .child(super::window_layout::section(view, pal, cx))
            .child(layout_capture_row(view, pal, cx))
            .child(shortcuts_row(view, pal, cx));
    }

    column.into_any_element()
}

fn label(pal: Palette, text: gpui::SharedString) -> impl gpui::IntoElement {
    div().text_caption().text_color(pal.text_muted).child(text)
}

/// The chord row's app picker: the chosen app chip, or a compact search over
/// the installed apps.
fn chord_app_picker(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut Context<SwitcherDesignerView>,
) -> AnyElement {
    let mut column = v_flex()
        .gap_1p5()
        .child(label(pal, tr!("switcher_designer.recipe_chord")));
    if let Some((_, name)) = &view.recipes.chord_app {
        return column
            .child(
                h_flex().child(
                    control_button("recipe-chord-app-clear")
                        .outline()
                        .icon(lucide("action-icons/x.svg"))
                        .label(name.clone())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.recipes.chord_app = None;
                            cx.notify();
                        })),
                ),
            )
            .into_any_element();
    }
    column = column.child(control_input(&view.recipes.chord_app_search));
    let query = view.recipes.chord_app_search.read(cx).value().to_string();
    let shown: Vec<(String, String)> = view
        .installed
        .iter()
        .filter(|app| super::sidebar::app_matches(&query, &app.id, &app.name))
        .take(CHORD_APP_ROWS)
        .map(|app| (app.id.clone(), app.name.clone()))
        .collect();
    if shown.is_empty() {
        column = column.child(label(pal, tr!("switcher_designer.recipe_chord_pick")));
    } else {
        let mut list = v_flex()
            .gap_0p5()
            .p_1()
            .rounded(pal.control_radius)
            .border_1()
            .border_color(pal.border)
            .bg(pal.page);
        for (index, (id, name)) in shown.into_iter().enumerate() {
            list = list.child(
                Button::new(ElementId::Name(format!("recipe-chord-app-{index}").into()))
                    .small()
                    .ghost()
                    .w_full()
                    .label(name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.recipes.chord_app = Some((id.clone(), name.clone()));
                        cx.notify();
                    })),
            );
        }
        column = column.child(list);
    }
    column.into_any_element()
}

/// A button per open app that saves its windows as a tile.
fn layout_capture_row(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut Context<SwitcherDesignerView>,
) -> AnyElement {
    let mut apps = h_flex().gap_1p5().flex_wrap();
    for (id, name) in super::capture::open_apps(&view.sources) {
        let text = name.clone();
        apps = apps.child(
            control_button(ElementId::Name(format!("capture-{id}").into()))
                .outline()
                .label(text)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.capture_layout(id.clone(), name.clone(), cx);
                })),
        );
    }
    v_flex()
        .gap_1p5()
        .child(label(pal, tr!("switcher_designer.layout_capture_app")))
        .child(label(pal, tr!("switcher_designer.layout_capture_hint")))
        .child(apps)
        .into_any_element()
}

/// The Apple Shortcut row: a search box over a bounded scrollable list so
/// dozens of shortcuts never hijack the sidebar.
fn shortcuts_row(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut Context<SwitcherDesignerView>,
) -> AnyElement {
    let mut column = v_flex()
        .gap_1p5()
        .child(label(pal, tr!("switcher_designer.recipe_shortcut")))
        .child(control_input(&view.recipes.shortcut_search));
    match &view.recipes.shortcuts {
        Shortcuts::Idle | Shortcuts::Loading => {
            column = column.child(label(pal, tr!("switcher_designer.recipe_loading")));
        }
        Shortcuts::Ready(names) => {
            let query = view.recipes.shortcut_search.read(cx).value().to_string();
            let shown: Vec<&String> = names
                .iter()
                .filter(|name| shortcut_matches(&query, name))
                .take(SHORTCUT_ROWS)
                .collect();
            if shown.is_empty() {
                column = column.child(label(pal, tr!("switcher_designer.recipe_no_shortcuts")));
            } else {
                let mut list = v_flex().gap_0p5().p_1();
                for (index, name) in shown.into_iter().enumerate() {
                    let picked = name.clone();
                    list = list.child(
                        Button::new(ElementId::Name(format!("recipe-shortcut-{index}").into()))
                            .small()
                            .ghost()
                            .w_full()
                            .label(name.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(content) = shortcut_content(&picked) {
                                    this.place_picked(content, cx);
                                }
                            })),
                    );
                }
                column = column.child(
                    div()
                        .max_h(px(164.0))
                        .rounded(pal.control_radius)
                        .border_1()
                        .border_color(pal.border)
                        .bg(pal.page)
                        .overflow_y_scrollbar()
                        .child(list),
                );
            }
        }
    }
    column.into_any_element()
}

/// Whether a shortcut name matches the search, ignoring case; empty matches all.
fn shortcut_matches(query: &str, name: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty() || name.to_lowercase().contains(&query)
}

/// Run `/usr/bin/shortcuts list`: one name per line. Empty when it cannot run.
fn read_shortcuts() -> Vec<String> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    match std::process::Command::new("/usr/bin/shortcuts")
        .arg("list")
        .output()
    {
        Ok(output) if output.status.success() => {
            parse_shortcuts(&String::from_utf8_lossy(&output.stdout))
        }
        Ok(output) => {
            tracing::warn!(status = %output.status, "shortcuts list failed");
            Vec::new()
        }
        Err(error) => {
            tracing::warn!(%error, "could not run shortcuts list");
            Vec::new()
        }
    }
}

/// The names in the output of `shortcuts list`, trimmed and without blank lines.
fn parse_shortcuts(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

fn recipe_tile(action: Action, label: String, icon: ActionRingIcon) -> Option<TileContent> {
    let ring = RingAction::new(action).ok()?;
    Some(TileContent::Action(
        ActionRingEntry::new(ring).with_label(label).with_icon(icon),
    ))
}

/// The Terminal recipe for typed text, labelled by its first word. `None` when blank.
fn terminal_content(text: &str) -> Option<TileContent> {
    let text = text.trim();
    let first = text.split_whitespace().next()?;
    recipe_tile(
        terminal_command(text),
        first.chars().take(LABEL_CHARS).collect(),
        ActionRingIcon::Terminal,
    )
}

/// The Apple Shortcut recipe for a name. `None` when blank.
fn shortcut_content(name: &str) -> Option<TileContent> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    recipe_tile(
        apple_shortcut(name),
        name.chars().take(LABEL_CHARS).collect(),
        ActionRingIcon::Star,
    )
}

/// The shortcut-in-an-app recipe, labelled `<app name>: <chord>`. `None` when the
/// chord does not parse or the app id is blank.
fn chord_content(app_id: &str, app_name: &str, chord: &str) -> Option<TileContent> {
    let app_id = app_id.trim();
    if app_id.is_empty() {
        return None;
    }
    let combo: KeyCombo = chord.trim().parse().ok()?;
    let label = format!("{app_name}: {}", combo.rendered_label());
    recipe_tile(
        shortcut_in_app(app_id, combo),
        label.chars().take(LABEL_CHARS).collect(),
        ActionRingIcon::Keyboard,
    )
}

/// The Open URL recipe. `None` unless the text is one `http://` or `https://`
/// URL with a host.
fn url_content(text: &str) -> Option<TileContent> {
    let url = text.trim();
    if url.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    let scheme = ["https://", "http://"]
        .into_iter()
        .find(|scheme| lower.starts_with(scheme))?;
    let rest = url.get(scheme.len()..)?;
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .filter(|h| !h.is_empty())?;
    let target = ApplicationTarget::new(url, host).ok()?;
    recipe_tile(
        Action::OpenApplication(target),
        host.chars().take(LABEL_CHARS).collect(),
        ActionRingIcon::Globe,
    )
}

/// `entry` with its icon and label replaced; `None` for either means the
/// action's own. `None` when the action is no longer valid in a tile.
pub(super) fn restyled(
    entry: &ActionRingEntry,
    icon: Option<ActionRingIcon>,
    label: Option<String>,
) -> Option<ActionRingEntry> {
    let mut out = ActionRingEntry::new(RingAction::new(entry.action().clone()).ok()?);
    if let Some(icon) = icon {
        out = out.with_icon(icon);
    }
    if let Some(label) = label {
        out = out.with_label(label);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(content: Option<TileContent>) -> ActionRingEntry {
        match content {
            Some(TileContent::Action(entry)) => entry,
            other => panic!("expected an action tile, got {other:?}"),
        }
    }

    #[test]
    fn terminal_label_is_the_first_word() {
        let built = entry(terminal_content("  echo hi there "));
        assert_eq!(built.custom_label(), Some("echo"));
        assert_eq!(built.custom_icon(), Some(ActionRingIcon::Terminal));
        assert!(matches!(built.action(), Action::RunAppleScript(_)));
        assert!(terminal_content("   ").is_none());
    }

    #[test]
    fn url_needs_a_scheme_and_a_host() {
        let built = entry(url_content(" https://example.com/a?b=1 "));
        assert_eq!(built.custom_label(), Some("example.com"));
        assert_eq!(built.custom_icon(), Some(ActionRingIcon::Globe));
        assert!(url_content("example.com").is_none());
        assert!(url_content("https://").is_none());
        assert!(url_content("ftp://example.com").is_none());
        assert!(url_content("https://a b.com").is_none());
        assert!(url_content("HTTP://Example.com").is_some());
    }

    #[test]
    fn chord_recipe_needs_an_app_and_a_valid_chord() {
        let built = entry(chord_content("com.apple.Safari", "Safari", "Cmd+T"));
        assert_eq!(built.custom_icon(), Some(ActionRingIcon::Keyboard));
        assert!(
            built
                .custom_label()
                .is_some_and(|l| l.starts_with("Safari: "))
        );
        assert!(matches!(built.action(), Action::Workflow(_)));
        assert!(chord_content("com.apple.Safari", "Safari", "Cmd+").is_none());
        assert!(chord_content("com.apple.Safari", "Safari", "").is_none());
        assert!(chord_content(" ", "Safari", "Cmd+T").is_none());
    }

    #[test]
    fn shortcut_names_are_parsed_one_per_line() {
        assert_eq!(
            parse_shortcuts("vpn0\n\n Work mode \n"),
            ["vpn0", "Work mode"]
        );
        assert!(shortcut_matches("WORK", "Work mode"));
        assert!(!shortcut_matches("zzz", "Work mode"));
    }

    #[test]
    fn restyle_replaces_label_and_icon_only() {
        let base = entry(shortcut_content("vpn0"));
        let next = restyled(&base, Some(ActionRingIcon::Bell), Some("VPN".into()));
        let next = next.expect("a valid action");
        assert_eq!(next.action(), base.action());
        assert_eq!(next.custom_icon(), Some(ActionRingIcon::Bell));
        assert_eq!(next.custom_label(), Some("VPN"));
        let plain = restyled(&base, None, None).expect("a valid action");
        assert_eq!(plain.custom_label(), None);
    }
}
