//! The app switcher designer: a window that edits the overlay the DPI button
//! opens. The centre is the real overlay, drawn by the same code the overlay
//! process uses; the sidebar holds the apps and the inspector for the selection.
//!
//! Every edit goes through [`DesignerModel::apply`], which runs the core's
//! transactional edit operations, and each successful edit is saved at once
//! through [`AppState::commit_switcher_pages`], so the real overlay follows.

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

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent, ParentElement as _, PathPromptOptions,
    Render, SharedString, Size, Styled as _, Subscription, Task, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{ActiveTheme as _, v_flex};
use openlogi_core::binding::{Action, ActionRingEntry, ApplicationTarget, RingAction};
use openlogi_core::switcher_layout::{
    LayoutError, MAX_ROW_HEIGHT, Rect, Row, RowFilter, RowKind, SwitcherLayout, SwitcherSources,
    TileContent, ViewRow, Widget, logical_px, page_display_name, validate_pages,
};

use crate::state::{AppState, StateEvent};
use crate::ui::theme;
use crate::windows::{self, AuxWindow};
use model::{DesignerModel, Selection};

/// Open the designer, or focus it when it is already open.
pub fn open(cx: &mut App) {
    windows::open_or_focus(
        |reg| &mut reg.switcher_designer,
        window_title(),
        // The window's floor: the toolbar, stage and sidebar are laid out to fit it.
        Size::new(px(1000.), px(640.)),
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
        RowKind::List => return SharedString::from(row.name.clone()),
    };
    SharedString::from(tr!(key).to_string())
}

/// The text of a page tab in the app's language: the first page has no name of
/// its own and shows "Main".
pub(crate) fn page_title(index: usize, name: &str) -> SharedString {
    SharedString::from(page_display_name(
        index,
        name,
        &tr!("app_switcher.page_main").to_string(),
        model::default_page_name,
    ))
}

/// The title of a widget tile in the app's language; a script widget shows its own.
pub(crate) fn widget_title(widget: &Widget) -> SharedString {
    match openlogi_ui::switcher_card::widget_title_key(widget) {
        Some(key) => SharedString::from(tr!(key).to_string()),
        None => match widget {
            Widget::Script(script) => SharedString::from(script.title.clone()),
            _ => SharedString::default(),
        },
    }
}

/// The muted line of an unavailable widget tile, in the designer's language.
pub(crate) fn widget_note(widget: &Widget) -> SharedString {
    match widget {
        Widget::NowPlaying => SharedString::from(tr!("app_switcher.nothing_playing").to_string()),
        _ => SharedString::from(tr!("app_switcher.unavailable").to_string()),
    }
}

/// The sidebar's starting width, in px.
pub(super) const SIDEBAR_DEFAULT_W: f32 = 320.0;
/// The narrowest and widest the sidebar can be dragged to, in px.
pub(super) const SIDEBAR_MIN_W: f32 = 280.0;
pub(super) const SIDEBAR_MAX_W: f32 = 420.0;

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

