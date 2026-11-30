//! The clipboard history panel: a search box, the list of copied items and a
//! preview of the selected one.
//!
//! The agent decides when the panel shows and owns every item
//! ([`openlogi_ipc::ClipboardObservation`]); this module draws previews and
//! reports what the user chose. The panel takes the keyboard without
//! activating OpenLogi, so the app it was opened over stays in front.

mod keys;

use std::path::PathBuf;
use std::time::Duration;

use crate::text::tr;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, ClickEvent, Context,
    FocusHandle, HighlightStyle, InteractiveElement as _, IntoElement, KeyDownEvent, ListAlignment,
    ListState, MouseButton, MouseDownEvent, ObjectFit, ParentElement as _, Pixels, Point, Render,
    SharedString, Size, StatefulInteractiveElement as _, Styled, StyledImage as _, StyledText,
    Task, Window, WindowBackgroundAppearance, WindowHandle, div, hsla, img, list,
    prelude::FluentBuilder as _, px, svg,
};
use openlogi_core::brand::DeeplinkCommand;
use openlogi_core::clipboard::{
    ClearScope, ClipId, ClipKind, ClipSummary, ClipboardPage, ClipboardPanelView,
    ClipboardPreviewData, MatchSpan, PasteboardPermission, StorageBacking, TextDirection,
    drop_last_grapheme, truncate_graphemes,
};
use openlogi_core::switcher_layout::Material;
use openlogi_ui::action_icons::RING_CANCEL_ICON;
use openlogi_ui::switcher_palette::{Palette, custom};
use tokio::sync::mpsc::UnboundedSender;
use tracing::warn;

use self::keys::Key;

const WIDTH: f32 = 420.0;
const HEIGHT: f32 = 500.0;
const PREVIEW_WIDTH: f32 = 320.0;
const ROW_HEIGHT: f32 = 34.0;
const HEADER_HEIGHT: f32 = 44.0;
const FOOTER_HEIGHT: f32 = 28.0;
const RADIUS: f32 = 16.0;
const OPEN_FADE: Duration = Duration::from_millis(140);
/// Rows drawn beyond the visible part of the list.
const OVERDRAW: f32 = 200.0;
/// The most of a preview a row draws: more than fits, and little enough to lay
/// out 999 rows quickly. Cut on grapheme edges, then clipped by the row.
const ROW_GRAPHEMES: usize = 90;
/// How far Page Up and Page Down move.
const PAGE_ROWS: isize = 10;
/// The most text the preview pane draws.
const PREVIEW_GRAPHEMES: usize = 6000;

/// What the panel asks of the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    /// Search; `turn` comes back with the page, so a late one is dropped.
    Search {
        turn: u64,
        query: String,
    },
    Preview(ClipId),
    Choose {
        id: ClipId,
        plain: Option<bool>,
    },
    Paste {
        id: ClipId,
        plain: Option<bool>,
    },
    TogglePin(ClipId),
    Rename {
        id: ClipId,
        title: Option<String>,
    },
    Delete(ClipId),
    IgnoreApp(ClipId),
    Clear(ClearScope),
    Close(Option<(i32, i32)>),
}

/// What the agent answered.
#[derive(Clone, Debug)]
pub(crate) enum Reply {
    Page { turn: u64, page: ClipboardPage },
    Preview(Box<ClipboardPreviewData>),
}

/// What the typed text is for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Typing {
    Search,
    Title(ClipId),
}

/// The right-click menu: the item it is for, and where it opened.
struct Menu {
    id: ClipId,
    at: Point<Pixels>,
}

#[derive(Clone, Copy)]
enum MenuItem {
    Copy,
    PastePlain,
    Pin,
    Rename,
    IgnoreApp,
    Delete,
}

/// The panel window's view.
pub(crate) struct Panel {
    view: ClipboardPanelView,
    page: ClipboardPage,
    query: String,
    title: String,
    typing: Typing,
    selected: usize,
    list: ListState,
    focus: FocusHandle,
    requests: UnboundedSender<Request>,
    search_turn: u64,
    preview: Option<ClipboardPreviewData>,
    preview_open: bool,
    preview_timer: Option<Task<()>>,
    menu: Option<Menu>,
    scale: f32,
}

