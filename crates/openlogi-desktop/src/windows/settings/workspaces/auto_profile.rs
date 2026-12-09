//! Auto Profile controls on the Workspaces settings page: the restore cooldown
//! and the monitor-set → profile mapping list.
//!
//! The profile list and the live monitor set come from the agent over IPC and
//! are read off the UI thread. Config edits go through `AppState` only.

use std::time::{Duration, Instant};

use gpui::AppContext as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{App, Context, Entity, ParentElement as _, SharedString, Styled as _, Window, div, px};
use gpui_kit::component::{
    h_flex,
    select::{SelectItem, SelectState},
    v_flex,
};
use openlogi_core::workspaces::AutoProfileMapping;
use openlogi_workspaces_core::display_map::monitor_set_key;
use uuid::Uuid;

use super::super::{
    AppState, Axis, Button, ButtonVariants as _, Disableable as _, SettingField, SettingItem,
    Sizable as _,
};
use super::stepper_control;
use crate::ui::components::{control_button, control_select};
use crate::ui::theme::Typography as _;

/// Largest cooldown the stepper offers, in seconds.
const COOLDOWN_MAX: u16 = 300;
/// Stepper increment for the cooldown, in seconds.
const COOLDOWN_STEP: u16 = 5;
/// How old the agent snapshot may get before the page asks again on render.
const REFRESH_AFTER: Duration = Duration::from_secs(5);

/// One saved profile offered in the tr!("settings.workspaces.auto_map_label") select.
#[derive(Clone)]
pub(super) struct ProfileOption {
    id: Uuid,
    name: SharedString,
}

impl SelectItem for ProfileOption {
    type Value = Uuid;

    fn title(&self) -> SharedString {
        self.name.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.id
    }
}

/// Agent-sourced data the mapping section shows, plus the select that picks a profile.
pub(super) struct ProfileLookup {
    profiles: Vec<ProfileOption>,
    /// Monitor-set key of the displays connected right now, if the agent answered.
    current_key: Option<String>,
    loaded_at: Option<Instant>,
    loading: bool,
    /// Bumped whenever a load replaces `profiles`, so the select is refreshed once per load.
    revision: u64,
    synced_revision: u64,
    select: Entity<SelectState<Vec<ProfileOption>>>,
}

impl ProfileLookup {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let select = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        Self {
            profiles: Vec::new(),
            current_key: None,
            loaded_at: None,
            loading: false,
            revision: 0,
            synced_revision: 0,
            select,
        }
    }
}

/// The cooldown stepper row of the Auto Profile group.
pub(super) fn cooldown_item() -> SettingItem {
    SettingItem::new(
        tr!("settings.workspaces.auto_cooldown"),
        SettingField::render(|_, _, cx| {
            let current = AppState::global(cx)
                .read(cx)
                .workspace_settings()
                .auto_profile
                .cooldown_seconds;
            stepper_control(
                "auto-profile-cooldown",
                tr!("workspaces.common.seconds", value => current.to_string()).to_string(),
                current >= COOLDOWN_STEP,
                current < COOLDOWN_MAX,
                |cx| {
                    AppState::global(cx).update(cx, |state, cx| {
                        state
                            .commit_workspace_settings(|ws| {
                                ws.auto_profile.cooldown_seconds = ws
                                    .auto_profile
                                    .cooldown_seconds
                                    .saturating_sub(COOLDOWN_STEP);
                            })
                            .emit(cx);
                    });
                },
                |cx| {
                    AppState::global(cx).update(cx, |state, cx| {
                        state
                            .commit_workspace_settings(|ws| {
                                ws.auto_profile.cooldown_seconds = ws
                                    .auto_profile
                                    .cooldown_seconds
                                    .saturating_add(COOLDOWN_STEP)
                                    .min(COOLDOWN_MAX);
                            })
                            .emit(cx);
                    });
                },
                cx,
            )
        }),
    )
    .description(tr!("settings.workspaces.auto_cooldown_desc"))
}

