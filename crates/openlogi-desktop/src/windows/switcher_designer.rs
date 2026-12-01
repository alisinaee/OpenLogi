//! The app switcher designer: a window that edits the overlay the DPI button
//! opens. The centre is the real overlay, drawn by the same code the overlay
//! process uses; the sidebar holds the apps and the inspector for the selection.
//!
//! Every edit goes through [`DesignerModel::apply`], which runs the core's
//! transactional edit operations, and each successful edit is saved at once
//! through [`AppState::commit_switcher_pages`], so the real overlay follows.

mod capture;
mod model;
mod pages;
mod profiles;
mod recipes;
mod script_form;
mod sidebar;
mod sources;
mod stage;
#[cfg(test)]
mod tests;
mod toolbar;
mod window_layout;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Context, CursorStyle, DispatchPhase, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, PathPromptOptions, Render, ScrollDelta, ScrollWheelEvent, SharedString,
    Size, Styled as _, Subscription, Task, TouchPhase, Window, div, prelude::FluentBuilder as _,
    px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{ActiveTheme as _, v_flex};
use openlogi_core::binding::{Action, ActionRingEntry, ApplicationTarget, RingAction};
use openlogi_core::switcher_layout::{
    Accent, Appearance, Geometry, LayoutError, MAX_OPACITY, MAX_PAGE_SCROLL_THRESHOLD_PX,
    MAX_ROW_HEIGHT, MIN_OPACITY, MIN_PAGE_SCROLL_THRESHOLD_PX, Material, PageScrollState, Rect, Rgb,
    Row, RowFilter, RowKind, ScrollInput, ScrollPhase, ScrollUnit, SwitcherLayout, SwitcherSources,
    TileContent, ViewRow, Widget, logical_px, shared_size,
};

use crate::state::{AppState, StateEvent};
use crate::ui::commit_slider::{CommitSlider, SliderRange};
use crate::ui::components::localize_placeholder;
use crate::ui::theme;
use crate::windows::{self, AuxWindow};
use model::{DesignerModel, Selection};

/// Preferred opening size of the designer window.
const DEFAULT_WINDOW_SIZE: Size<gpui::Pixels> = Size {
    width: px(1240.),
    height: px(780.),
};
/// Smallest size the designer window allows before crowding.
const MIN_WINDOW_SIZE: Size<gpui::Pixels> = Size {
    width: px(960.),
    height: px(640.),
};

/// Default, minimum, and maximum widths of the right sidebar, in px.
pub(super) const SIDEBAR_DEFAULT_W: f32 = 340.0;
pub(super) const SIDEBAR_MIN_W: f32 = 280.0;
pub(super) const SIDEBAR_MAX_W: f32 = 440.0;

/// Tile sizes offered in both the Inspector and a tile's context menu, as `(columns, rows)`.
pub(super) const TILE_SIZES: [(u8, u8); 7] =
    [(1, 1), (2, 1), (1, 2), (2, 2), (3, 1), (3, 2), (4, 2)];

/// Minimum pointer travel, in px, before a drag engages.
pub(super) const DRAG_SLOP: f32 = 6.0;

/// Whether a press has travelled far enough to be a drag rather than a click.
#[must_use]
pub(super) fn drag_has_started(start: (f32, f32), current: (f32, f32)) -> bool {
    (current.0 - start.0).hypot(current.1 - start.1) >= DRAG_SLOP
}

/// Direction to move in the designer's shared history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HistoryStep {
    /// Revert the previous edit.
    Undo,
    /// Reapply the last undone edit.
    Redo,
}

/// Visual tone and affordance of the stage notice banner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NoticeKind {
    /// A refused edit or error.
    Error,
    /// A reversible action (such as Reset or Template) offering an inline Undo.
    Undoable,
}

/// A temporary banner shown at the bottom of the stage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Notice {
    pub(super) text: SharedString,
    pub(super) kind: NoticeKind,
}

/// Open the designer, or focus it when it is already open.
pub fn open(cx: &mut App) {
    windows::open_or_focus_with_min(
        |reg| &mut reg.switcher_designer,
        window_title(),
        DEFAULT_WINDOW_SIZE,
        MIN_WINDOW_SIZE,
        SwitcherDesignerView::new,
        cx,
    );
}

/// The window's native title, shared by open and the live-language retitle.
pub(crate) fn window_title() -> SharedString {
    tr!("switcher_designer.title")
}

/// The name of a row in the overlay's language: the built-in rows are
/// translated, and a list shows the name the user gave it.
pub(crate) fn row_title(row: &ViewRow) -> SharedString {
    let key = match row.kind {
        RowKind::Windows => "app_switcher.windows",
        RowKind::Recent => "app_switcher.recent",
        RowKind::MostUsed => "app_switcher.most_used",
        RowKind::Clipboard => "app_switcher.clipboard",
        RowKind::Workspaces => "nav.workspaces",
        RowKind::List => return SharedString::from(row.name.clone()),
    };
    SharedString::from(tr!(key).to_string())
}

/// What a kind of row is called when it is offered.
pub(super) fn row_kind_name(kind: RowKind) -> SharedString {
    let key = match kind {
        RowKind::Windows => "app_switcher.windows",
        RowKind::Recent => "app_switcher.recent",
        RowKind::MostUsed => "app_switcher.most_used",
        RowKind::Clipboard => "app_switcher.clipboard",
        RowKind::Workspaces => "nav.workspaces",
        RowKind::List => "switcher_designer.row_kind_list",
    };
    SharedString::from(tr!(key).to_string())
}

/// The text of a page tab in the app's language: the first page has no name of
/// its own and shows "Main".
pub(crate) fn page_title(index: usize, name: &str) -> SharedString {
    if index == 0 && name.is_empty() {
        SharedString::from(tr!("app_switcher.page_main").to_string())
    } else {
        SharedString::from(name.to_owned())
    }
}

/// The title of a widget tile in the app's language; a script widget shows its own.
pub(crate) fn widget_title(widget: &Widget) -> SharedString {
    match openlogi_ui::switcher_card::widget_title_key(widget) {
        Some(key) => SharedString::from(tr!(key).to_string()),
        None => SharedString::from(openlogi_ui::switcher_card::widget_own_title(widget).to_owned()),
    }
}

/// The muted line of an unavailable widget tile, in the designer's language.
pub(crate) fn widget_note(widget: &Widget) -> SharedString {
    match widget {
        Widget::NowPlaying => SharedString::from(tr!("app_switcher.nothing_playing").to_string()),
        _ => SharedString::from(tr!("app_switcher.unavailable").to_string()),
    }
}

/// Which sidebar tab is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SidebarTab {
    /// The apps that can be dragged onto a list.
    Apps,
    /// Shortcuts and other actions that can be dragged onto a list.
    Actions,
    /// Live tiles that can be dragged onto a list.
    Widgets,
    /// The selection's settings, or the overlay's bans when nothing is selected.
    Inspector,
    /// How the switcher looks: theme, accent, material, corners, tiles and density.
    Look,
}

/// Whether the stage is showing editing chrome or a pure live overlay preview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum StageMode {
    /// Editable grid with selection, handles, and hidden-row controls.
    #[default]
    Edit,
    /// Pure live overlay preview with hover highlights and no editing chrome.
    Preview,
}

/// Studio background behind the card, so translucent, frosted, and light themes
/// can be judged against different surfaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum StageBackdrop {
    /// Quiet studio neutral matching the desktop theme.
    #[default]
    Studio,
    /// Layered atmospheric wallpaper surface to showcase glass and translucency.
    Wallpaper,
    /// Bright daylight canvas to check contrast over light apps.
    Light,
}