impl Panel {
    fn new(
        view: ClipboardPanelView,
        requests: UnboundedSender<Request>,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        let page = view.initial_page.clone();
        let mut panel = Self {
            list: ListState::new(page.items.len(), ListAlignment::Top, px(OVERDRAW)),
            view,
            page,
            query: String::new(),
            title: String::new(),
            typing: Typing::Search,
            selected: 0,
            focus: cx.focus_handle(),
            requests,
            search_turn: 0,
            preview: None,
            preview_open: false,
            preview_timer: None,
            menu: None,
            scale,
        };
        panel.arm_preview(cx);
        panel
    }

    /// Take a newer state of the open panel, keeping the query and selection.
    fn apply_view(&mut self, next: ClipboardPanelView, cx: &mut Context<Self>) {
        self.view = next;
        if self.query.is_empty() {
            let page = self.view.initial_page.clone();
            self.apply_page(page, cx);
        } else {
            self.search();
        }
        cx.notify();
    }

    fn apply_page(&mut self, page: ClipboardPage, cx: &mut Context<Self>) {
        let kept = self.selected_id();
        self.page = page;
        self.list.reset(self.page.items.len());
        self.selected = kept
            .and_then(|id| self.page.items.iter().position(|item| item.id == id))
            .unwrap_or_else(|| self.selected.min(self.page.items.len().saturating_sub(1)));
        self.list.scroll_to_reveal_item(self.selected);
        if self.selected_id() != kept {
            self.arm_preview(cx);
        }
        cx.notify();
    }

    fn apply_reply(&mut self, reply: Reply, cx: &mut Context<Self>) {
        match reply {
            Reply::Page { turn, page } if turn == self.search_turn && !self.query.is_empty() => {
                self.apply_page(page, cx);
            }
            Reply::Preview(data) if Some(data.meta.id) == self.selected_id() => {
                self.preview = Some(*data);
                cx.notify();
            }
            Reply::Page { .. } | Reply::Preview(_) => {}
        }
    }

    fn send(&self, request: Request) {
        let _ = self.requests.send(request);
    }

    fn search(&mut self) {
        self.search_turn += 1;
        self.send(Request::Search {
            turn: self.search_turn,
            query: self.query.clone(),
        });
    }

    fn query_changed(&mut self, cx: &mut Context<Self>) {
        self.selected = 0;
        if self.query.is_empty() {
            self.search_turn += 1;
            let page = self.view.initial_page.clone();
            self.apply_page(page, cx);
            self.selected = 0;
            self.list.scroll_to_reveal_item(0);
        } else {
            self.search();
        }
        cx.notify();
    }

    fn selected_item(&self) -> Option<&ClipSummary> {
        self.page.items.get(self.selected)
    }

    fn selected_id(&self) -> Option<ClipId> {
        self.selected_item().map(|item| item.id)
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        if row == self.selected || row >= self.page.items.len() {
            return;
        }
        self.selected = row;
        self.arm_preview(cx);
        cx.notify();
    }

    fn move_by(&mut self, rows: isize, cx: &mut Context<Self>) {
        let last = self.page.items.len().saturating_sub(1);
        let row = self.selected.saturating_add_signed(rows).min(last);
        self.select(row, cx);
        self.list.scroll_to_reveal_item(self.selected);
    }