/// The mapping list and the tr!("settings.workspaces.auto_map_label") row.
pub(super) fn mappings_item() -> SettingItem {
    SettingItem::new(
        tr!("settings.workspaces.auto_mappings_title"),
        SettingField::render(|_, window, cx| mappings_panel(window, cx)),
    )
    .description(tr!("settings.workspaces.auto_mappings_desc"))
    .layout(Axis::Vertical)
}

fn mappings_panel(window: &mut Window, cx: &mut App) -> gpui::Div {
    let lookup = window.use_keyed_state("ws-auto-profile-lookup", cx, ProfileLookup::new);
    sync_lookup(&lookup, window, cx);

    let snapshot = lookup.read(cx);
    let profiles = snapshot.profiles.clone();
    let current_key = snapshot.current_key.clone();
    let agent_answered = snapshot.loaded_at.is_some();
    let select = snapshot.select.clone();
    let mappings = AppState::global(cx)
        .read(cx)
        .workspace_settings()
        .auto_profile
        .mappings
        .clone();

    let pal = crate::ui::theme::palette(cx);
    let mut col = v_flex().w_full().gap_2().child(mapping_list(
        &mappings,
        &profiles,
        current_key.as_deref(),
        cx,
    ));
    if !agent_answered {
        col = col.child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("settings.workspaces.auto_loading")),
        );
    }
    col.child(add_row(&select, current_key, cx))
}

/// Start a load when the snapshot is missing or old, and push a fresh profile list into the select.
fn sync_lookup(lookup: &Entity<ProfileLookup>, window: &mut Window, cx: &mut App) {
    let (stale, loading) = {
        let lookup_state = lookup.read(cx);
        (
            lookup_state
                .loaded_at
                .is_none_or(|at| at.elapsed() > REFRESH_AFTER),
            lookup_state.loading,
        )
    };
    if stale && !loading {
        start_load(lookup, cx);
    }

    let pending = {
        let lookup_state = lookup.read(cx);
        (lookup_state.revision != lookup_state.synced_revision).then(|| {
            (
                lookup_state.profiles.clone(),
                lookup_state.select.clone(),
                lookup_state.revision,
            )
        })
    };
    if let Some((items, select, revision)) = pending {
        select.update(cx, |select, cx| select.set_items(items, window, cx));
        lookup.update(cx, |lookup_state, _| {
            lookup_state.synced_revision = revision;
        });
    }
}

fn mapping_list(
    mappings: &[AutoProfileMapping],
    profiles: &[ProfileOption],
    current_key: Option<&str>,
    cx: &mut App,
) -> gpui::Div {
    let pal = crate::ui::theme::palette(cx);
    if mappings.is_empty() {
        return div()
            .text_caption()
            .text_color(pal.text_muted)
            .child(tr!("settings.workspaces.auto_empty"));
    }
    let mut list = v_flex()
        .w_full()
        .gap_1()
        .p_2()
        .rounded(px(8.0))
        .bg(pal.page)
        .border_1()
        .border_color(pal.border);
    for (idx, mapping) in mappings.iter().enumerate() {
        let is_current = current_key == Some(mapping.monitor_set_key.as_str());
        list = list.child(mapping_row(idx, mapping, profiles, is_current, cx));
    }
    list
}

fn mapping_row(
    idx: usize,
    mapping: &AutoProfileMapping,
    profiles: &[ProfileOption],
    is_current: bool,
    cx: &mut App,
) -> gpui::Div {
    let pal = crate::ui::theme::palette(cx);
    let profile_name = profiles
        .iter()
        .find(|profile| profile.id == mapping.profile_id)
        .map_or_else(
            || tr!("settings.workspaces.auto_missing_profile").to_string(),
            |p| p.name.to_string(),
        );
    let key = mapping.monitor_set_key.clone();
    h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .py_0p5()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_caption()
                .text_color(pal.text_muted)
                .child(mapping.monitor_set_key.clone()),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_caption()
                .text_color(pal.text_primary)
                .child(profile_name),
        )
        .when(is_current, |row| {
            row.child(
                div()
                    .flex_shrink_0()
                    .px_1p5()
                    .rounded(px(4.0))
                    .bg(pal.control)
                    .text_caption()
                    .text_color(pal.text_primary)
                    .child(tr!("settings.workspaces.auto_connected")),
            )
        })
        .child(
            Button::new(("ws-am-rm", idx))
                .ghost()
                .xsmall()
                .label("×")
                .on_click(move |_, _, cx| {
                    let key = key.clone();
                    commit(cx, move |ws| {
                        ws.auto_profile
                            .mappings
                            .retain(|m| m.monitor_set_key != key);
                    });
                }),
        )
}