/// The designer window's root view.
pub struct SwitcherDesignerView {
    pub(super) model: DesignerModel,
    /// Live opacity while dragging the Look opacity slider, before release commits.
    opacity_preview: Option<u8>,
    /// The Look tab's opacity slider (previewing live, committing on release).
    pub(super) opacity_slider: CommitSlider<u8>,
    /// Live threshold while dragging the Page scroll threshold slider.
    pub(super) page_scroll_preview: Option<u16>,
    /// Page scroll threshold slider in the overlay inspector.
    pub(super) page_scroll_slider: CommitSlider<u16>,
    /// Interactive "Try it" sandbox pager state matching the overlay engine.
    pub(super) try_page_scroll: PageScrollState,
    /// Current sample page (`0..3`) shown in the "Try it" strip.
    pub(super) try_page: u8,
    /// Normalized sub-threshold pull shown in the "Try it" strip.
    pub(super) try_pull_frac: f32,
    /// Edge rubber-band excursion in the "Try it" strip.
    pub(super) try_bounce_px: f32,
    /// Epoch for timestamps fed into `try_page_scroll`.
    try_epoch: Instant,
    /// Current width of the right sidebar, in px, clamped to `SIDEBAR_MIN_W..=SIDEBAR_MAX_W`.
    pub(super) sidebar_w: f32,
    /// Edit vs live overlay preview mode on the stage.
    pub(super) stage_mode: StageMode,
    /// Studio backdrop behind the stage card.
    pub(super) stage_backdrop: StageBackdrop,
    /// Hovered clickable tile `(row_id, slot)` while in [`StageMode::Preview`].
    pub(super) preview_hover: Option<(u16, u16)>,
    /// Hovered page tab index while in [`StageMode::Preview`].
    pub(super) preview_tab_hover: Option<u8>,
    /// Custom hex accent input (`#RRGGBB`) in the Look tab.
    pub(super) custom_hex_input: Entity<InputState>,
    /// The tile inspector's own colour box: one or two hex colours.
    pub(super) tint_input: Entity<InputState>,
    /// The window capture in progress.
    capture_task: Option<gpui::Task<()>>,
    /// The window layout being put together in the Actions tab.
    window_layout: window_layout::WindowLayoutForm,
    /// The VPNs of the system's settings, read once for the Widgets tab. Filled
    /// in by `_vpn_load` on the background executor, so `scutil` never blocks the UI.
    pub(super) vpns: Vec<String>,
    /// The background read that fills `vpns`; dropping it cancels the read.
    _vpn_load: Task<()>,
    /// Last custom accent synced into `custom_hex_input`.
    custom_hex_sync: Option<String>,
    _custom_hex_sub: Subscription,
    /// What the overlay's views are filled from. The sample stands in while the
    /// agent is not reachable.
    pub(super) sources: SwitcherSources,
    /// Whether `sources` came from the agent.
    pub(super) live: bool,
    /// The installed apps, from the system's app catalogue.
    pub(super) installed: Vec<crate::windows::settings::pinned_apps::Installed>,
    /// Pre-resolved icon file paths (avoiding per-frame `.is_file()` syscalls on render).
    pub(super) resolved_icons: BTreeMap<String, std::path::PathBuf>,
    /// Whether the user expanded the full installed-apps list when search is empty.
    pub(super) show_all_installed: bool,
    pub(super) tab: SidebarTab,
    /// The drag in progress on the stage, if any.
    pub(super) gesture: Option<Gesture>,
    /// The content of an item being dragged in from the sidebar.
    pub(super) dragged_item: Option<TileContent>,
    /// The name of the item being dragged, shown while it follows the pointer.
    pub(super) dragged_name: String,
    /// Search for the Apps tab.
    pub(super) app_search: Entity<InputState>,
    _app_search_sub: Subscription,
    /// Dedicated search for the Row Inspector's "Show only in" picker.
    pub(super) when_search: Entity<InputState>,
    _when_search_sub: Subscription,
    /// The custom command box in the Actions tab.
    pub(super) command_input: Entity<InputState>,
    _command_sub: Subscription,
    /// The custom keyboard shortcut box in the Actions tab.
    pub(super) shortcut_input: Entity<InputState>,
    _shortcut_sub: Subscription,
    /// The Recipes inputs and the Apple Shortcut list.
    recipes: recipes::Recipes,
    script: script_form::ScriptForm,
    /// The inspector's label box for an action tile.
    pub(super) label_input: Entity<InputState>,
    /// The tile and label the label box was last filled from.
    label_sync: Option<(u16, usize, Option<String>)>,
    _label_sub: Subscription,
    /// The inspector's name box for a custom List row.
    pub(super) row_name_input: Entity<InputState>,
    /// The list row and name the row-name box was last filled from.
    row_name_sync: Option<(u16, String)>,
    _row_name_sub: Subscription,
    /// The native picker in progress, if any.
    picking: Option<Task<()>>,
    /// Where the stage's top-left corner is, in window px, and its scale. The stage sets both while drawing.
    pub(super) stage_origin: Rc<Cell<(f32, f32)>>,
    pub(super) stage_scale: Rc<Cell<f32>>,
    /// Tiles mid-move, keyed by `(row id, index in the row's tiles)`.
    pub(super) motion: BTreeMap<(u16, String), Motion>,
    /// Where each tile was last drawn, to tell when it has moved.
    targets: BTreeMap<(u16, String), Rect>,
    /// The landing outline of the drag in progress, sliding between cells.
    landing: Option<Motion>,
    /// The stage's position and scale when the drag began. Cells are hit-tested
    /// against this, so a row growing under the pointer cannot change the answer.
    drag_frame: ((f32, f32), f32),
    focus: FocusHandle,
    appearance_obs: Option<Subscription>,
    _activation_obs: Subscription,
    _state_obs: Subscription,
    _poll: Task<()>,
    /// Temporary banner shown at the bottom of the stage (errors or undoable actions).
    pub(super) notice: Option<Notice>,
    /// Clears `notice`; replacing it cancels the previous timer.
    notice_timer: Option<Task<()>>,
}

impl SwitcherDesignerView {
    /// Read the persisted switcher layout, extra pages, and appearance from `AppState`.
    fn initial_model(cx: &App) -> DesignerModel {
        let (layout, extra, appearance) = AppState::try_read(cx).map_or_else(
            || (SwitcherLayout::default(), Vec::new(), Appearance::default()),
            |state| {
                let settings = state.app_settings();
                (
                    SwitcherLayout::resolve(
                        &settings.app_switcher_layout,
                        &settings.pinned_apps,
                        &settings.app_switcher_rules,
                    ),
                    settings.app_switcher_pages.clone(),
                    settings.app_switcher_appearance.clone(),
                )
            },
        );
        DesignerModel::with_pages_and_appearance(layout, extra, appearance)
    }

    /// Build the Look tab's live-previewing Opacity slider. Moving opacity while
    /// on `Material::Solid` automatically promotes the card to `Translucent`.
    fn build_opacity_slider(initial: u8, cx: &mut Context<Self>) -> CommitSlider<u8> {
        CommitSlider::previewing(
            SliderRange::new(MIN_OPACITY, MAX_OPACITY).step(5.0),
            initial.clamp(MIN_OPACITY, MAX_OPACITY),
            cx,
            |this, value, _| {
                this.opacity_preview = Some(value);
            },
            |this, value, cx| {
                this.opacity_preview = None;
                let mut next = this.model.appearance().clone();
                if next.material == Material::Solid {
                    next.material = Material::Translucent;
                }
                next.opacity = value;
                this.change_appearance(next, cx);
            },
        )
    }

    /// Build the Page scroll threshold slider (`MIN_PAGE_SCROLL_THRESHOLD_PX..=MAX_PAGE_SCROLL_THRESHOLD_PX`).
    fn build_page_scroll_slider(initial: u16, cx: &mut Context<Self>) -> CommitSlider<u16> {
        CommitSlider::previewing(
            SliderRange::new(
                MIN_PAGE_SCROLL_THRESHOLD_PX,
                MAX_PAGE_SCROLL_THRESHOLD_PX,
            )
            .step(10.0),
            initial.clamp(MIN_PAGE_SCROLL_THRESHOLD_PX, MAX_PAGE_SCROLL_THRESHOLD_PX),
            cx,
            |this, value, _| {
                this.page_scroll_preview = Some(value);
            },
            |this, value, cx| {
                this.page_scroll_preview = None;
                let _ = this.edit(cx, |layout| {
                    let mut next = layout.page_scroll;
                    next.threshold_px = value;
                    layout.set_page_scroll(next)
                });
            },
        )
    }