    /// Show the preview of the selection: now when the pane is open, else once
    /// the configured delay is over.
    fn arm_preview(&mut self, cx: &mut Context<Self>) {
        self.preview = None;
        self.preview_timer = None;
        let Some(id) = self.selected_id() else {
            return;
        };
        if self.preview_open {
            self.send(Request::Preview(id));
            return;
        }
        if self.view.preview_delay_ms == 0 {
            return;
        }
        let delay = Duration::from_millis(u64::from(self.view.preview_delay_ms));
        self.preview_timer = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(delay).await;
            let _ = panel.update(cx, |panel, cx| {
                if panel.selected_id() == Some(id) && panel.menu.is_none() {
                    panel.open_preview(cx);
                }
            });
        }));
    }

    fn open_preview(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_id() else {
            return;
        };
        self.preview_open = true;
        self.send(Request::Preview(id));
        cx.notify();
    }

    fn close(&mut self, window: &mut Window) {
        self.send(Request::Close(Some(origin(window))));
        window.remove_window();
    }

    /// Close the window first, so the keyboard is back with the app in front
    /// before the agent pastes into it.
    fn finish(&mut self, id: ClipId, paste: bool, plain: Option<bool>, window: &mut Window) {
        window.remove_window();
        self.send(if paste {
            Request::Paste { id, plain }
        } else {
            Request::Choose { id, plain }
        });
    }

    fn choose(&mut self, row: usize, force_paste: bool, plain: Option<bool>, window: &mut Window) {
        let Some(id) = self.page.items.get(row).map(|item| item.id) else {
            return;
        };
        let paste = force_paste || self.view.paste_on_select;
        self.finish(id, paste, plain, window);
    }

    fn typed(&mut self) -> &mut String {
        match self.typing {
            Typing::Search => &mut self.query,
            Typing::Title(_) => &mut self.title,
        }
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        match self.typing {
            Typing::Search => self.query_changed(cx),
            Typing::Title(_) => cx.notify(),
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let typing_empty = self.typing == Typing::Search && self.query.is_empty();
        let Some(key) = keys::key(&event.keystroke, typing_empty) else {
            return;
        };
        cx.stop_propagation();
        if self.menu.take().is_some() {
            cx.notify();
            if key == Key::Escape {
                return;
            }
        }
        if let Typing::Title(id) = self.typing {
            match key {
                Key::Choose => {
                    self.typing = Typing::Search;
                    let title = std::mem::take(&mut self.title);
                    let title = Some(title.trim().to_owned()).filter(|title| !title.is_empty());
                    self.send(Request::Rename { id, title });
                }
                Key::Escape => {
                    self.typing = Typing::Search;
                    self.title.clear();
                }
                Key::Erase | Key::EraseAll | Key::Type(_) => self.edit(key, cx),
                _ => {}
            }
            cx.notify();
            return;
        }
        self.on_list_key(key, window, cx);
    }

    fn edit(&mut self, key: Key, cx: &mut Context<Self>) {
        match key {
            Key::Erase => {
                // One extended grapheme, so a Persian letter keeps its marks.
                drop_last_grapheme(self.typed());
            }
            Key::EraseAll => self.typed().clear(),
            Key::Type(text) => self.typed().push_str(&text),
            _ => return,
        }
        self.edited(cx);
    }

    fn on_list_key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            Key::Move(rows) => self.move_by(rows, cx),
            Key::Page(pages) => self.move_by(pages * PAGE_ROWS, cx),
            Key::First => self.move_by(isize::MIN, cx),
            Key::Last => self.move_by(isize::MAX, cx),
            Key::Choose => self.choose(self.selected, false, None, window),
            Key::Paste { plain } => {
                self.choose(self.selected, true, plain.then_some(true), window);
            }
            Key::ChooseNth(row) => self.choose(row, false, None, window),
            Key::PasteNth(row) => self.choose(row, true, None, window),
            Key::ChoosePin(letter) => {
                let row = self.page.items.iter().position(|item| {
                    item.pin_key
                        .is_some_and(|pin| pin.eq_ignore_ascii_case(&letter))
                });
                if let Some(row) = row {
                    self.choose(row, false, None, window);
                }
            }
            Key::TogglePin => {
                if let Some(id) = self.selected_id() {
                    self.send(Request::TogglePin(id));
                }
            }
            Key::Delete => {
                if let Some(id) = self.selected_id() {
                    self.send(Request::Delete(id));
                }
            }
            Key::ClearUnpinned => self.send(Request::Clear(ClearScope::UnpinnedOnly)),
            Key::ClearAll => self.send(Request::Clear(ClearScope::All)),
            Key::OpenSettings => self.open_settings(window, cx),
            Key::Escape if self.query.is_empty() => self.close(window),
            Key::Escape => {
                self.query.clear();
                self.query_changed(cx);
            }
            Key::TogglePreview if self.preview_open => {
                self.preview_open = false;
                self.preview_timer = None;
                cx.notify();
            }
            Key::TogglePreview => self.open_preview(cx),
            Key::Erase | Key::EraseAll | Key::Type(_) => self.edit(key, cx),
        }
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.open_url(&DeeplinkCommand::OpenSettings.to_url());
        self.close(window);
    }

    fn run_menu(
        &mut self,
        item: MenuItem,
        id: ClipId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        cx.notify();
        match item {
            MenuItem::Copy => self.finish(id, false, None, window),
            MenuItem::PastePlain => self.finish(id, true, Some(true), window),
            MenuItem::Pin => self.send(Request::TogglePin(id)),
            MenuItem::Rename => {
                self.title = self
                    .page
                    .items
                    .iter()
                    .find(|item| item.id == id)
                    .and_then(|item| item.custom_title.clone())
                    .unwrap_or_default();
                self.typing = Typing::Title(id);
            }
            MenuItem::IgnoreApp => self.send(Request::IgnoreApp(id)),
            MenuItem::Delete => self.send(Request::Delete(id)),
        }
    }

    fn at(&self, logical: f32) -> Pixels {
        px(logical * self.scale)
    }

    fn header(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (text, hint) = match self.typing {
            Typing::Search => (&self.query, "clipboard.search"),
            Typing::Title(_) => (&self.title, "clipboard.rename"),
        };
        let empty = text.is_empty();
        let shown: SharedString = if empty {
            tr(hint)
        } else {
            SharedString::from(text.clone())
        };
        div()
            .id("clipboard-header")
            .flex_none()
            .h(self.at(HEADER_HEIGHT))
            .px(self.at(12.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(self.at(8.0))
            .border_b_1()
            .border_color(palette.tile_border)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .child(
                svg()
                    .path("action-icons/search.svg")
                    .size(self.at(15.0))
                    .flex_none()
                    .text_color(palette.label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(self.at(14.0))
                    .text_color(if empty { palette.label } else { palette.text })
                    .when(empty, |field| field.child(caret(palette, self.at(16.0))))
                    .child(shown)
                    .when(!empty, |field| field.child(caret(palette, self.at(16.0)))),
            )
            .when(self.view.show_title, |header| {
                header.child(
                    div()
                        .flex_none()
                        .text_size(self.at(11.0))
                        .text_color(palette.label)
                        .child(tr("clipboard.title")),
                )
            })
            .child(
                div()
                    .id("clipboard-close")
                    .flex_none()
                    .size(self.at(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|button| button.bg(palette.tile_selected))
                    .child(
                        svg()
                            .path(RING_CANCEL_ICON)
                            .size(self.at(12.0))
                            .text_color(palette.label),
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, window, _| this.close(window))),
            )
    }

    /// A line above the list for a state the user should know of.
    fn banner(&self) -> Option<SharedString> {
        if self.view.permission == PasteboardPermission::Denied {
            return Some(tr("clipboard.permission_denied"));
        }
        if self.view.paused {
            return Some(tr("clipboard.paused"));
        }
        if self.page.regex_error.is_some() {
            return Some(tr("clipboard.invalid_regex"));
        }
        matches!(
            self.view.storage,
            StorageBacking::InMemoryKeychainRefused { .. }
        )
        .then(|| tr("clipboard.memory_only"))
    }

    fn empty_text(&self) -> SharedString {
        match self.view.storage {
            StorageBacking::Disabled | StorageBacking::UnsupportedPlatform => tr("clipboard.off"),
            _ if !self.query.is_empty() => tr("clipboard.no_match"),
            _ => tr("clipboard.empty"),
        }
    }

    fn empty_state(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let off = matches!(self.view.storage, StorageBacking::Disabled);
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(self.at(10.0))
            .text_size(self.at(13.0))
            .text_color(palette.label)
            .child(self.empty_text())
            .when(off, |state| {
                state.child(
                    div()
                        .id("clipboard-settings")
                        .px(self.at(12.0))
                        .py(self.at(6.0))
                        .rounded(self.at(8.0))
                        .bg(palette.tile_selected)
                        .text_color(palette.text)
                        .cursor_pointer()
                        .child(tr("clipboard.open_settings"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                        ),
                )
            })
    }

    fn row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.page.items.get(index) else {
            return div().into_any_element();
        };
        let palette = Palette::of(&self.view.appearance);
        let selected = index == self.selected;
        let id = item.id;
        let hint = match (item.pin_key, index) {
            (Some(letter), _) => format!("⌘{}", letter.to_ascii_uppercase()),
            (None, 0..=8) => format!("⌘{}", index + 1),
            _ => String::new(),
        };
        div()
            .w_full()
            .px(self.at(6.0))
            .child(
                div()
                    .id(("clipboard-row", id))
                    .w_full()
                    .min_h(self.at(ROW_HEIGHT))
                    .px(self.at(8.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(self.at(8.0))
                    .rounded(self.at(8.0))
                    .when(selected, |row| row.bg(palette.tile_selected))
                    .cursor_pointer()
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.menu.is_none() {
                            this.select(index, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.select(index, cx);
                            this.menu = Some(Menu {
                                id,
                                at: event.position,
                            });
                            cx.notify();
                        }),
                    )
                    // A click always pastes; Option-click only copies.
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, _| {
                        if this.menu.is_none()
                            && let Some(id) = this.page.items.get(index).map(|item| item.id)
                        {
                            this.finish(id, !event.modifiers().alt, None, window);
                        }
                    }))
                    .child(self.row_icon(item, &palette))
                    .child(self.row_body(item, &palette))
                    .child(
                        div()
                            .flex_none()
                            .text_size(self.at(11.0))
                            .text_color(palette.label)
                            .child(age(item.last_copied_ms)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(self.at(26.0))
                            .text_right()
                            .text_size(self.at(11.0))
                            .text_color(if item.pin_key.is_some() {
                                palette.accent
                            } else {
                                palette.label
                            })
                            .child(hint),
                    ),
            )
            .into_any_element()
    }

    fn row_icon(&self, item: &ClipSummary, palette: &Palette) -> AnyElement {
        let side = self.at(18.0);
        if let Some(rgb) = item.swatch {
            return div()
                .size(side)
                .flex_none()
                .rounded(self.at(5.0))
                .border_1()
                .border_color(palette.tile_border)
                .bg(custom(rgb))
                .into_any_element();
        }
        let app = item
            .source_app_id
            .as_ref()
            .filter(|_| self.view.show_app_icon)
            .and_then(|id| self.view.app_icons.get(id));
        if let Some(path) = app {
            return img(PathBuf::from(path))
                .size(side)
                .flex_none()
                .into_any_element();
        }
        svg()
            .path(kind_icon(item.kind))
            .size(self.at(15.0))
            .mx(self.at(1.5))
            .flex_none()
            .text_color(palette.label)
            .into_any_element()
    }

    fn row_body(&self, item: &ClipSummary, palette: &Palette) -> AnyElement {
        let body = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(self.at(13.0))
            .text_color(palette.text)
            .when(item.direction == TextDirection::Rtl, |body| {
                body.text_right()
            });
        if item.kind == ClipKind::Image && item.custom_title.is_none() {
            let height = self.at(f32::from(self.view.image_row_height));
            return match &item.thumbnail_path {
                Some(path) => body
                    .py(self.at(4.0))
                    .child(
                        img(PathBuf::from(path))
                            .h(height)
                            .max_w(self.at(240.0))
                            .object_fit(ObjectFit::ScaleDown),
                    )
                    .into_any_element(),
                None => body.child(tr("clipboard.image")).into_any_element(),
            };
        }
        if item.kind == ClipKind::Files && item.file_count > 1 && item.custom_title.is_none() {
            let count = item.file_count;
            let label = rust_i18n::t!("clipboard.files", count = count).into_owned();
            let name = one_line(&item.preview);
            return body.child(format!("{label} · {name}")).into_any_element();
        }
        let (text, matches) = match &item.custom_title {
            Some(title) => (title, &item.title_matches),
            None => (&item.preview, &item.preview_matches),
        };
        let shown = truncate_graphemes(&one_line(text), ROW_GRAPHEMES);
        let highlights = highlights(&shown, matches, palette);
        body.child(StyledText::new(shown).with_highlights(highlights))
            .into_any_element()
    }

    fn preview_pane(&self, palette: &Palette) -> impl IntoElement + use<> {
        let pane = div()
            .id("clipboard-preview")
            .flex_none()
            .w(self.at(PREVIEW_WIDTH))
            .h_full()
            .p(self.at(12.0))
            .flex()
            .flex_col()
            .gap(self.at(10.0))
            .border_l_1()
            .border_color(palette.tile_border)
            .overflow_hidden();
        let Some(data) = &self.preview else {
            return pane;
        };
        let content = div()
            .id("clipboard-preview-content")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .text_size(self.at(12.0))
            .text_color(palette.text);
        let content = if let Some(path) = &data.image_path {
            content.child(
                img(PathBuf::from(path))
                    .w_full()
                    .max_h(self.at(HEIGHT - 150.0))
                    .object_fit(ObjectFit::Contain),
            )
        } else if data.file_paths.is_empty() {
            let text = data.full_text.as_deref().unwrap_or_default();
            let rtl = openlogi_core::clipboard::text_direction(text) == TextDirection::Rtl;
            content
                .when(rtl, gpui::Styled::text_right)
                .child(truncate_graphemes(text, PREVIEW_GRAPHEMES))
        } else {
            content.children(data.file_paths.iter().cloned())
        };
        let meta = &data.meta;
        let mut facts = Vec::new();
        if let Some(app) = meta
            .source_app_name
            .as_ref()
            .or(meta.source_app_id.as_ref())
        {
            facts.push((tr("clipboard.source"), app.clone()));
        }
        facts.push((tr("clipboard.first_copied"), age(meta.first_copied_ms)));
        facts.push((tr("clipboard.last_copied"), age(meta.last_copied_ms)));
        let mut size = bytes(meta.byte_size);
        if let Some(image) = meta.image_size {
            size = format!("{size} · {}×{}", image.width, image.height);
        }
        facts.push((tr("clipboard.size"), size));
        let copies = rust_i18n::t!("clipboard.copied_count", count = meta.copy_count).into_owned();
        pane.child(content).child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(self.at(3.0))
                .text_size(self.at(11.0))
                .children(facts.into_iter().map(|(name, value)| {
                    div()
                        .flex()
                        .flex_row()
                        .justify_between()
                        .gap(px(8.0))
                        .child(div().flex_none().text_color(palette.label).child(name))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(palette.text)
                                .child(value),
                        )
                }))
                .child(div().text_color(palette.label).child(copies)),
        )
    }

    fn menu_layer(
        &self,
        menu: &Menu,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        const ITEM_HEIGHT: f32 = 26.0;
        const MENU_WIDTH: f32 = 200.0;
        let id = menu.id;
        let item = self.page.items.iter().find(|item| item.id == id);
        let pinned = item.is_some_and(|item| item.pin_key.is_some());
        let has_app = item.is_some_and(|item| item.source_app_id.is_some());
        let entries: Vec<(MenuItem, &'static str)> = [
            (MenuItem::Copy, "clipboard.copy"),
            (MenuItem::PastePlain, "clipboard.paste_plain"),
            (
                MenuItem::Pin,
                if pinned {
                    "clipboard.unpin"
                } else {
                    "clipboard.pin"
                },
            ),
            (MenuItem::Rename, "clipboard.rename"),
            (MenuItem::IgnoreApp, "clipboard.ignore_app"),
            (MenuItem::Delete, "clipboard.delete"),
        ]
        .into_iter()
        .filter(|(item, _)| has_app || !matches!(item, MenuItem::IgnoreApp))
        .collect();
        let rows = u8::try_from(entries.len()).unwrap_or(u8::MAX);
        let height = self.at(ITEM_HEIGHT * f32::from(rows) + 10.0);
        let left = menu
            .at
            .x
            .min(self.at(WIDTH - MENU_WIDTH - 8.0))
            .max(px(0.0));
        let top = menu.at.y.min(self.at(HEIGHT - 8.0) - height).max(px(0.0));
        let solid = hsla(palette.card.h, palette.card.s, palette.card.l, 0.98);
        div()
            .absolute()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(self.at(MENU_WIDTH))
                    .p(self.at(5.0))
                    .rounded(self.at(9.0))
                    .bg(solid)
                    .border_1()
                    .border_color(palette.tile_border)
                    .shadow_lg()
                    .occlude()
                    .text_size(self.at(12.0))
                    .text_color(palette.text)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(entries.into_iter().enumerate().map(|(index, (item, key))| {
                        div()
                            .id(("clipboard-menu", index))
                            .h(self.at(ITEM_HEIGHT))
                            .px(self.at(8.0))
                            .flex()
                            .items_center()
                            .rounded(self.at(6.0))
                            .cursor_pointer()
                            .hover(|row| row.bg(palette.tile_selected))
                            .child(tr(key))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_menu(item, id, window, cx);
                            }))
                    })),
            )
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wanted = panel_size(self.scale, self.preview_open);
        if window.bounds().size != wanted {
            window.resize(wanted);
        }
        let palette = Palette::of(&self.view.appearance);
        apply_glass(window, &self.view, wanted, self.scale, &palette);
        let rows = cx.processor(|this, index: usize, _, cx| this.row(index, cx));
        let has_rows = !self.page.items.is_empty();
        let banner = self.banner();
        let menu = self
            .menu
            .as_ref()
            .map(|menu| self.menu_layer(menu, &palette, cx).into_any_element());
        let column = div()
            .flex_none()
            .w(self.at(WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .child(self.header(&palette, cx))
            .children(banner.map(|text| {
                div()
                    .flex_none()
                    .px(self.at(12.0))
                    .py(self.at(6.0))
                    .bg(palette.accent_soft)
                    .text_size(self.at(11.0))
                    .text_color(palette.text)
                    .child(text)
            }))
            .map(|column| {
                if has_rows {
                    column.child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .py(self.at(6.0))
                            .child(list(self.list.clone(), rows).size_full()),
                    )
                } else {
                    column.child(self.empty_state(&palette, cx))
                }
            })
            .when(self.view.show_footer, |column| {
                column.child(
                    div()
                        .flex_none()
                        .h(self.at(FOOTER_HEIGHT))
                        .px(self.at(12.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .border_t_1()
                        .border_color(palette.tile_border)
                        .text_size(self.at(10.0))
                        .text_color(palette.label)
                        .child(tr("clipboard.footer"))
                        .child(self.page.total_matches.to_string()),
                )
            });
        let root = div()
            .key_context("Clipboard")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .rounded(self.at(RADIUS * palette.radius_scale))
            .bg(palette.card)
            .border_1()
            .border_color(palette.border)
            .child(column)
            .when(self.preview_open, |root| {
                root.child(self.preview_pane(&palette))
            })
            .children(menu);
        if self.view.reduced_motion || cx.reduce_motion() {
            return root.into_any_element();
        }
        root.with_animation(
            "clipboard-open",
            Animation::new(OPEN_FADE),
            |root, delta| root.opacity(1.0 - (1.0 - delta).powi(2)),
        )
        .into_any_element()
    }
}

fn caret(palette: &Palette, height: Pixels) -> impl IntoElement + use<> {
    div().flex_none().w(px(1.5)).h(height).bg(palette.accent)
}

/// `text` on one line. Every replacement is one byte for one byte, so match
/// spans still fit.
fn one_line(text: &str) -> String {
    text.replace(['\n', '\r', '\t'], " ")
}

/// The highlights of `matches` inside `shown`, leaving out what does not fit.
fn highlights(
    shown: &str,
    matches: &[MatchSpan],
    palette: &Palette,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let mut ranges: Vec<std::ops::Range<usize>> = matches
        .iter()
        .map(|span| span.start as usize..span.end as usize)
        .filter(|range| {
            range.start < range.end
                && shown.is_char_boundary(range.start)
                && shown.is_char_boundary(range.end)
        })
        .collect();
    ranges.sort_by_key(|range| range.start);
    let mut end = 0;
    ranges.retain(|range| {
        let apart = range.start >= end;
        if apart {
            end = range.end;
        }
        apart
    });
    ranges
        .into_iter()
        .map(|range| {
            (
                range,
                HighlightStyle {
                    color: Some(palette.accent),
                    background_color: Some(palette.accent_soft),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect()
}

const fn kind_icon(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Text | ClipKind::RichText => "action-icons/scroll-text.svg",
        ClipKind::Link => "action-icons/globe.svg",
        ClipKind::Image => "action-icons/camera.svg",
        ClipKind::Files => "action-icons/file.svg",
        ClipKind::Color => "action-icons/sparkles.svg",
    }
}

/// How long ago `ms` was, in its largest unit.
fn age(ms: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        });
    age_of(now.saturating_sub(ms))
}

fn age_of(elapsed_ms: i64) -> String {
    let seconds = elapsed_ms.max(0) / 1000;
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3_600 => format!("{}m", seconds / 60),
        3_600..86_400 => format!("{}h", seconds / 3_600),
        _ => format!("{}d", seconds / 86_400),
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a size shown with one decimal needs no more precision"
)]
fn bytes(count: u64) -> String {
    const KIB: f64 = 1024.0;
    let count_f = count as f64;
    if count_f < KIB {
        format!("{count} B")
    } else if count_f < KIB * KIB {
        format!("{:.1} KB", count_f / KIB)
    } else {
        format!("{:.1} MB", count_f / KIB / KIB)
    }
}

fn panel_size(scale: f32, preview: bool) -> Size<Pixels> {
    let width = if preview {
        WIDTH + PREVIEW_WIDTH
    } else {
        WIDTH
    };
    Size {
        width: px(width * scale),
        height: px(HEIGHT * scale),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "screen coordinates fit an i32, and the cast saturates"
)]
fn origin(window: &Window) -> (i32, i32) {
    let origin = window.bounds().origin;
    (
        f32::from(origin.x).round() as i32,
        f32::from(origin.y).round() as i32,
    )
}

fn apply_glass(
    window: &Window,
    view: &ClipboardPanelView,
    size: Size<Pixels>,
    scale: f32,
    palette: &Palette,
) {
    let glass = matches!(
        view.appearance.material,
        Material::LiquidGlass | Material::Frosted
    )
    .then(|| crate::platform::Glass {
        x: 0.0,
        y: 0.0,
        w: f32::from(size.width),
        h: f32::from(size.height),
        radius: RADIUS * palette.radius_scale * scale,
        light: palette.light,
    });
    crate::platform::set_glass(window, glass);
}

fn open_windows(cx: &App) -> Vec<WindowHandle<Panel>> {
    cx.windows()
        .iter()
        .filter_map(gpui::AnyWindowHandle::downcast::<Panel>)
        .collect()
}

/// Whether the panel is open.
pub(crate) fn is_open(cx: &App) -> bool {
    !open_windows(cx).is_empty()
}

/// Close the panel and tell the agent: the user clicked elsewhere.
pub(crate) fn dismiss(cx: &mut App) {
    for handle in open_windows(cx) {
        let _ = handle.update(cx, |panel, window, _| panel.close(window));
    }
}

/// Hand an answer to the open panel.
pub(crate) fn reply(cx: &mut App, reply: &Reply) {
    for handle in open_windows(cx) {
        let _ = handle.update(cx, |panel, _, cx| panel.apply_reply(reply.clone(), cx));
    }
}

/// Show `shown`, updating the open panel in place, or close it when `None`.
pub(crate) fn present(
    cx: &mut App,
    shown: Option<ClipboardPanelView>,
    requests: &UnboundedSender<Request>,
) {
    let open = open_windows(cx);
    let Some(view) = shown else {
        for handle in open {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        return;
    };
    if let Some(handle) = open.first() {
        let _ = handle.update(cx, |panel, _, cx| panel.apply_view(view, cx));
        return;
    }
    let scale = f32::from(view.window_scale) / 100.0;
    let mut options = crate::platform::panel_window(
        cx,
        panel_size(scale, false),
        panel_size(scale, true),
        view.popup_position,
        view.last_origin,
    );
    options.window_background = WindowBackgroundAppearance::Transparent;
    let opened = cx.open_window(options, |window, cx| {
        let panel = cx.new(|cx| Panel::new(view, requests.clone(), scale, cx));
        let focus = panel.read(cx).focus.clone();
        window.focus(&focus, cx);
        panel
    });
    match opened {
        Ok(handle) => cx
            .spawn(async move |cx| {
                let taker =
                    handle.update(cx, |_, window, _| crate::platform::keyboard_taker(window));
                if let Ok(Some(take_keyboard)) = taker {
                    take_keyboard();
                }
                let _ = handle.update(cx, |_, window, cx| window.bounds_changed(cx));
            })
            .detach(),
        Err(error) => {
            warn!(%error, "could not open the clipboard panel");
            let _ = requests.send(Request::Close(None));
        }
    }
}

#[cfg(test)]
mod tests;