/// The tr!("settings.workspaces.auto_map_label") row: a profile select and the button that maps the live monitor set.
fn add_row(
    select: &Entity<SelectState<Vec<ProfileOption>>>,
    current_key: Option<String>,
    cx: &mut App,
) -> gpui::Div {
    let pal = crate::ui::theme::palette(cx);
    let selected = select.read(cx).selected_value().copied();
    let can_add = current_key.is_some() && selected.is_some();
    h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("settings.workspaces.auto_map_label")),
        )
        .child(
            div()
                .w(px(220.))
                .child(control_select(select).w(px(220.)).menu_width(px(220.))),
        )
        .child(
            control_button("ws-am-add")
                .outline()
                .label(tr!("settings.workspaces.auto_add"))
                .disabled(!can_add)
                .on_click(move |_, _, cx| {
                    let (Some(profile_id), Some(key)) = (selected, current_key.clone()) else {
                        return;
                    };
                    commit(cx, move |ws| {
                        upsert_mapping(&mut ws.auto_profile.mappings, key, profile_id);
                    });
                }),
        )
}

/// Replace the profile of an existing mapping for `key`, or append a new one.
fn upsert_mapping(mappings: &mut Vec<AutoProfileMapping>, key: String, profile_id: Uuid) {
    if let Some(existing) = mappings.iter_mut().find(|m| m.monitor_set_key == key) {
        existing.profile_id = profile_id;
    } else {
        mappings.push(AutoProfileMapping {
            monitor_set_key: key,
            profile_id,
        });
    }
}

fn commit(cx: &mut App, edit: impl FnOnce(&mut openlogi_core::workspaces::WorkspaceSettings)) {
    AppState::global(cx).update(cx, |state, cx| {
        state.commit_workspace_settings(edit).emit(cx);
    });
}

/// Refresh the lookup from the agent in the background; the window repaints when it lands.
fn start_load(lookup: &Entity<ProfileLookup>, cx: &mut App) {
    lookup.update(cx, |state, _| state.loading = true);
    let lookup = lookup.clone();
    cx.spawn(async move |cx| {
        let fetched = cx.background_executor().spawn(async { fetch_live() }).await;
        lookup.update(cx, |state, _| {
            state.loading = false;
            state.loaded_at = Some(Instant::now());
            if let Some(live) = fetched {
                state.profiles = live.profiles;
                state.current_key = live.current_key;
                state.revision += 1;
            }
        });
        cx.update(App::refresh_windows);
    })
    .detach();
}

struct LiveSnapshot {
    profiles: Vec<ProfileOption>,
    current_key: Option<String>,
}

/// Ask the agent for the saved profiles and the connected monitor set. `None` when the agent is unreachable.
fn fetch_live() -> Option<LiveSnapshot> {
    let rt = openlogi_core::worker::runtime().ok()?;
    rt.block_on(async {
        let client = openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
            .await
            .ok()?;
        let profiles = client
            .workspace_profiles_list(tarpc::context::current())
            .await
            .ok()?
            .ok()?;
        let status = client
            .workspace_status(tarpc::context::current())
            .await
            .ok()?;
        let current_key =
            (!status.live_displays.is_empty()).then(|| monitor_set_key(&status.live_displays));
        Some(LiveSnapshot {
            profiles: profiles
                .into_iter()
                .map(|p| ProfileOption {
                    id: p.id,
                    name: p.name.into(),
                })
                .collect(),
            current_key,
        })
    })
}