    /// Create the Look tab's custom hex accent input (`#RRGGBB`).
    fn build_hex_input(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Subscription) {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.custom_hex_placeholder"))
        });
        let sub = cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit_custom_hex(cx),
            InputEvent::Focus => {}
        });
        (input, sub)
    }

    /// Create a search input that repaints the view as the user types.
    fn search_input(
        placeholder: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Subscription) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let sub = cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        (input, sub)
    }

    /// The designer, starting from the layout the switcher uses now.
    #[expect(
        clippy::too_many_lines,
        reason = "one initializer for the window's whole state"
    )]
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (app_search, app_search_sub) =
            Self::search_input(tr!("switcher_designer.search_apps"), window, cx);
        let (when_search, when_search_sub) =
            Self::search_input(tr!("switcher_designer.search_apps"), window, cx);
        let command_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.command_placeholder"))
        });
        let command_sub = cx.subscribe(
            &command_input,
            |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.add_command(cx),
                _ => {}
            },
        );
        let shortcut_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Cmd+Shift+C"));
        let shortcut_sub =
            cx.subscribe(
                &shortcut_input,
                |this, _, event: &InputEvent, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.add_shortcut(cx),
                    _ => {}
                },
            );
        let label_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.label_placeholder"))
        });
        let label_sub = cx.subscribe(&label_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_label(cx);
            }
        });
        let row_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.rename_row_placeholder"))
        });
        let row_name_sub = cx.subscribe(&row_name_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_row_name(cx);
            }
        });
        let model = Self::initial_model(cx);
        let initial_page_scroll = model.draft().page_scroll;
        let opacity_slider = Self::build_opacity_slider(model.appearance().opacity, cx);
        let page_scroll_slider =
            Self::build_page_scroll_slider(initial_page_scroll.clamped_threshold_px(), cx);
        let (custom_hex_input, custom_hex_sub) = Self::build_hex_input(window, cx);
        let tint_input = cx.new(|cx| InputState::new(window, cx).placeholder("#0EA5E9 #2563EB"));
        let sender = AppState::try_read(cx).map(AppState::ipc_sender);
        let state_obs = AppState::repaint_on(cx, |event| {
            matches!(
                event,
                StateEvent::SettingsChanged
                    | StateEvent::AgentChanged
                    | StateEvent::LanguageChanged
            )
        });
        let activation_obs = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() && this.gesture.is_some() {
                this.cancel_gesture(cx);
            }
        });
        let vpn_load = cx.spawn(async move |view, cx| {
            let vpns = cx
                .background_executor()
                .spawn(async { capture::vpn_names() })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.vpns = vpns;
                cx.notify();
            });
        });
        Self {
            model,
            opacity_preview: None,
            opacity_slider,
            page_scroll_preview: None,
            page_scroll_slider,
            try_page_scroll: PageScrollState::new(initial_page_scroll),
            try_page: 0,
            try_pull_frac: 0.0,
            try_bounce_px: 0.0,
            try_epoch: Instant::now(),
            sidebar_w: SIDEBAR_DEFAULT_W,
            stage_mode: StageMode::Edit,
            stage_backdrop: StageBackdrop::Studio,
            preview_hover: None,
            preview_tab_hover: None,
            custom_hex_input,
            tint_input,
            capture_task: None,
            window_layout: window_layout::WindowLayoutForm::new(),
            vpns: Vec::new(),
            _vpn_load: vpn_load,
            custom_hex_sync: None,
            _custom_hex_sub: custom_hex_sub,
            sources: sources::with_sample_readings(SwitcherSources::sample()),
            live: false,
            installed: Vec::new(),
            resolved_icons: BTreeMap::new(),
            show_all_installed: false,
            tab: SidebarTab::Apps,
            gesture: None,
            dragged_item: None,
            dragged_name: String::new(),
            app_search,
            _app_search_sub: app_search_sub,
            when_search,
            _when_search_sub: when_search_sub,
            command_input,
            _command_sub: command_sub,
            shortcut_input,
            _shortcut_sub: shortcut_sub,
            recipes: recipes::Recipes::new(window, cx),
            script: script_form::ScriptForm::new(window, cx),
            label_input,
            label_sync: None,
            _label_sub: label_sub,
            row_name_input,
            row_name_sync: None,
            _row_name_sub: row_name_sub,
            picking: None,
            stage_origin: Rc::new(Cell::new((0.0, 0.0))),
            stage_scale: Rc::new(Cell::new(1.0)),
            motion: BTreeMap::new(),
            targets: BTreeMap::new(),
            landing: None,
            drag_frame: ((0.0, 0.0), 1.0),
            focus: cx.focus_handle(),
            appearance_obs: None,
            _activation_obs: activation_obs,
            _state_obs: state_obs,
            _poll: sources::spawn_poll(cx, sender),
            notice: None,
            notice_timer: None,
        }
    }

    /// Replace the sources with the agent's answer, or the sample when there is none.
    /// Returns `true` only when the sources or live state actually changed, avoiding
    /// unnecessary full-sidebar repaints every 2s while idle.
    pub(super) fn receive_sources(&mut self, fetched: Option<SwitcherSources>) -> bool {
        let (next_sources, next_live) = match fetched {
            Some(sources) => (sources::with_sample_readings(sources), true),
            None => (
                sources::with_sample_readings(SwitcherSources::sample()),
                false,
            ),
        };
        if self.live == next_live && self.sources == next_sources {
            return false;
        }
        // Only recompute icon file paths when the icon map changed.
        if self.sources.icons != next_sources.icons {
            self.resolved_icons = next_sources
                .icons
                .iter()
                .map(|(id, path)| {
                    let color_path = std::path::Path::new(path).with_extension("color.png");
                    let chosen = if color_path.is_file() {
                        color_path
                    } else {
                        std::path::PathBuf::from(path)
                    };
                    (id.clone(), chosen)
                })
                .collect();
        }
        self.sources = next_sources;
        self.live = next_live;
        true
    }

    /// The committed appearance, owned by the model's shared history.
    pub(super) fn appearance(&self) -> &Appearance {
        self.model.appearance()
    }

    /// The appearance shown on the stage right now, including any live slider preview.
    pub(super) fn preview_appearance(&self) -> Appearance {
        let mut appearance = self.model.appearance().clone();
        if let Some(opacity) = self.opacity_preview {
            if appearance.material == Material::Solid {
                appearance.material = Material::Translucent;
            }
            appearance.opacity = opacity;
        }
        appearance
    }

    /// Switch between Edit mode and live Preview mode, clearing transient drag/hover state.
    pub(super) fn set_stage_mode(&mut self, mode: StageMode, cx: &mut Context<Self>) {
        if self.stage_mode == mode {
            return;
        }
        self.stage_mode = mode;
        self.gesture = None;
        self.dragged_item = None;
        self.preview_hover = None;
        self.preview_tab_hover = None;
        cx.notify();
    }

    /// Sync the Look tab's custom hex box when the stored custom accent changes.
    fn sync_custom_hex_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = match self.appearance().accent {
            Accent::Custom(rgb) => Some(rgb.to_hex()),
            _ => None,
        };
        if wanted == self.custom_hex_sync {
            return;
        }
        if let Some(hex) = &wanted {
            self.custom_hex_input
                .update(cx, |input, cx| input.set_value(hex.clone(), window, cx));
        }
        self.custom_hex_sync = wanted;
    }

    /// Apply a valid `#RRGGBB` value from `custom_hex_input` as `Accent::Custom`.
    pub(super) fn commit_custom_hex(&mut self, cx: &mut Context<Self>) {
        let text = self.custom_hex_input.read(cx).value().to_string();
        let Some(rgb) = Rgb::from_hex(&text) else {
            return;
        };
        let mut next = self.appearance().clone();
        next.accent = Accent::Custom(rgb);
        self.custom_hex_sync = Some(rgb.to_hex());
        self.change_appearance(next, cx);
    }

    /// The automatic rows this page does not have, so they can be added back.
    pub(super) fn missing_rows(&self) -> Vec<RowKind> {
        [
            RowKind::Windows,
            RowKind::Recent,
            RowKind::MostUsed,
            RowKind::Clipboard,
            RowKind::Workspaces,
        ]
        .into_iter()
        .filter(|kind| self.draft().rows.iter().all(|row| row.kind != *kind))
        .collect()
    }

    /// Add a row of `kind` at the bottom and select it.
    pub(super) fn add_row_of(&mut self, kind: RowKind, cx: &mut Context<Self>) {
        let clip_defaults = (kind == RowKind::Clipboard).then(|| {
            AppState::try_read(cx)
                .map(|state| state.clipboard_settings().clone())
                .unwrap_or_default()
        });
        if let Ok(id) = self.edit(cx, |layout| {
            let id = layout.add_row(kind)?;
            if let Some(clip) = &clip_defaults {
                layout.set_clipboard_mode(id, clip.switcher_mode)?;
                layout.set_clipboard_rows(id, clip.clamped_switcher_rows())?;
                layout.set_clipboard_pinned_only(id, clip.switcher_pinned_only)?;
                layout.set_clipboard_show_contents(id, clip.switcher_show_contents)?;
            }
            Ok(id)
        }) {
            self.select(Selection::Row(id), cx);
        }
    }

    /// Remove a row of any kind and everything in it. Undo brings it back.
    pub(super) fn delete_row(&mut self, id: u16, cx: &mut Context<Self>) {
        if self.edit(cx, |layout| layout.remove_row(id)).is_ok() {
            self.select(Selection::None, cx);
        }
    }

    /// Duplicate tile `(row_id, index)` into the first free cell of the same row.
    pub(super) fn duplicate_tile(&mut self, row_id: u16, index: usize, cx: &mut Context<Self>) {
        let content = self
            .draft()
            .rows
            .iter()
            .find(|r| r.id == row_id)
            .and_then(|r| r.tiles.get(index))
            .map(|t| t.content.clone());
        let Some(content) = content else {
            return;
        };
        let _ = self.edit(cx, |layout| layout.place_first_free(row_id, content));
    }

    /// Nudge or resize the currently selected tile with keyboard arrow keys.
    fn nudge_selected_tile(&mut self, dx: i8, dy: i8, resize: bool, cx: &mut Context<Self>) {
        let Selection::Tile(row_id, index) = self.model.selection() else {
            return;
        };
        let tile = self
            .draft()
            .rows
            .iter()
            .find(|r| r.id == row_id)
            .and_then(|r| r.tiles.get(index))
            .cloned();
        let Some(tile) = tile else {
            return;
        };
        if resize {
            let next_w = tile.w.saturating_add_signed(dx).max(1);
            let next_h = tile.h.saturating_add_signed(dy).max(1);
            if (next_w, next_h) != (tile.w, tile.h) {
                let _ = self.edit(cx, |layout| {
                    layout.resize_tile(row_id, index, next_w, next_h)
                });
            }
        } else {
            let Some(next_col) = tile.col.checked_add_signed(dx) else {
                return;
            };
            let Some(next_line) = tile.line.checked_add_signed(dy) else {
                return;
            };
            let _ = self.edit(cx, |layout| {
                layout.move_tile(row_id, index, row_id, (next_col, next_line))
            });
        }
    }

    /// The layout the designer edits.
    /// The selected action tile, as `(row id, index, entry)`.
    fn selected_action_tile(&self) -> Option<(u16, usize, ActionRingEntry)> {
        let Selection::Tile(row, index) = self.model.selection() else {
            return None;
        };
        let tile = self
            .draft()
            .rows
            .iter()
            .find(|candidate| candidate.id == row)?
            .tiles
            .get(index)?;
        match &tile.content {
            TileContent::Action(entry) => Some((row, index, entry.clone())),
            TileContent::Slot | TileContent::App(_) | TileContent::Widget(_) => None,
        }
    }

    /// The selected custom list row, as `(row id, name)`.
    fn selected_list_row(&self) -> Option<(u16, String)> {
        let Selection::Row(row_id) = self.model.selection() else {
            return None;
        };
        let row = self
            .draft()
            .rows
            .iter()
            .find(|candidate| candidate.id == row_id)?;
        (row.kind == RowKind::List).then(|| (row.id, row.name.clone()))
    }

    /// Fill the inspector's label box from the selected action tile, once per
    /// tile and label, so typing is never overwritten.
    fn sync_label_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self
            .selected_action_tile()
            .map(|(row, index, entry)| (row, index, entry.custom_label().map(str::to_owned)));
        if key == self.label_sync {
            return;
        }
        let text = key
            .as_ref()
            .and_then(|(_, _, label)| label.clone())
            .unwrap_or_default();
        self.label_input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.label_sync = key;
    }

    /// Fill the inspector's row-name box from the selected list row, once per
    /// row and name, so typing is never overwritten.
    fn sync_row_name_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.selected_list_row();
        if key == self.row_name_sync {
            return;
        }
        let text = key
            .as_ref()
            .map(|(_, name)| name.clone())
            .unwrap_or_default();
        self.row_name_input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.row_name_sync = key;
    }

    /// Save the label box into the tile it was filled from. A blank box restores
    /// the action's own name.
    fn commit_label(&mut self, cx: &mut Context<Self>) {
        let Some((row, index, _)) = self.label_sync.clone() else {
            return;
        };
        if self.selected_action_tile().map(|(r, i, _)| (r, i)) != Some((row, index)) {
            return;
        }
        let text = self.label_input.read(cx).value().trim().to_owned();
        let label = (!text.is_empty()).then_some(text);
        self.restyle_tile(
            row,
            index,
            |entry| recipes::restyled(entry, entry.custom_icon(), label),
            cx,
        );
    }

    /// Save the row-name box into the list row it was filled from.
    fn commit_row_name(&mut self, cx: &mut Context<Self>) {
        let Some((row_id, current)) = self.row_name_sync.clone() else {
            return;
        };
        if self.selected_list_row().map(|(id, _)| id) != Some(row_id) {
            return;
        }
        let text = self.row_name_input.read(cx).value().trim().to_owned();
        if text.is_empty() || text == current {
            return;
        }
        if self
            .edit(cx, |layout| layout.rename_row(row_id, &text))
            .is_ok()
        {
            self.row_name_sync = Some((row_id, text));
        }
    }

    pub(super) fn draft(&self) -> &SwitcherLayout {
        self.model.draft()
    }

    /// The geometry `layout` is drawn with: the page's own rows laid out and
    /// expanded to the size every page of the switcher shares, so the card keeps
    /// one size as the user moves between pages. The other pages are measured at
    /// `layout`'s density.
    pub(super) fn page_geometry(&self, layout: &SwitcherLayout, filter: RowFilter) -> Geometry {
        let pages = self.model.page_names().len();
        let others: Vec<SwitcherLayout> = self
            .model
            .other_layouts()
            .map(|other| SwitcherLayout {
                density: layout.density,
                ..other.clone()
            })
            .collect();
        let size = shared_size(others.iter().chain(std::iter::once(layout)), filter, pages);
        let mut geometry = layout.geometry_paged(filter, pages);
        geometry.expand_to(size);
        geometry
    }

    /// Apply one edit, and save the result when it changed the layout. A
    /// rejected edit changes nothing and is returned to the caller.
    pub(super) fn edit<T>(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut SwitcherLayout) -> Result<T, LayoutError>,
    ) -> Result<T, LayoutError> {
        let changed_before = self.model.draft().clone();
        let out = match self.model.apply(edit) {
            Ok(out) => out,
            Err(error) => {
                self.show_notice(error, cx);
                return Err(error);
            }
        };
        self.notice = None;
        self.refresh_motion();
        if *self.model.draft() != changed_before {
            self.save(cx);
        }
        cx.notify();
        Ok(out)
    }

    /// Replace the page being edited with `next`, as one undo step, and optionally
    /// show an undoable confirmation notice.
    pub(super) fn replace_layout_with_notice(
        &mut self,
        next: SwitcherLayout,
        notice: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let done = self.model.replace_layout(next);
        let succeeded = done.is_ok();
        self.finish_page_change(done, cx);
        if succeeded && let Some(text) = notice {
            self.show_banner(text, NoticeKind::Undoable, cx);
        }
    }

    /// Tell the user why an edit was refused, for a few seconds.
    pub(super) fn show_notice(&mut self, error: LayoutError, cx: &mut Context<Self>) {
        self.show_banner(SharedString::from(error.to_string()), NoticeKind::Error, cx);
    }

    /// Show a temporary banner at the bottom of the stage.
    fn show_banner(&mut self, text: SharedString, kind: NoticeKind, cx: &mut Context<Self>) {
        self.notice = Some(Notice { text, kind });
        self.notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Step the unified history back or forward, then save both pages and appearance
    /// if either changed.
    pub(super) fn step_history(&mut self, step: HistoryStep, cx: &mut Context<Self>) {
        let pages_before = self.model.stored();
        let appearance_before = self.model.appearance().clone();
        let moved = match step {
            HistoryStep::Undo => self.model.undo(),
            HistoryStep::Redo => self.model.redo(),
        };
        if moved {
            self.notice = None;
            self.opacity_preview = None;
            self.page_scroll_preview = None;
            self.refresh_motion();
            if self.model.stored() != pages_before {
                self.save(cx);
            }
            if *self.model.appearance() != appearance_before {
                self.save_appearance(cx);
            }
            cx.notify();
        }
    }

    /// Feed scroll wheel events inside the inspector's "Try it" strip through [`PageScrollState`].
    pub(super) fn try_scroll_wheel(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
        self.try_page_scroll.set_settings(self.draft().page_scroll);
        let (dx, dy, unit, phase) = match event.delta {
            ScrollDelta::Pixels(delta) => {
                let phase = match event.touch_phase {
                    TouchPhase::Started => ScrollPhase::Began,
                    TouchPhase::Moved => ScrollPhase::Moved,
                    TouchPhase::Ended | TouchPhase::Cancelled => ScrollPhase::Ended,
                };
                (
                    f32::from(delta.x),
                    f32::from(delta.y),
                    ScrollUnit::Pixels,
                    phase,
                )
            }
            ScrollDelta::Lines(delta) => (delta.x, delta.y, ScrollUnit::Lines, ScrollPhase::Discrete),
        };
        let now_ms = u64::try_from(self.try_epoch.elapsed().as_millis()).unwrap_or(u64::MAX);
        let step = self.try_page_scroll.feed(
            ScrollInput {
                dx,
                dy,
                unit,
                phase,
                now_ms,
            },
            self.try_page,
            3,
        );
        self.try_pull_frac = step.visual_offset_frac;
        self.try_bounce_px = step.edge_bounce_px;
        if let Some(delta) = step.commit_delta {
            let next = (i16::from(self.try_page) + i16::from(delta)).clamp(0, 2);
            self.try_page = u8::try_from(next).unwrap_or(0);
        }
        cx.notify();
    }

    /// Change the appearance to `next`, recording it in the shared undo history.
    /// Choosing the current appearance changes nothing.
    pub(super) fn change_appearance(&mut self, next: Appearance, cx: &mut Context<Self>) {
        if !self.model.set_appearance(next) {
            return;
        }
        self.opacity_preview = None;
        self.notice = None;
        self.save_appearance(cx);
        cx.notify();
    }

    /// Store the appearance the Look tab shows: the agent reloads, so the
    /// real overlay follows at once.
    fn save_appearance(&self, cx: &mut Context<Self>) {
        let appearance = self.model.appearance().clone();
        AppState::apply(cx, |state| state.commit_switcher_appearance(appearance));
    }

    /// Save the draft: the agent reloads, so the real overlay changes at once.
    fn save(&self, cx: &mut Context<Self>) {
        let (first, extra) = self.model.stored();
        AppState::apply(cx, |state| state.commit_switcher_pages(first, extra));
    }

    /// Select `selection`, and open the inspector when something is selected.
    pub(super) fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
        self.model.select(selection);
        if selection != Selection::None {
            self.tab = SidebarTab::Inspector;
        }
        cx.notify();
    }

    /// The apps whose icons the sidebar needs, capped to one request's worth.
    /// What the search shows comes first, so a match always gets its icon.
    pub(super) fn icon_ids(&self, cx: &App) -> Vec<String> {
        let query = self.app_search.read(cx).value().to_string();
        let (shown, rest): (Vec<_>, Vec<_>) = self
            .installed
            .iter()
            .partition(|app| sidebar::app_matches(&query, &app.id, &app.name));
        shown
            .into_iter()
            .chain(rest)
            .take(60)
            .map(|app| app.id.clone())
            .collect()
    }

    /// The move gesture after the pointer moved to `(x, y)`: whether it has become
    /// a drag yet, and the cell the tile would land on. A target the rules reject
    /// keeps the previous one; far outside the card there is none.
    fn moved_tile(&self, gesture: Gesture, x: f32, y: f32) -> Gesture {
        let mut next = gesture;
        let Gesture::Move {
            from_row,
            index,
            size,
            origin,
            start,
            pointer,
            target,
            lifted_at,
        } = &mut next
        else {
            return gesture;
        };
        *pointer = (x, y);
        if lifted_at.is_none() && drag_has_started(*start, (x, y)) {
            *lifted_at = Some(Instant::now());
        }
        if lifted_at.is_some() {
            let scale = self.drag_frame.1;
            let corner = (
                origin.0 + (x - start.0) / scale,
                origin.1 + (y - start.1) / scale,
            );
            match self.cell_under(corner, *size, *target) {
                None => *target = None,
                Some((row, col, line)) => {
                    let mut probe = self.draft().clone();
                    if probe.move_tile(*from_row, *index, row, (col, line)).is_ok() {
                        *target = Some((row, col, line));
                    }
                }
            }
        }
        next
    }

    /// The cell a tile of `size` cells with its top-left corner at `corner`, in
    /// layout px, lands on. `None` away from the card. The `previous` cell holds
    /// on past the halfway line, so the target never flickers between two cells.
    fn cell_under(
        &self,
        corner: (f32, f32),
        size: (u8, u8),
        previous: Option<(u16, u8, u8)>,
    ) -> Option<(u16, u8, u8)> {
        let layout = self.base_layout();
        let geometry = self.page_geometry(&layout, RowFilter::All);
        let step = logical_px(layout.cell.px() + layout.cell.gap());
        let (w, h) = span_px(&layout, size);
        let centre = (corner.0 + w / 2.0, corner.1 + h / 2.0);
        if centre.0 < -step || centre.0 > logical_px(geometry.w) + step {
            return None;
        }
        let distance = |body: Rect| {
            let (top, bottom) = (logical_px(body.y), logical_px(body.y + body.h));
            (top - centre.1).max(centre.1 - bottom).max(0.0)
        };
        let row = geometry
            .rows
            .iter()
            .min_by(|a, b| distance(a.body).total_cmp(&distance(b.body)))?;
        if distance(row.body) > step {
            return None;
        }
        let held = previous.filter(|cell| cell.0 == row.id);
        let col = sticky_cell(
            (corner.0 - logical_px(row.body.x)) / step,
            held.map(|cell| cell.1),
            layout.columns.saturating_sub(size.0),
        );
        let line = sticky_cell(
            (corner.1 - logical_px(row.body.y)) / step,
            held.map(|cell| cell.2),
            MAX_ROW_HEIGHT.saturating_sub(size.1),
        );
        Some((row.id, col, line))
    }

    /// Ask for an app, a folder or a file, and place it in the target list.
    pub(super) fn choose_path(&mut self, choice: PathChoice, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: choice != PathChoice::Folder,
            directories: choice == PathChoice::Folder,
            multiple: false,
            prompt: Some(tr!("switcher_designer.choose")),
        });
        self.picking = Some(cx.spawn(async move |view, cx| {
            let picked = receiver
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|paths| paths.into_iter().next());
            let Some(path) = picked else {
                return;
            };
            let content = match choice {
                PathChoice::App => {
                    let lookup = path.clone();
                    let id = cx
                        .background_executor()
                        .spawn(async move { bundle_id_for(&lookup) })
                        .await;
                    picked_app_content(&path, id)
                }
                PathChoice::Folder | PathChoice::File => shortcut_content(&path),
            };
            let Some(content) = content else {
                return;
            };
            let _ = view.update(cx, |this, cx| this.place_picked(content, cx));
        }));
    }

    /// Place a tile in the target list, reflowing whatever it lands on.
    pub(super) fn place_picked(&mut self, content: TileContent, cx: &mut Context<Self>) {
        if let Some(list) = self.target_list() {
            let _ = self.edit(cx, |layout| layout.place_first_free(list, content));
        }
    }

    /// Add the command typed in the Actions tab as a shell tile.
    pub(super) fn add_command(&mut self, cx: &mut Context<Self>) {
        let text = self.command_input.read(cx).value().to_string();
        if let Some(content) = command_content(&text) {
            self.place_picked(content, cx);
        }
    }

    /// Add the keyboard shortcut typed in the Actions tab as a custom shortcut tile.
    pub(super) fn add_shortcut(&mut self, cx: &mut Context<Self>) {
        let text = self.shortcut_input.read(cx).value().to_string();
        if let Some(content) = custom_shortcut_content(&text) {
            self.place_picked(content, cx);
        }
    }

    /// Press an app or action in the sidebar. It becomes a drag once the pointer travels.
    pub(super) fn begin_item(
        &mut self,
        content: TileContent,
        name: String,
        start: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        self.dragged_item = Some(content);
        self.dragged_name = name;
        self.drag_frame = (self.stage_origin.get(), self.stage_scale.get());
        self.gesture = Some(Gesture::Item {
            start,
            lifted_at: None,
            target: None,
            pointer: start,
        });
        cx.notify();
    }

    /// The item gesture after the pointer moved to `(x, y)`. The pointer's cell on
    /// the stage is found from the stage's screen position and scale.
    fn moved_item(&self, gesture: Gesture, x: f32, y: f32) -> Gesture {
        let mut next = gesture;
        let Gesture::Item {
            start,
            lifted_at,
            target,
            pointer,
        } = &mut next
        else {
            return gesture;
        };
        *pointer = (x, y);
        if lifted_at.is_none() && drag_has_started(*start, (x, y)) {
            *lifted_at = Some(Instant::now());
        }
        let ((left, top), scale) = self.drag_frame;
        if lifted_at.is_some()
            && scale > 0.0
            && let Some(content) = self.dragged_item.clone()
        {
            let size = content.default_span();
            let (w, h) = span_px(self.draft(), size);
            let corner = ((x - left) / scale - w / 2.0, (y - top) / scale - h / 2.0);
            *target = self
                .cell_under(corner, size, *target)
                .filter(|&(row, col, line)| {
                    let mut probe = self.draft().clone();
                    probe.drop_tile(row, (col, line), content).is_ok()
                });
        }
        next
    }

    /// Start a handle drag. The draft changes only when the drag is released.
    pub(super) fn begin_gesture(&mut self, gesture: Gesture, cx: &mut Context<Self>) {
        // A locked tile, or a tile in a locked row, never moves or resizes. A press
        // on it only selects it.
        if let Gesture::Move {
            from_row: row,
            index,
            ..
        }
        | Gesture::Tile { row, index, .. } = gesture
            && self.tile_is_locked(row, index)
        {
            if matches!(gesture, Gesture::Tile { .. }) {
                self.show_notice(LayoutError::Locked, cx);
            } else {
                self.select(Selection::Tile(row, index), cx);
            }
            return;
        }
        self.drag_frame = (self.stage_origin.get(), self.stage_scale.get());
        self.gesture = Some(gesture);
        cx.notify();
    }

    /// Whether the tile is locked itself or sits in a locked row.
    fn tile_is_locked(&self, row: u16, index: usize) -> bool {
        self.draft()
            .rows
            .iter()
            .find(|candidate| candidate.id == row)
            .is_some_and(|row| row.locked || row.tiles.get(index).is_some_and(|tile| tile.locked))
    }

    /// Follow the pointer during a handle drag.
    pub(super) fn drag_to(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let Some(gesture) = self.gesture else {
            return;
        };
        if let Gesture::Sidebar { start_x, start_w } = gesture {
            let next = (start_w + (start_x - x)).clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W);
            if (next - self.sidebar_w).abs() >= 0.5 {
                self.sidebar_w = next;
                cx.notify();
            }
            return;
        }
        if let Gesture::Item { .. } | Gesture::Move { .. } = gesture {
            let next = self.moved_tile(self.moved_item(gesture, x, y), x, y);
            if next != gesture {
                let retargeted = next.target() != gesture.target();
                self.gesture = Some(next);
                if retargeted {
                    self.refresh_motion();
                }
                cx.notify();
            }
            return;
        }
        let candidate = gesture.moved(x, y);
        if candidate != gesture {
            // Keep the last size the rules accept, so the handle sticks at the limit.
            let mut probe = self.draft().clone();
            let accepted = match candidate {
                Gesture::Tile {
                    row,
                    index,
                    preview,
                    ..
                } => probe.resize_tile(row, index, preview.0, preview.1).is_ok(),
                Gesture::Height { row, preview, .. } => probe.set_row_height(row, preview).is_ok(),
                Gesture::Move { .. } | Gesture::Item { .. } | Gesture::Sidebar { .. } => false,
            };
            if accepted {
                self.gesture = Some(candidate);
                self.refresh_motion();
            }
        }
        cx.notify();
    }

    /// Commit the drag as one edit: one undo step and one save.
    pub(super) fn finish_gesture(&mut self, cx: &mut Context<Self>) {
        let held = self.held_rect(Instant::now());
        let Some(gesture) = self.gesture.take() else {
            return;
        };
        self.landing = None;
        match gesture {
            Gesture::Tile {
                row,
                index,
                base,
                preview,
                ..
            } if base != preview => {
                let _ = self.edit(cx, |layout| {
                    layout.resize_tile(row, index, preview.0, preview.1)
                });
            }
            Gesture::Height {
                row, base, preview, ..
            } if base != preview => {
                let _ = self.edit(cx, |layout| layout.set_row_height(row, preview));
            }
            Gesture::Move {
                from_row,
                index,
                target,
                lifted_at,
                ..
            } => {
                let mut settle = (from_row, index);
                if let (true, Some((row, col, line))) = (lifted_at.is_some(), target) {
                    if self
                        .edit(cx, |layout| {
                            layout.move_tile(from_row, index, row, (col, line))
                        })
                        .is_ok()
                    {
                        let last = self
                            .draft()
                            .rows
                            .iter()
                            .find(|candidate| candidate.id == row)
                            .map_or(0, |candidate| candidate.tiles.len().saturating_sub(1));
                        self.model.select(Selection::Tile(row, last));
                        settle = (row, last);
                    }
                } else if lifted_at.is_none() {
                    self.select(Selection::Tile(from_row, index), cx);
                }
                self.refresh_motion();
                self.settle_tile(settle, held);
            }
            Gesture::Item {
                target, lifted_at, ..
            } => {
                let content = self.dragged_item.take();
                match (lifted_at.is_some(), target, content) {
                    (true, Some((row, col, line)), Some(content)) => {
                        if self
                            .edit(cx, |layout| layout.drop_tile(row, (col, line), content))
                            .is_ok()
                        {
                            let last = self
                                .draft()
                                .rows
                                .iter()
                                .find(|candidate| candidate.id == row)
                                .map_or(0, |candidate| candidate.tiles.len().saturating_sub(1));
                            self.model.select(Selection::Tile(row, last));
                            self.settle_tile((row, last), held);
                        }
                    }
                    (false, _, Some(content)) => {
                        // A click without travel places the item in the target list.
                        if let Some(list) = self.target_list() {
                            let _ = self.edit(cx, |layout| layout.place_first_free(list, content));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Drop the drag in progress, changing nothing.
    pub(super) fn cancel_gesture(&mut self, cx: &mut Context<Self>) {
        let held = self.held_rect(Instant::now());
        let gesture = self.gesture.take();
        self.dragged_item = None;
        self.refresh_motion();
        if let Some(Gesture::Move {
            from_row, index, ..
        }) = gesture
        {
            self.settle_tile((from_row, index), held);
        }
        cx.notify();
    }

    /// The draft with the drag in progress applied, for drawing. A preview the
    /// rules reject shows the draft as it is.
    pub(super) fn preview_layout(&self) -> SwitcherLayout {
        let mut layout = self.base_layout();
        match self.gesture {
            Some(Gesture::Tile {
                row,
                index,
                preview,
                ..
            }) => {
                let _ = layout.resize_tile(row, index, preview.0, preview.1);
            }
            Some(Gesture::Height { row, preview, .. }) => {
                let _ = layout.set_row_height(row, preview);
            }
            Some(Gesture::Move {
                from_row,
                index,
                target: Some((row, col, line)),
                ..
            }) => {
                let _ = layout.move_tile(from_row, index, row, (col, line));
            }
            Some(Gesture::Item {
                target: Some((row, col, line)),
                ..
            }) => {
                if let Some(content) = self.dragged_item.clone() {
                    let _ = layout.drop_tile(row, (col, line), content);
                }
            }
            Some(Gesture::Move { .. } | Gesture::Item { .. } | Gesture::Sidebar { .. }) | None => {}
        }
        layout
    }

    /// The draft at the appearance's density, without the drag in progress.
    fn base_layout(&self) -> SwitcherLayout {
        let mut layout = self.draft().clone();
        layout.density = self.appearance().density;
        layout
    }

    /// Where the held tile sits in `layout`, the shown layout: its landing place,
    /// or its own place while it has none.
    pub(super) fn held_tile(&self, layout: &SwitcherLayout) -> Option<(u16, usize)> {
        match self.gesture? {
            Gesture::Move {
                from_row,
                index,
                target,
                lifted_at: Some(_),
                ..
            } => match target {
                // A placed tile is always the last of its row.
                Some((row, ..)) => last_tile(layout, row),
                None => Some((from_row, index)),
            },
            Gesture::Item {
                target: Some((row, ..)),
                lifted_at: Some(_),
                ..
            } => last_tile(layout, row),
            _ => None,
        }
    }

    /// The held tile's rectangle `[x, y, w, h]`, in layout px from the stage's
    /// corner: under the pointer, pulled toward the cell it would land on.
    pub(super) fn held_rect(&self, now: Instant) -> Option<[f32; 4]> {
        let scale = self.stage_scale.get();
        if scale <= 0.0 {
            return None;
        }
        let (left, top) = self.stage_origin.get();
        let at = |p: (f32, f32)| ((p.0 - left) / scale, (p.1 - top) / scale);
        let (size, corner, home, lifted_at) = match self.gesture? {
            Gesture::Move {
                size,
                origin,
                start,
                pointer,
                lifted_at: Some(lifted_at),
                ..
            } => {
                let ((frame_x, frame_y), frame_scale) = self.drag_frame;
                let grab = (
                    (start.0 - frame_x) / frame_scale - origin.0,
                    (start.1 - frame_y) / frame_scale - origin.1,
                );
                let pointer = at(pointer);
                let corner = (pointer.0 - grab.0, pointer.1 - grab.1);
                (size, corner, Some(origin), lifted_at)
            }
            Gesture::Item {
                pointer,
                lifted_at: Some(lifted_at),
                ..
            } => {
                let size = self.dragged_item.as_ref()?.default_span();
                let (w, h) = span_px(self.draft(), size);
                let pointer = at(pointer);
                let corner = (pointer.0 - w / 2.0, pointer.1 - h / 2.0);
                (size, corner, None, lifted_at)
            }
            _ => return None,
        };
        let (w, h) = span_px(self.draft(), size);
        let step = logical_px(self.draft().cell.px() + self.draft().cell.gap());
        let (mut x, mut y) = corner;
        if let Some(landing) = &self.landing {
            let (dx, dy) = (logical_px(landing.to.x) - x, logical_px(landing.to.y) - y);
            let pull = magnet_pull(dx.hypot(dy) / step);
            x += dx * pull;
            y += dy * pull;
        }
        // Ease out of the resting place, so the press slop is not a jump.
        let progress = (now.duration_since(lifted_at).as_secs_f32() / LIFT.as_secs_f32()).min(1.0);
        let eased = 1.0 - (1.0 - progress).powi(3);
        if let Some(home) = home {
            x = home.0 + (x - home.0) * eased;
            y = home.1 + (y - home.1) * eased;
        }
        let grow = LIFT_GROW * eased;
        Some([
            x - w * grow / 2.0,
            y - h * grow / 2.0,
            w * (1.0 + grow),
            h * (1.0 + grow),
        ])
    }

    /// Let a released tile spring from where it was `held` into its place.
    fn settle_tile(&mut self, (row_id, index): (u16, usize), held: Option<[f32; 4]>) {
        let Some(held) = held else {
            return;
        };
        let key = self
            .draft()
            .rows
            .iter()
            .find(|row| row.id == row_id)
            .map(|row| (row_id, tile_key(row, index)));
        if let Some(key) = key
            && let Some(to) = self.targets.get(&key).copied()
        {
            self.motion.insert(
                key,
                Motion {
                    from: held,
                    velocity: [0.0; 4],
                    to,
                    start: Instant::now(),
                },
            );
        }
    }

    /// The list a new app goes into: the selected list, else the first enabled one.
    pub(super) fn target_list(&self) -> Option<u16> {
        let selected = match self.model.selection() {
            Selection::Row(id) | Selection::Tile(id, _) => Some(id),
            Selection::None => None,
        };
        let is_list = |id: u16| {
            self.draft()
                .rows
                .iter()
                .any(|row| row.id == id && row.kind == RowKind::List)
        };
        selected.filter(|&id| is_list(id)).or_else(|| {
            self.draft()
                .rows
                .iter()
                .find(|row| row.kind == RowKind::List)
                .map(|row| row.id)
        })
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        let command = mods.platform || mods.control;
        match event.keystroke.key.as_str() {
            "z" if command && mods.shift => self.step_history(HistoryStep::Redo, cx),
            "z" if command => self.step_history(HistoryStep::Undo, cx),
            "p" if command => {
                let next = match self.stage_mode {
                    StageMode::Edit => StageMode::Preview,
                    StageMode::Preview => StageMode::Edit,
                };
                self.set_stage_mode(next, cx);
            }
            "d" if command => {
                if let Selection::Tile(row, index) = self.model.selection() {
                    self.duplicate_tile(row, index, cx);
                }
            }
            "escape" => {
                if self.stage_mode == StageMode::Preview {
                    self.set_stage_mode(StageMode::Edit, cx);
                } else if self.gesture.is_some() {
                    self.cancel_gesture(cx);
                } else {
                    self.select(Selection::None, cx);
                }
            }
            "backspace" | "delete" if self.focus.is_focused(window) => {
                if let Selection::Tile(row, index) = self.model.selection()
                    && self
                        .edit(cx, |layout| layout.remove_tile(row, index))
                        .is_ok()
                {
                    self.model.select(Selection::None);
                } else if let Selection::Row(id) = self.model.selection() {
                    self.delete_row(id, cx);
                }
            }
            "left" if self.focus.is_focused(window) && !command => {
                self.nudge_selected_tile(-1, 0, mods.shift, cx);
            }
            "right" if self.focus.is_focused(window) && !command => {
                self.nudge_selected_tile(1, 0, mods.shift, cx);
            }
            "up" if self.focus.is_focused(window) && !command => {
                self.nudge_selected_tile(0, -1, mods.shift, cx);
            }
            "down" if self.focus.is_focused(window) && !command => {
                self.nudge_selected_tile(0, 1, mods.shift, cx);
            }
            _ => {}
        }
    }

    /// Refresh every cached input placeholder after a live language switch.
    fn localize_placeholders(&self, window: &mut Window, cx: &mut App) {
        localize_placeholder(
            &self.app_search,
            tr!("switcher_designer.search_apps"),
            window,
            cx,
        );
        localize_placeholder(
            &self.when_search,
            tr!("switcher_designer.search_apps"),
            window,
            cx,
        );
        localize_placeholder(
            &self.command_input,
            tr!("switcher_designer.command_placeholder"),
            window,
            cx,
        );
        localize_placeholder(
            &self.label_input,
            tr!("switcher_designer.label_placeholder"),
            window,
            cx,
        );
        localize_placeholder(
            &self.row_name_input,
            tr!("switcher_designer.rename_row_placeholder"),
            window,
            cx,
        );
        localize_placeholder(
            &self.custom_hex_input,
            tr!("switcher_designer.custom_hex_placeholder"),
            window,
            cx,
        );
        self.recipes.localize_placeholders(window, cx);
        self.script.localize_placeholders(window, cx);
    }
}

/// A drag on the stage or splitter. The draft is not touched until the drag is released.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Gesture {
    /// Dragging a tile's bottom-right handle to a new size in cells.
    Tile {
        row: u16,
        index: usize,
        base: (u8, u8),
        preview: (u8, u8),
        max: (u8, u8),
        start: (f32, f32),
        px_per_cell: f32,
    },
    /// Moving a tile by dragging it. A press that does not travel selects it.
    Move {
        from_row: u16,
        index: usize,
        size: (u8, u8),
        /// The tile's top-left corner, in layout px, before the drag.
        origin: (f32, f32),
        /// The pointer, in window px, where the press began.
        start: (f32, f32),
        /// The pointer now, in window px; the tile follows it.
        pointer: (f32, f32),
        /// Where the tile would land: row, column, line.
        target: Option<(u16, u8, u8)>,
        /// When the press became a drag.
        lifted_at: Option<Instant>,
    },
    /// Dragging an app or action from the sidebar onto the stage.
    Item {
        /// The pointer, in window px, where the press began.
        start: (f32, f32),
        /// When the press became a drag.
        lifted_at: Option<Instant>,
        /// Where the item would land: row, column, line.
        target: Option<(u16, u8, u8)>,
        /// The pointer now, in window px; the grabbed item follows it.
        pointer: (f32, f32),
    },
    /// Dragging a row's bottom edge to a new height in cells.
    Height {
        row: u16,
        base: u8,
        preview: u8,
        min: u8,
        start_y: f32,
        px_per_cell: f32,
    },
    /// Dragging the right sidebar's left edge to resize it.
    Sidebar { start_x: f32, start_w: f32 },
}

impl Gesture {
    /// Whether a tile or item is off its place and following the pointer.
    pub(super) fn is_lifted(&self) -> bool {
        matches!(
            self,
            Self::Move {
                lifted_at: Some(_),
                ..
            } | Self::Item {
                lifted_at: Some(_),
                ..
            }
        )
    }

    /// The cell a dragged tile or item would land on.
    fn target(&self) -> Option<(u16, u8, u8)> {
        match self {
            Self::Move { target, .. } | Self::Item { target, .. } => *target,
            Self::Tile { .. } | Self::Height { .. } | Self::Sidebar { .. } => None,
        }
    }

    /// The gesture after the pointer moved to `(x, y)`.
    fn moved(self, x: f32, y: f32) -> Self {
        match self {
            Self::Tile {
                row,
                index,
                base,
                max,
                start,
                px_per_cell,
                ..
            } => {
                let dx = (x - start.0) / px_per_cell;
                let dy = (y - start.1) / px_per_cell;
                Self::Tile {
                    row,
                    index,
                    base,
                    max,
                    start,
                    px_per_cell,
                    preview: (
                        clamp_cells(f32::from(base.0) + dx, 1, max.0),
                        clamp_cells(f32::from(base.1) + dy, 1, max.1),
                    ),
                }
            }
            Self::Move { .. } | Self::Item { .. } | Self::Sidebar { .. } => self,
            Self::Height {
                row,
                base,
                min,
                start_y,
                px_per_cell,
                ..
            } => {
                let dy = (y - start_y) / px_per_cell;
                Self::Height {
                    row,
                    base,
                    min,
                    start_y,
                    px_per_cell,
                    preview: clamp_cells(f32::from(base) + dy, min, MAX_ROW_HEIGHT),
                }
            }
        }
    }
}

/// `value` rounded to a whole number of cells and kept inside `min..=max`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped into the u8 range before the cast"
)]
fn clamp_cells(value: f32, min: u8, max: u8) -> u8 {
    let max = max.max(min);
    value.round().clamp(f32::from(min), f32::from(max)) as u8
}

/// How long a refused edit's notice stays under the stage.
const NOTICE_FOR: Duration = Duration::from_secs(5);

/// How long a tile's spring is followed; by then it has visibly settled.
pub(super) const MOTION: Duration = Duration::from_millis(400);
/// The spring's stiffness: higher settles faster. It is critically damped, so a
/// tile never overshoots its cell.
const SPRING: f32 = 22.0;
/// How long a grabbed tile takes to lift off.
const LIFT: Duration = Duration::from_millis(140);
/// How much larger a lifted tile is drawn.
const LIFT_GROW: f32 = 0.06;
/// How far past its own cell, in cells, a target holds before letting go.
const CELL_HOLD: f32 = 0.6;
/// The share of the distance to its cell a held tile is pulled when right by it.
const MAGNET: f32 = 0.55;

/// How strongly a held tile is pulled toward a cell `distance` cells away. It
/// reaches zero before the target can change, so switching cells never jumps.
fn magnet_pull(distance: f32) -> f32 {
    let t = (distance / (1.0 - CELL_HOLD)).min(1.0);
    MAGNET * (1.0 - t * t).powi(2)
}

/// `value` as a cell in `0..=max`, staying on `held` until [`CELL_HOLD`] away.
fn sticky_cell(value: f32, held: Option<u8>, max: u8) -> u8 {
    match held {
        Some(held) if (value - f32::from(held)).abs() <= CELL_HOLD => held,
        _ => clamp_cells(value, 0, max),
    }
}

/// The size in layout px of a tile spanning `size` cells.
fn span_px(layout: &SwitcherLayout, size: (u8, u8)) -> (f32, f32) {
    let (cell, gap) = (logical_px(layout.cell.px()), logical_px(layout.cell.gap()));
    let span = |count: u8| f32::from(count) * cell + f32::from(count.saturating_sub(1)) * gap;
    (span(size.0), span(size.1))
}

/// The last tile of a row, where a moved or dropped tile always ends up.
fn last_tile(layout: &SwitcherLayout, row_id: u16) -> Option<(u16, usize)> {
    let row = layout.rows.iter().find(|row| row.id == row_id)?;
    Some((row_id, row.tiles.len().checked_sub(1)?))
}

/// One tile springing from where it was drawn to where it is going.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Motion {
    /// `[x, y, w, h]` at `start`.
    from: [f32; 4],
    /// Speed at `start`, in px per second, carried over from the previous slide.
    velocity: [f32; 4],
    to: Rect,
    start: Instant,
}

impl SwitcherDesignerView {
    /// Where every tile of the shown layout is going, keyed by what each tile holds
    /// rather than its position, so a tile that moves keeps its own animation.
    fn tile_targets(&self) -> BTreeMap<(u16, String), Rect> {
        let layout = self.preview_layout();
        let geometry = self.page_geometry(&layout, RowFilter::All);
        let mut targets = BTreeMap::new();
        for (row, rows) in layout.rows.iter().zip(geometry.rows.iter()) {
            for (index, rect) in rows.tiles.iter().enumerate() {
                targets.insert((row.id, tile_key(row, index)), *rect);
            }
        }
        targets
    }

    /// Take the shown layout's tile places as they are, without sliding anything:
    /// another page is on the stage, so its tiles did not come from anywhere.
    pub(super) fn reset_motion(&mut self) {
        self.motion.clear();
        self.targets = self.tile_targets();
    }

    /// Start a slide for every tile whose target changed since it was last drawn.
    /// Called only when the shown layout changes, never while drawing.
    pub(super) fn refresh_motion(&mut self) {
        let now = Instant::now();
        let next = self.tile_targets();
        for (key, to) in &next {
            if let Some(previous) = self.targets.get(key).copied()
                && previous != *to
            {
                let motion = match self.motion.get(key) {
                    Some(motion) => motion.retarget(*to, now),
                    None => Motion::between(previous, *to, now),
                };
                self.motion.insert(key.clone(), motion);
            }
        }
        self.motion
            .retain(|_, motion| now.duration_since(motion.start) < MOTION);
        self.targets = next;
        self.refresh_landing(now);
    }

    /// Slide the landing outline to the held tile's place in the shown layout.
    fn refresh_landing(&mut self, now: Instant) {
        let layout = self.preview_layout();
        let to = self
            .gesture
            .filter(|gesture| gesture.target().is_some())
            .and_then(|_| self.held_tile(&layout))
            .and_then(|(row_id, index)| {
                let row = layout.rows.iter().find(|row| row.id == row_id)?;
                self.targets.get(&(row_id, tile_key(row, index))).copied()
            });
        self.landing = to.map(|to| match &self.landing {
            Some(landing) => landing.retarget(to, now),
            None => Motion::between(to, to, now),
        });
    }

    /// The landing outline's rectangle right now.
    pub(super) fn landing_rect(&self, now: Instant) -> Option<Rect> {
        self.landing.as_ref().map(|landing| landing.at(now))
    }

    /// Where a tile is drawn right now: partway along its slide, or its target.
    fn rect_now(&self, key: &(u16, String), now: Instant) -> Option<Rect> {
        match self.motion.get(key) {
            Some(motion) => Some(motion.at(now)),
            None => self.targets.get(key).copied(),
        }
    }

    /// Where each tile is drawn now, keyed by the tile's content.
    pub(super) fn drawn_rects(&self, now: Instant) -> BTreeMap<(u16, String), Rect> {
        self.targets
            .keys()
            .filter_map(|key| self.rect_now(key, now).map(|rect| (key.clone(), rect)))
            .collect()
    }

    /// Whether any tile is still sliding, so the stage must be redrawn.
    pub(super) fn is_animating(&self, now: Instant) -> bool {
        let lifting = self.gesture.is_some_and(|gesture| match gesture {
            Gesture::Move { lifted_at, .. } | Gesture::Item { lifted_at, .. } => {
                lifted_at.is_some_and(|at| now.duration_since(at) < LIFT)
            }
            _ => false,
        });
        lifting
            || self
                .motion
                .values()
                .chain(&self.landing)
                .any(|motion| now.duration_since(motion.start) < MOTION)
    }
}

/// Identifies a tile across layout changes: its row, its content, and which copy
/// of that content it is. Positions in the row's list change when tiles move, so
/// they cannot identify a tile. Automatic-row slots have no content of their own,
/// so they are keyed by position.
pub(super) fn tile_key(row: &Row, index: usize) -> String {
    match row.tiles.get(index) {
        Some(tile) => {
            let copy = row.tiles[..index]
                .iter()
                .filter(|earlier| earlier.content == tile.content)
                .count();
            format!("own:{:?}:{copy}", tile.content)
        }
        None => format!("fill:{index}"),
    }
}

impl Motion {
    /// A slide starting at rest.
    fn between(from: Rect, to: Rect, start: Instant) -> Self {
        Self {
            from: edges(from),
            velocity: [0.0; 4],
            to,
            start,
        }
    }

    /// The slide turned toward `to`, keeping its place and speed.
    fn retarget(&self, to: Rect, now: Instant) -> Self {
        let (from, velocity) = self.state(now);
        Self {
            from,
            velocity,
            to,
            start: now,
        }
    }

    /// Place and speed partway through the slide: a critically damped spring.
    fn state(&self, now: Instant) -> ([f32; 4], [f32; 4]) {
        let to = edges(self.to);
        let elapsed = now.duration_since(self.start);
        if elapsed >= MOTION {
            return (to, [0.0; 4]);
        }
        let t = elapsed.as_secs_f32();
        let decay = (-SPRING * t).exp();
        let mut place = to;
        let mut speed = [0.0; 4];
        for axis in 0..4 {
            let offset = self.from[axis] - to[axis];
            let drift = self.velocity[axis] + SPRING * offset;
            place[axis] += (offset + drift * t) * decay;
            speed[axis] = (self.velocity[axis] - SPRING * drift * t) * decay;
        }
        (place, speed)
    }

    /// The rectangle partway through the slide, on whole layout px.
    fn at(&self, now: Instant) -> Rect {
        let [x, y, w, h] = self.state(now).0.map(whole_px);
        Rect { x, y, w, h }
    }
}

/// A rectangle as `[x, y, w, h]`.
fn edges(rect: Rect) -> [f32; 4] {
    [rect.x, rect.y, rect.w, rect.h].map(logical_px)
}

/// `value` rounded to a whole, non-negative px.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to zero, and a stage is far smaller than u32"
)]
fn whole_px(value: f32) -> u32 {
    value.round().max(0.0) as u32
}