/// The designer window's root view.
pub struct SwitcherDesignerView {
    pub(super) model: DesignerModel,
    /// What the overlay's views are filled from. The sample stands in while the
    /// agent is not reachable.
    pub(super) sources: SwitcherSources,
    /// Whether `sources` came from the agent.
    pub(super) live: bool,
    /// The installed apps, from the system's app catalogue.
    pub(super) installed: Vec<crate::windows::settings::pinned_apps::Installed>,
    pub(super) tab: SidebarTab,
    /// The sidebar's width, in px, between `SIDEBAR_MIN_W` and `SIDEBAR_MAX_W`.
    pub(super) sidebar_w: f32,
    /// The pointer's x and the sidebar's width when its left edge is being dragged.
    pub(super) sidebar_resize: Option<(f32, f32)>,
    /// The drag in progress on the stage, if any.
    pub(super) gesture: Option<Gesture>,
    /// The content of an item being dragged in from the sidebar.
    pub(super) dragged_item: Option<TileContent>,
    /// The name of the item being dragged, shown while it follows the pointer.
    pub(super) dragged_name: String,
    /// Search for the Apps tab.
    pub(super) app_search: Entity<InputState>,
    _app_search_sub: Subscription,
    /// The custom command box in the Actions tab.
    pub(super) command_input: Entity<InputState>,
    /// The Recipes inputs and the Apple Shortcut list.
    recipes: recipes::Recipes,
    script: script_form::ScriptForm,
    /// The inspector's label box for an action tile.
    pub(super) label_input: Entity<InputState>,
    /// The tile and label the label box was last filled from.
    label_sync: Option<(u16, usize, Option<String>)>,
    _label_sub: Subscription,
    /// The native picker in progress, if any.
    picking: Option<Task<()>>,
    /// Where the stage's top-left corner is, in window px, and its scale. The stage sets both while drawing.
    pub(super) stage_origin: Rc<Cell<(f32, f32)>>,
    pub(super) stage_scale: Rc<Cell<f32>>,
    /// Tiles mid-move, keyed by `(row id, index in the row's tiles)`.
    pub(super) motion: BTreeMap<(u16, String), Motion>,
    /// Where each tile was last drawn, to tell when it has moved.
    targets: BTreeMap<(u16, String), Rect>,
    focus: FocusHandle,
    appearance_obs: Option<Subscription>,
    _state_obs: Subscription,
    /// Drops a drag in progress when the window loses focus, so a release
    /// elsewhere cannot leave a move armed.
    _activation_obs: Subscription,
    _poll: Task<()>,
    /// Why the last edit was refused, or what a big edit did and how to take it
    /// back. Shown under the stage until it times out or the next edit succeeds.
    pub(super) notice: Option<Notice>,
    /// Clears `notice`; replacing it cancels the previous timer.
    notice_timer: Option<Task<()>>,
}