impl AuxWindow for SwitcherDesignerView {
    fn set_appearance_obs(&mut self, sub: Subscription) {
        self.appearance_obs = Some(sub);
    }
}

impl Focusable for SwitcherDesignerView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SwitcherDesignerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        theme::apply_ui_scale(window, cx);
        let pal = theme::palette(cx);
        self.opacity_slider
            .sync(self.appearance().opacity, window, cx);
        let page_scroll = self.draft().page_scroll;
        self.page_scroll_slider
            .sync(page_scroll.clamped_threshold_px(), window, cx);
        self.try_page_scroll.set_settings(page_scroll);
        let now_ms = u64::try_from(self.try_epoch.elapsed().as_millis()).unwrap_or(u64::MAX);
        if let Some(reset) = self.try_page_scroll.tick_idle(now_ms) {
            self.try_pull_frac = reset.visual_offset_frac;
            self.try_bounce_px = reset.edge_bounce_px;
        }
        self.sync_label_input(window, cx);
        self.sync_row_name_input(window, cx);
        self.sync_custom_hex_input(window, cx);
        self.localize_placeholders(window, cx);
        let resizing_sidebar = matches!(self.gesture, Some(Gesture::Sidebar { .. }));
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(pal.text_primary)
            .track_focus(&self.focus)
            .when(resizing_sidebar, gpui::Styled::cursor_col_resize)
            .relative()
            .child(drag_tracker(self, cx))
            .on_key_down(cx.listener(Self::on_key))
            .when(windows::needs_client_titlebar(window), |root| {
                root.child(windows::aux_title_bar(window_title(), cx))
            })
            .child(toolbar::toolbar(self, window, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(stage::stage(self, window, cx))
                    .child(sidebar::sidebar(self, cx)),
            )
            .children(stage::floating_tile(self, Instant::now()))
            .children(gpui_component::Root::render_sheet_layer(window, cx))
            .children(gpui_component::Root::render_dialog_layer(window, cx))
            .children(gpui_component::Root::render_notification_layer(window, cx))
    }
}

/// Follows a drag anywhere in the window, over tiles that block the mouse too.
fn drag_tracker(
    view: &SwitcherDesignerView,
    cx: &Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let lifted = view.gesture.is_some_and(|gesture| gesture.is_lifted());
    let weak = cx.entity().downgrade();
    gpui::canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            if lifted {
                window.set_window_cursor_style(CursorStyle::ClosedHand);
            }
            let moved = weak.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let _ = moved.update(cx, |this, cx| {
                    if this.gesture.is_none() {
                        return;
                    }
                    // The button was released outside the window: the drag is over.
                    if event.pressed_button != Some(MouseButton::Left) {
                        this.cancel_gesture(cx);
                        return;
                    }
                    this.drag_to(f32::from(event.position.x), f32::from(event.position.y), cx);
                });
            });
            let released = weak.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    let _ = released.update(cx, SwitcherDesignerView::finish_gesture);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// What the native picker is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PathChoice {
    /// An application bundle.
    App,
    /// A folder, opened by a shortcut.
    Folder,
    /// A file, opened by a shortcut.
    File,
}

/// The bundle identifier of the app at `path`, read from its `Info.plist`.
#[cfg(target_os = "macos")]
fn bundle_id_for(path: &Path) -> Option<String> {
    let output = std::process::Command::new("/usr/bin/defaults")
        .arg("read")
        .arg(path.join("Contents/Info"))
        .arg("CFBundleIdentifier")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let id = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (!id.is_empty()).then_some(id)
}