impl SwitcherDesignerView {
    /// The designer, starting from the layout the switcher uses now.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let app_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.search_apps"))
        });
        let app_search_sub = cx.subscribe(&app_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let command_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.command_placeholder"))
        });
        let recipes = recipes::Recipes::new(window, cx);
        let script = script_form::ScriptForm::new(window, cx);
        let label_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("switcher_designer.label_placeholder"))
        });
        let label_sub = cx.subscribe(&label_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_label(cx);
            }
        });
        let (layout, extra, stored_first) = AppState::try_read(cx).map_or_else(
            || (SwitcherLayout::default(), Vec::new(), None),
            |state| {
                let settings = state.app_settings();
                (
                    SwitcherLayout::resolve(
                        &settings.app_switcher_layout,
                        &settings.pinned_apps,
                        &settings.app_switcher_rules,
                    ),
                    settings.app_switcher_pages.clone(),
                    Some(settings.app_switcher_layout.clone()),
                )
            },
        );
        let sender = AppState::try_read(cx).map(AppState::ipc_sender);
        let state_obs = AppState::repaint_on(cx, |event| {
            matches!(
                event,
                StateEvent::SettingsChanged | StateEvent::AgentChanged
            )
        });
        let poll = sources::spawn_poll(cx, sender);
        let appearance = AppState::try_read(cx).map_or_else(Default::default, |state| {
            state.app_settings().app_switcher_appearance.clone()
        });
        let model = DesignerModel::with_pages(layout, extra.clone()).with_appearance(appearance);
        // A page saved with the raw "Page {number}" template is repaired on load;
        // the repaired pages are stored once, behind the first layout as it was.
        let (_, repaired) = model.stored();
        if let Some(first) = stored_first.filter(|_| repaired != extra) {
            cx.defer(move |cx| {
                AppState::apply(cx, move |state| {
                    state.commit_switcher_pages(first, repaired)
                });
            });
        }
        Self {
            model,
            sources: sources::with_sample_readings(SwitcherSources::sample()),
            live: false,
            installed: Vec::new(),
            tab: SidebarTab::Apps,
            sidebar_w: SIDEBAR_DEFAULT_W,
            sidebar_resize: None,
            gesture: None,
            dragged_item: None,
            dragged_name: String::new(),
            app_search,
            _app_search_sub: app_search_sub,
            command_input,
            recipes,
            script,
            label_input,
            label_sync: None,
            _label_sub: label_sub,
            picking: None,
            stage_origin: Rc::new(Cell::new((0.0, 0.0))),
            stage_scale: Rc::new(Cell::new(1.0)),
            motion: BTreeMap::new(),
            targets: BTreeMap::new(),
            focus: cx.focus_handle(),
            appearance_obs: None,
            _state_obs: state_obs,
            _activation_obs: cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.cancel_gesture(cx);
                }
            }),
            _poll: poll,
            notice: None,
            notice_timer: None,
        }
    }

    /// Replace the sources with the agent's answer, or the sample when there is none.
    pub(super) fn receive_sources(&mut self, fetched: Option<SwitcherSources>) {
        if let Some(sources) = fetched {
            self.sources = sources::with_sample_readings(sources);
            self.live = true;
        } else {
            self.sources = sources::with_sample_readings(SwitcherSources::sample());
            self.live = false;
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

    /// Ask the agent to open the overlay on the page being edited.
pub(super) fn preview_overlay(&self, cx: &App) {
    if let Some(sender) = AppState::try_read(cx).map(AppState::ipc_sender) {
        let page = u32::try_from(self.model.current_page()).unwrap_or(u32::MAX);
        let _ = sender.send(crate::services::ipc::SwitcherPreview { page }.into());
    }
}

/// Give every tile of row `row_id` the colour and style of the selected
    /// tile in that row. With no tile of the row selected, nothing changes.
    pub(super) fn colour_row_from_selection(&mut self, row_id: u16, cx: &mut Context<Self>) {
        let Selection::Tile(selected_row, index) = self.model.selection() else {
            return;
        };
        if selected_row != row_id {
            return;
        }
        let Some(look) = self
            .draft()
            .rows
            .iter()
            .find(|row| row.id == row_id)
            .and_then(|row| row.tiles.get(index))
            .map(|tile| tile.look)
        else {
            return;
        };
        let _ = self.edit(cx, |layout| {
            let count = layout
                .rows
                .iter()
                .find(|row| row.id == row_id)
                .map_or(0, |row| row.tiles.len());
            for index in 0..count {
                layout.set_tile_look(row_id, index, look)?;
            }
            Ok(())
        });
    }

    pub(super) fn draft(&self) -> &SwitcherLayout {
        self.model.draft()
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

    /// Apply an edit that replaces a lot at once (reset, a template). When it
    /// changes the draft, the notice reports `text` and offers Undo.
    pub(super) fn edit_with_undo_notice(
        &mut self,
        cx: &mut Context<Self>,
        text: SharedString,
        edit: impl FnOnce(&mut SwitcherLayout) -> Result<(), LayoutError>,
    ) {
        let before = self.model.draft().clone();
        if self.edit(cx, edit).is_ok() && *self.model.draft() != before {
            self.post_notice(Notice { text, undo: true }, cx);
        }
    }

    /// Tell the user why an edit was refused, for a few seconds.
    pub(super) fn show_notice(&mut self, error: LayoutError, cx: &mut Context<Self>) {
        self.post_notice(
            Notice {
                text: SharedString::from(error.to_string()),
                undo: false,
            },
            cx,
        );
    }

    /// Show `notice` under the stage for a few seconds, replacing any before it.
    fn post_notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.notice = Some(notice);
        self.notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Step the history back or forward, then save.
    pub(super) fn step_history(&mut self, forward: bool, cx: &mut Context<Self>) {
        let moved = if forward {
            self.model.redo()
        } else {
            self.model.undo()
        };
        if moved {
            self.notice = None;
            self.refresh_motion();
            self.save(cx);
            // Undo and redo can bring back a Look change too.
            self.save_appearance(cx);
            cx.notify();
        }
    }

    /// Change the appearance to `next` as one undo step, shared with the layout
    /// history. Choosing the current appearance changes nothing.
    pub(super) fn change_appearance(
        &mut self,
        next: openlogi_core::switcher_layout::Appearance,
        cx: &mut Context<Self>,
    ) {
        if self.model.change_appearance(next) {
            self.save_appearance(cx);
            cx.notify();
        }
    }

    /// Store the appearance the Look tab shows: the agent reloads, so the
    /// real overlay follows at once.
    fn save_appearance(&self, cx: &mut Context<Self>) {
        let appearance = self.model.appearance().clone();
        AppState::apply(cx, |state| state.commit_switcher_appearance(appearance));
    }

    /// Save the draft: the agent reloads, so the real overlay changes at once. A
    /// draft the store would refuse is not saved, and the notice says why.
    fn save(&mut self, cx: &mut Context<Self>) {
        let (first, extra) = self.model.stored();
        if let Err(error) = first
            .validate()
            .and_then(|()| validate_pages(&extra))
        {
            self.show_notice(error, cx);
            return;
        }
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
    pub(super) fn icon_ids(&self) -> Vec<String> {
        self.installed
            .iter()
            .take(60)
            .map(|app| app.id.clone())
            .collect()
    }

    /// The move gesture after the pointer moved to `(x, y)`: whether it has become
    /// a drag yet, and the cell the tile would land on. A target the rules reject
    /// keeps the previous one.
    fn moved_tile(&self, gesture: Gesture, x: f32, y: f32) -> Gesture {
        let Gesture::Move {
            from_row,
            index,
            size,
            origin,
            start,
            scale,
            target,
            dragging,
            pressed_at,
        } = gesture
        else {
            return gesture;
        };
        let dragging = dragging
            || drag_has_started(pressed_at.elapsed(), x - start.0, y - start.1);
        let mut target = target;
        if dragging {
            let layout = self.preview_layout();
            let geometry = layout.geometry_paged(RowFilter::All, self.model.page_names().len());
            let cell = logical_px(layout.cell.px());
            let gap = logical_px(layout.cell.gap());
            let step = cell + gap;
            let left = origin.0 + (x - start.0) / scale;
            let top = origin.1 + (y - start.1) / scale;
            // The tile's centre decides which row it is over.
            let height = f32::from(size.1) * cell + f32::from(size.1.saturating_sub(1)) * gap;
            let centre_y = top + height / 2.0;
            let hovered = geometry.rows.iter().find(|row| {
                let (top, bottom) = (logical_px(row.body.y), logical_px(row.body.y + row.body.h));
                centre_y >= top && centre_y < bottom
            });
            if let Some(row) = hovered {
                let (body_x, body_y) = (logical_px(row.body.x), logical_px(row.body.y));
                let col = clamp_cells(
                    (left - body_x) / step,
                    0,
                    layout.columns.saturating_sub(size.0),
                );
                let line = clamp_cells(
                    (top - body_y) / step,
                    0,
                    MAX_ROW_HEIGHT.saturating_sub(size.1),
                );
                let mut probe = self.draft().clone();
                if probe
                    .move_tile(from_row, index, row.id, (col, line))
                    .is_ok()
                {
                    target = Some((row.id, col, line));
                }
            }
        }
        Gesture::Move {
            from_row,
            index,
            size,
            origin,
            start,
            scale,
            target,
            dragging,
            pressed_at,
        }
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

    /// Press an app or action in the sidebar. It becomes a drag once the pointer travels.
    /// Place a library item in the target list, in its first free cell. The
    /// "+" button and a double-click use this; a click on the item does not.
    pub(super) fn place_library_item(&mut self, content: TileContent, cx: &mut Context<Self>) {
        if let Some(list) = self.target_list() {
            let _ = self.edit(cx, |layout| layout.place_first_free(list, content));
        }
    }

    pub(super) fn begin_item(
        &mut self,
        content: TileContent,
        name: String,
        start: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        self.dragged_item = Some(content);
        self.dragged_name = name;
        self.gesture = Some(Gesture::Item {
            start,
            dragging: false,
            target: None,
            pointer: start,
        });
        cx.notify();
    }

    /// The item gesture after the pointer moved to `(x, y)`. The pointer's cell on
    /// the stage is found from the stage's screen position and scale.
    fn moved_item(&self, gesture: Gesture, x: f32, y: f32) -> Gesture {
        let Gesture::Item {
            start,
            dragging,
            target,
            ..
        } = gesture
        else {
            return gesture;
        };
        let dragging = dragging || (x - start.0).abs() > 4.0 || (y - start.1).abs() > 4.0;
        let mut target = target;
        let scale = self.stage_scale.get();
        if dragging && scale > 0.0 {
            let (origin_x, origin_y) = self.stage_origin.get();
            let (lx, ly) = ((x - origin_x) / scale, (y - origin_y) / scale);
            let draft = self.draft();
            let geometry = draft.geometry_paged(RowFilter::All, self.model.page_names().len());
            let cell = logical_px(draft.cell.px());
            let step = cell + logical_px(draft.cell.gap());
            let hovered = geometry.rows.iter().find(|row| {
                let (left, top) = (logical_px(row.body.x), logical_px(row.body.y));
                let (right, bottom) = (left + logical_px(row.body.w), top + logical_px(row.body.h));
                lx >= left && lx < right && ly >= top && ly < bottom
            });
            target = None;
            if let (Some(row), Some(content)) = (hovered, self.dragged_item.clone()) {
                let col = clamp_cells(
                    (lx - logical_px(row.body.x) - cell / 2.0) / step,
                    0,
                    draft.columns.saturating_sub(1),
                );
                let line = clamp_cells(
                    (ly - logical_px(row.body.y) - cell / 2.0) / step,
                    0,
                    MAX_ROW_HEIGHT.saturating_sub(1),
                );
                let mut probe = draft.clone();
                if probe.drop_tile(row.id, (col, line), content).is_ok() {
                    target = Some((row.id, col, line));
                }
            }
        }
        Gesture::Item {
            start,
            dragging,
            target,
            pointer: (x, y),
        }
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
        if let Gesture::Item { .. } = gesture {
            let next = self.moved_item(gesture, x, y);
            if next != gesture {
                self.gesture = Some(next);
                self.refresh_motion();
            }
            cx.notify();
            return;
        }
        if let Gesture::Move { .. } = gesture {
            let next = self.moved_tile(gesture, x, y);
            if next != gesture {
                self.gesture = Some(next);
                self.refresh_motion();
            }
            cx.notify();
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
                Gesture::Move { .. } | Gesture::Item { .. } => false,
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
        let Some(gesture) = self.gesture.take() else {
            return;
        };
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
                dragging,
                ..
            } => {
                if let (true, Some((row, col, line))) = (dragging, target) {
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
                    }
                } else if !dragging {
                    self.select(Selection::Tile(from_row, index), cx);
                }
            }
            Gesture::Item {
                target, dragging, ..
            } => {
                let content = self.dragged_item.take();
                match (dragging, target, content) {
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
                        }
                    }
                    // A click without travel only selects the item; it changes nothing.
                    _ => {}
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Drop the drag in progress, changing nothing.
    /// Set the sidebar's width from a drag of its left edge that began at `start_x`
    /// with the sidebar `start_w` wide. Dragging left widens it, within the bounds.
    pub(super) fn resize_sidebar(&mut self, start_x: f32, start_w: f32, x: f32, cx: &mut Context<Self>) {
        let next = (start_w + start_x - x).clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W);
        if (next - self.sidebar_w).abs() > f32::EPSILON {
            self.sidebar_w = next;
            cx.notify();
        }
    }

    pub(super) fn cancel_gesture(&mut self, cx: &mut Context<Self>) {
        self.gesture = None;
        self.dragged_item = None;
        cx.notify();
    }

    /// The draft with the drag in progress applied, for drawing. A preview the
    /// rules reject shows the draft as it is.
    pub(super) fn preview_layout(&self) -> SwitcherLayout {
        let mut layout = self.draft().clone();
        layout.density = self.model.appearance().density;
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
            // A move or a drop shows a ghost at its target and reflows only on release,
            // so the tiles under the pointer stay still while it is aimed.
            Some(Gesture::Move { .. } | Gesture::Item { .. }) | None => {}
        }
        layout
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

    fn on_key(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        let command = mods.platform || mods.control;
        match event.keystroke.key.as_str() {
            "z" if command && mods.shift => self.step_history(true, cx),
            "z" if command => self.step_history(false, cx),
            "escape" => {
                if self.gesture.is_some() {
                    self.cancel_gesture(cx);
                } else {
                    self.select(Selection::None, cx);
                }
            }
            "backspace" | "delete" => {
                if let Selection::Tile(row, index) = self.model.selection() {
                    let _ = self.edit(cx, |layout| layout.remove_tile(row, index));
                    self.model.select(Selection::None);
                }
            }
            _ => {}
        }
    }
}

/// A drag on the stage. The draft is not touched until the drag is released.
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
    /// Moving a tile by dragging it. It is a click until the pointer travels.
    Move {
        from_row: u16,
        index: usize,
        size: (u8, u8),
        /// The tile's top-left corner, in layout px, before the drag.
        origin: (f32, f32),
        /// The pointer, in window px, where the drag began.
        start: (f32, f32),
        scale: f32,
        /// Where the tile would land: row, column, line.
        target: Option<(u16, u8, u8)>,
        dragging: bool,
        /// When the button went down. A drag starts only after [`DRAG_HOLD`].
        pressed_at: Instant,
    },
    /// Dragging an app or action from the sidebar onto the stage.
    Item {
        /// The pointer, in window px, where the press began.
        start: (f32, f32),
        dragging: bool,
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
}

impl Gesture {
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
            Self::Move { .. } | Self::Item { .. } => self,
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

/// How long a tile takes to slide to its new place.
/// A line under the stage: why an edit was refused, or what a big edit did.
#[derive(Clone, Debug)]
pub(super) struct Notice {
    /// The words shown.
    pub(super) text: SharedString,
    /// Whether the line offers Undo for the edit it reports.
    pub(super) undo: bool,
}

/// How long a refused edit's notice stays under the stage.
const NOTICE_FOR: Duration = Duration::from_secs(5);

/// How long a tile's button must be held before the pointer may drag it.
const DRAG_HOLD: Duration = Duration::from_millis(150);
/// How far, in window px, the pointer must travel before a held tile drags.
const DRAG_SLOP: f32 = 6.0;

/// Whether a press held for `held`, with the pointer moved `(dx, dy)` since,
/// is a drag yet. A plain click never moves a tile: it needs both the hold and
/// the travel.
#[must_use]
fn drag_has_started(held: Duration, dx: f32, dy: f32) -> bool {
    held >= DRAG_HOLD && (dx.abs() >= DRAG_SLOP || dy.abs() >= DRAG_SLOP)
}

pub(super) const MOTION: Duration = Duration::from_millis(160);

/// One tile sliding from where it was drawn to where it is going.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Motion {
    pub(super) from: Rect,
    pub(super) to: Rect,
    pub(super) start: Instant,
}

impl SwitcherDesignerView {
    /// Where every tile of the shown layout is going, keyed by what each tile holds
    /// rather than its position, so a tile that moves keeps its own animation.
    fn tile_targets(&self) -> BTreeMap<(u16, String), Rect> {
        let layout = self.preview_layout();
        let geometry = layout.geometry_paged(RowFilter::All, self.model.page_names().len());
        let mut targets = BTreeMap::new();
        for (row, rows) in layout.rows.iter().zip(geometry.rows.iter()) {
            for (index, rect) in rows.tiles.iter().enumerate() {
                targets.insert((row.id, tile_key(row, index)), *rect);
            }
        }
        targets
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
                let from = self.rect_now(key, now).unwrap_or(previous);
                self.motion.insert(
                    key.clone(),
                    Motion {
                        from,
                        to: *to,
                        start: now,
                    },
                );
            }
        }
        self.motion
            .retain(|_, motion| now.duration_since(motion.start) < MOTION);
        self.targets = next;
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
        self.motion
            .values()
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
    /// The rectangle partway through the slide, with ease-out motion.
    fn at(&self, now: Instant) -> Rect {
        let t =
            (now.duration_since(self.start).as_secs_f32() / MOTION.as_secs_f32()).clamp(0.0, 1.0);
        let e = 1.0 - (1.0 - t).powi(3);
        Rect {
            x: lerp(self.from.x, self.to.x, e),
            y: lerp(self.from.y, self.to.y, e),
            w: lerp(self.from.w, self.to.w, e),
            h: lerp(self.from.h, self.to.h, e),
        }
    }
}

/// `a` moved `t` of the way to `b`, rounded to whole logical px.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a blend of two u32 lengths stays in range"
)]
fn lerp(a: u32, b: u32, t: f32) -> u32 {
    let (a, b) = (
        openlogi_core::switcher_layout::logical_px(a),
        openlogi_core::switcher_layout::logical_px(b),
    );
    (a + (b - a) * t).round() as u32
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
        let pal = theme::palette(cx);
        self.sync_label_input(window, cx);
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(pal.text_primary)
            .track_focus(&self.focus)
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                if let Some((start_x, start_w)) = this.sidebar_resize {
                    this.resize_sidebar(start_x, start_w, x, cx);
                } else if this.gesture.is_some() && event.pressed_button != Some(MouseButton::Left) {
                    // The button came up outside the window, where no release reached us.
                    this.cancel_gesture(cx);
                } else {
                    this.drag_to(x, y, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.sidebar_resize = None;
                    this.finish_gesture(cx);
                }),
            )
            .on_key_down(cx.listener(Self::on_key))
            .child(toolbar::toolbar(self, window, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(stage::stage(self, window, cx))
                    .child(sidebar::sidebar(self, cx)),
            )
            .children(gpui_component::Root::render_sheet_layer(window, cx))
            .children(gpui_component::Root::render_dialog_layer(window, cx))
            .children(gpui_component::Root::render_notification_layer(window, cx))
    }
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