/// Other platforms identify apps by their own paths, so no bundle id is read.
#[cfg(not(target_os = "macos"))]
fn bundle_id_for(_path: &Path) -> Option<String> {
    None
}

/// The tile for a picked application: its bundle id when it has one, otherwise a
/// shortcut that opens the bundle. Anything that is not an `.app` is refused.
fn picked_app_content(path: &Path, id: Option<String>) -> Option<TileContent> {
    if path.extension()?.to_str()? != "app" {
        return None;
    }
    match id {
        Some(id) => Some(TileContent::App(id)),
        None => shortcut_content(path),
    }
}

/// A shortcut tile that opens a folder, file or application at `path`.
fn shortcut_content(path: &Path) -> Option<TileContent> {
    let name = path.file_name()?.to_str()?.to_owned();
    let target = ApplicationTarget::new(path.to_str()?, name.clone()).ok()?;
    let ring = RingAction::new(Action::OpenApplication(target)).ok()?;
    Some(TileContent::Action(
        ActionRingEntry::new(ring).with_label(name),
    ))
}

/// Longest label a command tile shows, in characters.
const COMMAND_LABEL_CHARS: usize = 24;

/// A shell tile for `text`, or `None` when the text is blank.
fn command_content(text: &str) -> Option<TileContent> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let label: String = text.chars().take(COMMAND_LABEL_CHARS).collect();
    let ring = RingAction::new(Action::RunShellCommand(text.to_owned())).ok()?;
    Some(TileContent::Action(
        ActionRingEntry::new(ring).with_label(label),
    ))
}

pub(super) fn custom_shortcut_content(text: &str) -> Option<TileContent> {
    let combo: openlogi_core::binding::KeyCombo = text.trim().parse().ok()?;
    let label = combo.rendered_label();
    let ring = RingAction::new(Action::CustomShortcut(combo)).ok()?;
    Some(TileContent::Action(
        ActionRingEntry::new(ring).with_label(label),
    ))
}
