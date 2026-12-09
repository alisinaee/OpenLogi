//! Clipboard history settings page: the app-wide preferences in
//! `AppSettings::clipboard`, the agent's live status, and the commands that act
//! on the stored history.

use gpui::Div;
use gpui_kit::component::{
    WindowExt as _, button::ButtonVariant, dialog::DialogButtonProps, input::InputState,
    setting::NumberFieldOptions,
};
use openlogi_core::clipboard::{
    AppFilterMode, ClearScope, ClipMaxItems, ClipSearchMode, ClipSort, ClipboardRuntimeStatus,
    ClipboardSettings, MaccyImportError, PasteboardPermission, PinsPosition, PopupPosition,
    StorageBacking,
};
use tokio::sync::oneshot;

use super::{
    App, AppContext, Context, Entity, FocusHandle, IconName, InteractiveElement, IntoElement,
    ParentElement, Render, SettingField, SettingGroup, SettingItem, SettingPage, SharedString,
    Styled, Window, div, h_flex, v_flex,
};
use crate::features::binding_editor::{Recording, RecordsShortcut, ShortcutRecorder};
use crate::services::ipc::{
    ClipboardClear, ClipboardImportMaccy, ClipboardRefreshPermission, ClipboardSetPaused, Command,
    ReadClipboardStatus,
};
use crate::state::AppState;
use crate::ui::components::{control_button, control_input};
use crate::ui::theme::Typography as _;

/// One mebibyte, the unit the byte limits are typed in.
const MIB: u64 = 1024 * 1024;

/// Owns the page's live state: the agent's last status, the notice from the
/// last command, the ignore-list text fields, and the hotkey recorder. The
/// preferences themselves are read from `AppState` at render time.
pub(super) struct ClipboardPanel {
    status: Option<ClipboardRuntimeStatus>,
    notice: Option<SharedString>,
    app_input: Entity<InputState>,
    type_input: Entity<InputState>,
    regex_input: Entity<InputState>,
    /// The ignored regexes that do not compile, kept in step with the settings
    /// by the observer in `new`, so the page does not recompile them every frame.
    invalid_regexes: Vec<(usize, String, String)>,
    hotkey_focus: FocusHandle,
    recorder: Option<ShortcutRecorder>,
}

/// How long after a settings change the status is re-read, so the agent has
/// applied the change before it is read back.
const STATUS_REFRESH_DELAY: std::time::Duration = std::time::Duration::from_millis(250);

impl ClipboardPanel {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let app_input = cx.new(|cx| InputState::new(window, cx));
        let type_input = cx.new(|cx| InputState::new(window, cx));
        let regex_input = cx.new(|cx| InputState::new(window, cx));
        let state_entity = AppState::global(cx);
        let mut last_settings = state_entity.read(cx).clipboard_settings().clone();
        let invalid_regexes = last_settings.invalid_ignored_regexes();
        cx.observe(&state_entity, move |this, app_state, cx| {
            if app_state.read(cx).clipboard_settings() != &last_settings {
                last_settings = app_state.read(cx).clipboard_settings().clone();
                this.invalid_regexes = last_settings.invalid_ignored_regexes();
                cx.spawn(async move |panel, cx| {
                    cx.background_executor().timer(STATUS_REFRESH_DELAY).await;
                    let _ = panel.update(cx, |_, cx| Self::refresh(cx));
                })
                .detach();
            }
        })
        .detach();
        Self {
            status: None,
            notice: None,
            app_input,
            type_input,
            regex_input,
            invalid_regexes,
            hotkey_focus: cx.focus_handle(),
            recorder: None,
        }
    }

    /// Re-read the agent's status. Runs when the window opens and after every
    /// command.
    pub(super) fn refresh(cx: &mut Context<Self>) {
        Self::ask(
            cx,
            |reply| ReadClipboardStatus { reply }.into(),
            |this, status, cx| {
                this.status = status;
                cx.notify();
            },
        );
    }

    /// Send one request to the agent and hand its answer to `done`. Nothing
    /// happens when the IPC thread is gone or the agent does not answer.
    fn ask<T: 'static>(
        cx: &mut Context<Self>,
        request: impl FnOnce(oneshot::Sender<T>) -> Command,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let (reply, answer) = oneshot::channel();
        let sender = AppState::global(cx).read(cx).ipc_sender();
        if sender.send(request(reply)).is_err() {
            return;
        }
        cx.spawn(async move |this, cx| {
            if let Ok(value) = answer.await {
                this.update(cx, |this, cx| done(this, value, cx)).ok();
            }
        })
        .detach();
    }

    fn set_paused(paused: bool, cx: &mut Context<Self>) {
        Self::ask(
            cx,
            |reply| ClipboardSetPaused { paused, reply }.into(),
            |_, _, cx| Self::refresh(cx),
        );
    }

    fn clear(scope: ClearScope, cx: &mut Context<Self>) {
        Self::ask(
            cx,
            |reply| ClipboardClear { scope, reply }.into(),
            |this, cleared: Option<u32>, cx| {
                this.notice =
                    cleared.map(|count| tr!("clipboard.cleared_count", count => count.to_string()));
                Self::refresh(cx);
            },
        );
    }

    fn import_maccy(cx: &mut Context<Self>) {
        Self::ask(
            cx,
            |reply| ClipboardImportMaccy { reply }.into(),
            |this, outcome, cx| {
                this.notice = outcome.map(|result| match result {
                    Ok(count) => tr!("clipboard.imported_count", count => count.to_string()),
                    Err(MaccyImportError::PermissionDenied) => {
                        // Only macOS walls other apps' data off; the drag helper
                        // hands the agent to Full Disk Access.
                        #[cfg(target_os = "macos")]
                        cx.defer(|cx| {
                            crate::windows::permission_helper::guide(
                                openlogi_permissions::Permission::FullDiskAccess,
                                cx,
                            );
                        });
                        tr!("clipboard.import_needs_full_disk_access")
                    }
                    Err(error) => tr!("clipboard.import_failed", error => error.to_string()),
                });
                Self::refresh(cx);
            },
        );
    }

    fn refresh_permission(cx: &mut Context<Self>) {
        Self::ask(
            cx,
            |reply| ClipboardRefreshPermission { reply }.into(),
            |_, _: Option<PasteboardPermission>, cx| Self::refresh(cx),
        );
    }

    /// Start recording the next shortcut press into the hotkey.
    fn start_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.recorder = Some(ShortcutRecorder::start(&self.hotkey_focus, window, cx));
        cx.notify();
    }

    fn status(&self) -> Option<&ClipboardRuntimeStatus> {
        self.status.as_ref()
    }
}

impl RecordsShortcut for ClipboardPanel {
    fn shortcut_recorded(
        &mut self,
        recording: Recording,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recorder = None;
        if let Recording::Chord(combo) = recording {
            AppState::apply(cx, |state| {
                state.commit_clipboard_settings(|settings| settings.hotkey = Some(combo))
            });
        }
        cx.notify();
    }
}

impl Render for ClipboardPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // The panel is state only; the Settings page draws it.
        div()
    }
}

/// Read the clipboard preferences by reference, or the defaults before the app
/// state exists, without cloning them.
fn with_settings<T>(cx: &App, read: impl FnOnce(&ClipboardSettings) -> T) -> T {
    match AppState::try_read(cx) {
        Some(state) => read(state.clipboard_settings()),
        None => read(&ClipboardSettings::default()),
    }
}

/// Persist one change to the clipboard preferences.
fn commit(cx: &mut App, edit: impl FnOnce(&mut ClipboardSettings) + 'static) {
    AppState::apply(cx, |state| state.commit_clipboard_settings(edit));
}

/// A whole number from a number field, clamped into `min..=max`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is rounded and clamped into a u32 range before the cast"
)]
fn whole(value: f64, min: u32, max: u32) -> u32 {
    value.round().clamp(f64::from(min), f64::from(max)) as u32
}

fn whole_u16(value: f64, min: u16, max: u16) -> u16 {
    u16::try_from(whole(value, u32::from(min), u32::from(max))).unwrap_or(max)
}

/// Whole mebibytes as a number-field value.
fn megabytes_of(bytes: u64) -> f64 {
    f64::from(u32::try_from(bytes / MIB).unwrap_or(u32::MAX))
}

/// A whole-number field over `min..=max` with a step of one.
fn number_options(min: u32, max: u32) -> NumberFieldOptions {
    NumberFieldOptions {
        min: f64::from(min),
        max: f64::from(max),
        step: 1.0,
    }
}

fn toggle(
    title: SharedString,
    description: SharedString,
    get: fn(&ClipboardSettings) -> bool,
    set: fn(&mut ClipboardSettings, bool),
) -> SettingItem {
    SettingItem::new(
        title,
        SettingField::switch(
            move |cx| with_settings(cx, get),
            move |on, cx| commit(cx, move |settings| set(settings, on)),
        ),
    )
    .description(description)
}

fn number(
    title: SharedString,
    description: SharedString,
    options: NumberFieldOptions,
    get: fn(&ClipboardSettings) -> f64,
    set: fn(&mut ClipboardSettings, f64),
) -> SettingItem {
    SettingItem::new(
        title,
        SettingField::number_input(
            options,
            move |cx| with_settings(cx, get),
            move |value, cx| commit(cx, move |settings| set(settings, value)),
        ),
    )
    .description(description)
}

/// A dropdown over the variants of one setting. `options` pairs each variant
/// with the key the dropdown stores and its label.
fn choice<T: Copy + PartialEq + 'static>(
    title: SharedString,
    description: SharedString,
    options: Vec<(T, &'static str, SharedString)>,
    get: fn(&ClipboardSettings) -> T,
    set: fn(&mut ClipboardSettings, T),
) -> SettingItem {
    let keyed: Vec<(SharedString, SharedString)> = options
        .iter()
        .map(|(_, key, label)| (SharedString::from(*key), label.clone()))
        .collect();
    let for_get = options.clone();
    let for_set = options;
    SettingItem::new(
        title,
        SettingField::dropdown(
            keyed,
            move |cx| {
                let current = with_settings(cx, get);
                for_get
                    .iter()
                    .find(|(value, _, _)| *value == current)
                    .map_or_else(SharedString::default, |(_, key, _)| {
                        SharedString::from(*key)
                    })
            },
            move |key, cx| {
                if let Some((value, _, _)) = for_set.iter().find(|(_, k, _)| *k == key.as_ref()) {
                    let value = *value;
                    commit(cx, move |settings| set(settings, value));
                }
            },
        ),
    )
    .description(description)
}

fn text_row(label: SharedString, value: SharedString) -> SettingItem {
    SettingItem::new(
        label,
        SettingField::render(move |_, _, cx| {
            let pal = crate::ui::theme::palette(cx);
            div()
                .text_color(pal.text_muted)
                .text_caption()
                .child(value.clone())
        }),
    )
}

fn caption(text: SharedString, cx: &App) -> Div {
    let pal = crate::ui::theme::palette(cx);
    div().text_color(pal.text_muted).text_caption().child(text)
}

/// The shortcut that opens the panel, with a button to record a new one and
/// one to clear it.
fn hotkey_field(panel: &Entity<ClipboardPanel>, cx: &App) -> Div {
    let focus = panel.read(cx).hotkey_focus.clone();
    let recording = panel.read(cx).recorder.is_some();
    let hotkey = with_settings(cx, |settings| settings.hotkey.clone());
    let label: SharedString = if recording {
        tr!("clipboard.hotkey_recording")
    } else {
        match &hotkey {
            Some(combo) => SharedString::from(combo.rendered_label()),
            None => tr!("clipboard.hotkey_none"),
        }
    };
    let record_panel = panel.clone();
    let mut row = h_flex()
        .gap_2()
        .items_center()
        .track_focus(&focus)
        .child(caption(label, cx))
        .child(
            control_button("clipboard-hotkey-record")
                .label(tr!("actions.record_shortcut"))
                .on_click(move |_, window, cx| {
                    record_panel.update(cx, |panel, cx| panel.start_recording(window, cx));
                }),
        );
    if hotkey.is_some() {
        row = row.child(
            control_button("clipboard-hotkey-clear")
                .label(tr!("clipboard.hotkey_none"))
                .on_click(|_, _, cx| commit(cx, |settings| settings.hotkey = None)),
        );
    }
    row
}

#[derive(Clone, Copy)]
enum ListKind {
    Apps,
    Types,
    Regexes,
}

impl ListKind {
    fn id(self) -> &'static str {
        match self {
            Self::Apps => "clipboard-app",
            Self::Types => "clipboard-type",
            Self::Regexes => "clipboard-regex",
        }
    }

    fn items(self, settings: &ClipboardSettings) -> Vec<String> {
        match self {
            Self::Apps => settings.ignored_apps.clone(),
            Self::Types => settings.ignored_pasteboard_types.clone(),
            Self::Regexes => settings.ignored_regexes.clone(),
        }
    }
}

/// Add `text` to one ignore list, unless it is already there.
fn add_entry(settings: &mut ClipboardSettings, kind: ListKind, text: String) {
    let list = match kind {
        ListKind::Apps => &mut settings.ignored_apps,
        ListKind::Types => &mut settings.ignored_pasteboard_types,
        ListKind::Regexes => &mut settings.ignored_regexes,
    };
    if !list.iter().any(|entry| entry.eq_ignore_ascii_case(&text)) {
        list.push(text);
    }
}

fn remove_entry(settings: &mut ClipboardSettings, kind: ListKind, index: usize) {
    let list = match kind {
        ListKind::Apps => &mut settings.ignored_apps,
        ListKind::Types => &mut settings.ignored_pasteboard_types,
        ListKind::Regexes => &mut settings.ignored_regexes,
    };
    if index < list.len() {
        list.remove(index);
    }
}

/// One ignore list: its rows with a remove button each, then a field and an
/// Add button. The regex list also shows each invalid expression.
fn list_field(panel: &Entity<ClipboardPanel>, kind: ListKind, cx: &App) -> Div {
    let input = match kind {
        ListKind::Apps => panel.read(cx).app_input.clone(),
        ListKind::Types => panel.read(cx).type_input.clone(),
        ListKind::Regexes => panel.read(cx).regex_input.clone(),
    };
    let add_label = match kind {
        ListKind::Apps => tr!("clipboard.add_app"),
        ListKind::Types => tr!("clipboard.add_type"),
        ListKind::Regexes => tr!("clipboard.add_pattern"),
    };
    let mut column = v_flex().gap_1().w_full();
    for (index, item) in with_settings(cx, |settings| kind.items(settings))
        .into_iter()
        .enumerate()
    {
        column = column.child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(caption(SharedString::from(item), cx))
                .child(
                    control_button((kind.id(), index))
                        .label(tr!("clipboard.remove"))
                        .on_click(move |_, _, cx| {
                            commit(cx, move |settings| remove_entry(settings, kind, index));
                        }),
                ),
        );
    }
    if matches!(kind, ListKind::Regexes) {
        for (_, pattern, _) in &panel.read(cx).invalid_regexes {
            column = column.child(
                div()
                    .text_caption()
                    .text_color(theme_danger(cx))
                    .child(format!("{}: {}", tr!("clipboard.invalid_regex"), pattern)),
            );
        }
    }
    column.child(
        h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().min_w_0().child(control_input(&input)))
            .child(
                control_button((kind.id(), usize::MAX))
                    .label(add_label)
                    .on_click(move |_, window, cx| {
                        let text = input.read(cx).value().trim().to_owned();
                        if text.is_empty() {
                            return;
                        }
                        commit(cx, move |settings| add_entry(settings, kind, text));
                        input.update(cx, |state, cx| state.set_value("", window, cx));
                    }),
            ),
    )
}

fn theme_danger(cx: &App) -> gpui::Hsla {
    crate::ui::theme::palette(cx).text_danger
}

/// Confirm, then clear the history in `scope`.
fn confirm_clear(
    window: &mut Window,
    cx: &mut App,
    scope: ClearScope,
    panel: Entity<ClipboardPanel>,
) {
    let (title, body) = match scope {
        ClearScope::UnpinnedOnly => (
            tr!("clipboard.clear_confirm_title"),
            tr!("clipboard.clear_confirm_body"),
        ),
        ClearScope::All => (
            tr!("clipboard.clear_all_confirm_title"),
            tr!("clipboard.clear_all_confirm_body"),
        ),
    };
    window.open_alert_dialog(cx, move |alert, _, _| {
        alert
            .title(title.clone())
            .description(body.clone())
            .button_props(
                DialogButtonProps::default()
                    .ok_text(match scope {
                        ClearScope::UnpinnedOnly => tr!("clipboard.clear_history"),
                        ClearScope::All => tr!("clipboard.clear_all"),
                    })
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text(tr!("common.cancel"))
                    .show_cancel(true),
            )
            .on_ok({
                let panel = panel.clone();
                move |_, _, cx| {
                    panel.update(cx, |_, cx| ClipboardPanel::clear(scope, cx));
                    true
                }
            })
    });
}

/// Confirm, then copy the Maccy store into the history.
fn confirm_import(window: &mut Window, cx: &mut App, panel: Entity<ClipboardPanel>) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        alert
            .title(tr!("clipboard.import_confirm_title"))
            .description(tr!("clipboard.import_confirm_body"))
            .button_props(
                DialogButtonProps::default()
                    .ok_text(tr!("clipboard.import_maccy"))
                    .cancel_text(tr!("common.cancel"))
                    .show_cancel(true),
            )
            .on_ok({
                let panel = panel.clone();
                move |_, _, cx| {
                    panel.update(cx, |_, cx| ClipboardPanel::import_maccy(cx));
                    true
                }
            })
    });
}

fn backing_label(storage: &StorageBacking) -> SharedString {
    match storage {
        StorageBacking::Disabled => tr!("clipboard.backing_disabled"),
        StorageBacking::EncryptedSqlite => tr!("clipboard.backing_encrypted"),
        StorageBacking::InMemoryKeychainRefused { .. } => tr!("clipboard.backing_memory"),
        StorageBacking::UnsupportedPlatform => tr!("clipboard.backing_unsupported"),
    }
}

fn permission_label(permission: PasteboardPermission) -> SharedString {
    match permission {
        PasteboardPermission::Allowed => tr!("clipboard.permission_allowed"),
        PasteboardPermission::Ask => tr!("clipboard.permission_ask"),
        PasteboardPermission::Denied => tr!("clipboard.permission_denied_label"),
        PasteboardPermission::Unsupported => tr!("clipboard.permission_unsupported"),
    }
}

/// Build the Clipboard page. `panel` is the view-owned state that outlives
/// each render.
pub(super) fn clipboard_page(panel: &Entity<ClipboardPanel>, cx: &App) -> SettingPage {
    let status = panel.read(cx).status().cloned();
    if status.as_ref().is_some_and(|status| !status.supported) {
        return SettingPage::new(tr!("clipboard.settings_title"))
            .icon(IconName::Copy)
            .resettable(false)
            .group(SettingGroup::new().item(SettingItem::render(|_, _, cx| {
                caption(tr!("clipboard.not_supported"), cx)
            })));
    }

    let general = general_group(panel);
    let storage = storage_group(panel, status.as_ref());
    let appearance = appearance_group();
    let switcher = switcher_group();
    let ignore = ignore_group(panel);
    let advanced = advanced_group(panel, status.as_ref());

    SettingPage::new(tr!("clipboard.settings_title"))
        .icon(IconName::Copy)
        .resettable(false)
        .group(general)
        .group(storage)
        .group(appearance)
        .group(switcher)
        .group(ignore)
        .group(advanced)
}

#[expect(
    clippy::too_many_lines,
    reason = "one SettingGroup, declared in the order the page shows its rows"
)]
fn general_group(panel: &Entity<ClipboardPanel>) -> SettingGroup {
    let pause_panel = panel.clone();
    let hotkey_panel = panel.clone();
    SettingGroup::new()
        .title(tr!("clipboard.section_general"))
        .item(SettingItem::render(|_, _, cx| {
            caption(tr!("clipboard.privacy_note"), cx)
        }))
        .item(toggle(
            tr!("clipboard.enabled"),
            SharedString::default(),
            |s| s.enabled,
            |s, on| s.enabled = on,
        ))
        .item(SettingItem::new(
            tr!("clipboard.hotkey"),
            SettingField::render(move |_, _, cx| hotkey_field(&hotkey_panel, cx)),
        ))
        .item(toggle(
            tr!("clipboard.paste_on_select"),
            SharedString::default(),
            |s| s.paste_on_select,
            |s, on| s.paste_on_select = on,
        ))
        .item(toggle(
            tr!("clipboard.paste_plain_default"),
            SharedString::default(),
            |s| s.paste_plain_by_default,
            |s, on| s.paste_plain_by_default = on,
        ))
        .item(toggle(
            tr!("clipboard.move_to_top"),
            SharedString::default(),
            |s| s.move_to_top_on_reuse,
            |s, on| s.move_to_top_on_reuse = on,
        ))
        .item(toggle(
            tr!("clipboard.sound_on_copy"),
            SharedString::default(),
            |s| s.sound_on_copy,
            |s, on| s.sound_on_copy = on,
        ))
        .item(choice(
            tr!("clipboard.popup_position"),
            SharedString::default(),
            vec![
                (
                    PopupPosition::Cursor,
                    "cursor",
                    tr!("clipboard.popup_cursor"),
                ),
                (
                    PopupPosition::ScreenCenter,
                    "screen_center",
                    tr!("clipboard.popup_screen_center"),
                ),
                (
                    PopupPosition::MenuBar,
                    "menu_bar",
                    tr!("clipboard.popup_menu_bar"),
                ),
                (
                    PopupPosition::LastPosition,
                    "last_position",
                    tr!("clipboard.popup_last_position"),
                ),
            ],
            |s| s.popup_position,
            |s, value| s.popup_position = value,
        ))
        .item(choice(
            tr!("clipboard.search_mode"),
            SharedString::default(),
            vec![
                (
                    ClipSearchMode::Exact,
                    "exact",
                    tr!("clipboard.search_exact"),
                ),
                (
                    ClipSearchMode::Fuzzy,
                    "fuzzy",
                    tr!("clipboard.search_fuzzy"),
                ),
                (
                    ClipSearchMode::Regex,
                    "regex",
                    tr!("clipboard.search_regex"),
                ),
                (
                    ClipSearchMode::Mixed,
                    "mixed",
                    tr!("clipboard.search_mixed"),
                ),
            ],
            |s| s.search_mode,
            |s, value| s.search_mode = value,
        ))
        .item(choice(
            tr!("clipboard.sort_by"),
            SharedString::default(),
            vec![
                (
                    ClipSort::LastCopied,
                    "last_copied",
                    tr!("clipboard.sort_last_copied"),
                ),
                (
                    ClipSort::FirstCopied,
                    "first_copied",
                    tr!("clipboard.sort_first_copied"),
                ),
                (ClipSort::Count, "count", tr!("clipboard.sort_count")),
            ],
            |s| s.sort_by,
            |s, value| s.sort_by = value,
        ))
        .item(choice(
            tr!("clipboard.pins_position"),
            SharedString::default(),
            vec![
                (PinsPosition::Top, "top", tr!("clipboard.pins_top")),
                (PinsPosition::Bottom, "bottom", tr!("clipboard.pins_bottom")),
            ],
            |s| s.pins_position,
            |s, value| s.pins_position = value,
        ))
        .item(SettingItem::new(
            tr!("clipboard.pause_recording"),
            SettingField::render(move |_, _, cx| {
                let panel = pause_panel.clone();
                let paused = panel.read(cx).status().is_some_and(|status| status.paused);
                control_button("clipboard-pause")
                    .label(if paused {
                        tr!("clipboard.resume_recording")
                    } else {
                        tr!("clipboard.pause_recording")
                    })
                    .on_click(move |_, _, cx| {
                        panel.update(cx, |_, cx| ClipboardPanel::set_paused(!paused, cx));
                    })
            }),
        ))
}

#[expect(
    clippy::too_many_lines,
    reason = "one SettingGroup, declared in the order the page shows its rows"
)]
fn storage_group(
    panel: &Entity<ClipboardPanel>,
    status: Option<&ClipboardRuntimeStatus>,
) -> SettingGroup {
    let mut group = SettingGroup::new().title(tr!("clipboard.section_storage"));
    let items_text = status.map_or_else(
        || SharedString::from("—"),
        |status| tr!("clipboard.items_count", count => status.stats.total_items.to_string()),
    );
    group = group.item(text_row(tr!("clipboard.items"), items_text));
    group = group.item(text_row(
        tr!("clipboard.disk_usage"),
        status.map_or_else(
            || SharedString::from("—"),
            |status| tr!("clipboard.megabytes", count => megabytes_of(status.disk_bytes).to_string()),
        ),
    ));
    group = group.item(text_row(
        tr!("clipboard.storage_backing"),
        status.map_or_else(
            || SharedString::from("—"),
            |status| backing_label(&status.storage),
        ),
    ));
    if let Some(StorageBacking::InMemoryKeychainRefused { reason }) =
        status.map(|s| s.storage.clone())
    {
        group = group.item(SettingItem::render(move |_, _, cx| {
            caption(
                SharedString::from(format!("{}: {reason}", tr!("clipboard.memory_only"))),
                cx,
            )
        }));
    }
    group = group.item(number(
        tr!("clipboard.max_items"),
        SharedString::default(),
        number_options(
            u32::from(ClipMaxItems::MIN.get()),
            u32::from(ClipMaxItems::MAX.get()),
        ),
        |s| f64::from(s.max_items.get()),
        |s, value| s.max_items = ClipMaxItems::clamped(whole_u16(value, 1, 999)),
    ));
    group = group.item(number(
        tr!("clipboard.max_age"),
        tr!("clipboard.max_age_forever"),
        number_options(0, 3650),
        |s| f64::from(s.max_age_days),
        |s, value| s.max_age_days = whole_u16(value, 0, 3650),
    ));
    group = group.item(number(
        tr!("clipboard.max_item_size"),
        SharedString::default(),
        number_options(1, 1024),
        |s| megabytes_of(s.max_item_bytes),
        |s, value| s.max_item_bytes = u64::from(whole(value, 1, 1024)) * MIB,
    ));
    group = group.item(number(
        tr!("clipboard.max_store_size"),
        SharedString::default(),
        number_options(1, 10240),
        |s| megabytes_of(s.max_store_bytes),
        |s, value| s.max_store_bytes = u64::from(whole(value, 1, 10240)) * MIB,
    ));
    group = group.item(toggle(
        tr!("clipboard.kept_text"),
        SharedString::default(),
        |s| s.kept_kinds.text,
        |s, on| s.kept_kinds.text = on,
    ));
    group = group.item(toggle(
        tr!("clipboard.kept_images"),
        SharedString::default(),
        |s| s.kept_kinds.images,
        |s, on| s.kept_kinds.images = on,
    ));
    group = group.item(toggle(
        tr!("clipboard.kept_files"),
        SharedString::default(),
        |s| s.kept_kinds.files,
        |s, on| s.kept_kinds.files = on,
    ));
    group = group.item(toggle(
        tr!("clipboard.clear_on_quit"),
        SharedString::default(),
        |s| s.clear_on_quit,
        |s, on| s.clear_on_quit = on,
    ));
    group = group.item(toggle(
        tr!("clipboard.clear_system"),
        SharedString::default(),
        |s| s.clear_system_clipboard,
        |s, on| s.clear_system_clipboard = on,
    ));
    let clear_panel = panel.clone();
    let clear_all_panel = panel.clone();
    group = group.item(SettingItem::new(
        tr!("clipboard.clear_history"),
        SettingField::render(move |_, _, _| {
            let panel = clear_panel.clone();
            control_button("clipboard-clear")
                .label(tr!("clipboard.clear_history"))
                .on_click(move |_, window, cx| {
                    confirm_clear(window, cx, ClearScope::UnpinnedOnly, panel.clone());
                })
        }),
    ));
    group = group.item(SettingItem::new(
        tr!("clipboard.clear_all"),
        SettingField::render(move |_, _, _| {
            let panel = clear_all_panel.clone();
            control_button("clipboard-clear-all")
                .label(tr!("clipboard.clear_all"))
                .on_click(move |_, window, cx| {
                    confirm_clear(window, cx, ClearScope::All, panel.clone());
                })
        }),
    ));
    if let Some(maccy) = status
        .map(|s| s.maccy.clone())
        .filter(|maccy| maccy.store_available)
    {
        let import_panel = panel.clone();
        group = group.item(SettingItem::new(
            tr!("clipboard.import_maccy"),
            SettingField::render(move |_, _, cx| {
                let panel = import_panel.clone();
                let warning = maccy.maccy_running.then(|| tr!("clipboard.maccy_running"));
                v_flex()
                    .gap_1()
                    .items_end()
                    .children(warning.map(|text| caption(text, cx)))
                    .child(
                        control_button("clipboard-import-maccy")
                            .label(tr!("clipboard.import_maccy"))
                            .on_click(move |_, window, cx| {
                                confirm_import(window, cx, panel.clone());
                            }),
                    )
            }),
        ));
    }
    group
}

fn appearance_group() -> SettingGroup {
    SettingGroup::new()
        .title(tr!("clipboard.section_appearance"))
        .item(number(
            tr!("clipboard.preview_delay"),
            tr!("clipboard.preview_delay_ms"),
            number_options(0, 10_000),
            |s| f64::from(s.preview_delay_ms),
            |s, value| s.preview_delay_ms = whole_u16(value, 0, 10_000),
        ))
        .item(number(
            tr!("clipboard.image_row_height"),
            SharedString::default(),
            number_options(24, 200),
            |s| f64::from(s.image_row_height),
            |s, value| s.image_row_height = whole_u16(value, 24, 200),
        ))
        .item(toggle(
            tr!("clipboard.show_app_icon"),
            SharedString::default(),
            |s| s.show_app_icon,
            |s, on| s.show_app_icon = on,
        ))
        .item(toggle(
            tr!("clipboard.show_title"),
            SharedString::default(),
            |s| s.show_title,
            |s, on| s.show_title = on,
        ))
        .item(toggle(
            tr!("clipboard.show_footer"),
            SharedString::default(),
            |s| s.show_footer,
            |s, on| s.show_footer = on,
        ))
}

/// What a Clipboard section of the app switcher shows: the defaults a new
/// section starts from, and the Clipboard widget's preview.
fn switcher_group() -> SettingGroup {
    SettingGroup::new()
        .title(tr!("clipboard.section_switcher"))
        .item(toggle(
            tr!("clipboard.switcher_page"),
            tr!("clipboard.switcher_page_hint"),
            |s| s.switcher_page,
            |s, on| s.switcher_page = on,
        ))
        .item(toggle(
            tr!("clipboard.switcher_page_full_height"),
            tr!("clipboard.switcher_page_full_height_hint"),
            |s| s.switcher_page_full_height,
            |s, on| s.switcher_page_full_height = on,
        ))
        .item(SettingItem::render(|_, _, cx| {
            caption(tr!("clipboard.switcher_defaults_hint"), cx)
        }))
        .item(toggle(
            tr!("clipboard.show_in_switcher"),
            SharedString::default(),
            |s| s.show_in_switcher_tile,
            |s, on| s.show_in_switcher_tile = on,
        ))
        .item(choice(
            tr!("clipboard.switcher_mode"),
            SharedString::default(),
            vec![
                (
                    openlogi_core::switcher_layout::ClipboardSectionMode::List,
                    "switcher_list",
                    tr!("clipboard.switcher_mode_list"),
                ),
                (
                    openlogi_core::switcher_layout::ClipboardSectionMode::Grid,
                    "switcher_grid",
                    tr!("clipboard.switcher_mode_grid"),
                ),
            ],
            |s| s.switcher_mode,
            |s, value| s.switcher_mode = value,
        ))
        .item(number(
            tr!("clipboard.switcher_rows"),
            SharedString::default(),
            number_options(
                1,
                u32::from(openlogi_core::switcher_layout::MAX_CLIPBOARD_ROWS),
            ),
            |s| f64::from(s.clamped_switcher_rows()),
            |s, value| {
                let max = openlogi_core::switcher_layout::MAX_CLIPBOARD_ROWS;
                s.switcher_rows = u8::try_from(whole(value, 1, u32::from(max))).unwrap_or(max);
            },
        ))
        .item(toggle(
            tr!("clipboard.switcher_show_contents"),
            SharedString::default(),
            |s| s.switcher_show_contents,
            |s, on| s.switcher_show_contents = on,
        ))
        .item(toggle(
            tr!("clipboard.switcher_pinned_only"),
            SharedString::default(),
            |s| s.switcher_pinned_only,
            |s, on| s.switcher_pinned_only = on,
        ))
}

fn ignore_group(panel: &Entity<ClipboardPanel>) -> SettingGroup {
    let apps_panel = panel.clone();
    let types_panel = panel.clone();
    let regex_panel = panel.clone();
    SettingGroup::new()
        .title(tr!("clipboard.section_ignore"))
        .item(SettingItem::render(|_, _, cx| {
            caption(tr!("clipboard.always_ignored"), cx)
        }))
        .item(choice(
            tr!("clipboard.app_filter"),
            SharedString::default(),
            vec![
                (
                    AppFilterMode::IgnoreListed,
                    "ignore_listed",
                    tr!("clipboard.app_filter_ignore"),
                ),
                (
                    AppFilterMode::OnlyListed,
                    "only_listed",
                    tr!("clipboard.app_filter_only"),
                ),
            ],
            |s| s.app_filter_mode,
            |s, value| s.app_filter_mode = value,
        ))
        .item(SettingItem::new(
            tr!("clipboard.ignored_apps"),
            SettingField::render(move |_, _, cx| list_field(&apps_panel, ListKind::Apps, cx)),
        ))
        .item(SettingItem::new(
            tr!("clipboard.ignored_types"),
            SettingField::render(move |_, _, cx| list_field(&types_panel, ListKind::Types, cx)),
        ))
        .item(SettingItem::new(
            tr!("clipboard.regex_list"),
            SettingField::render(move |_, _, cx| list_field(&regex_panel, ListKind::Regexes, cx)),
        ))
}

fn advanced_group(
    panel: &Entity<ClipboardPanel>,
    status: Option<&ClipboardRuntimeStatus>,
) -> SettingGroup {
    let mut group = SettingGroup::new()
        .title(tr!("clipboard.section_advanced"))
        .item(toggle(
            tr!("clipboard.ocr"),
            tr!("clipboard.ocr_hint"),
            |s| s.ocr_images,
            |s, on| s.ocr_images = on,
        ));
    if let Some(status) = status {
        group = group.item(text_row(
            tr!("clipboard.pasteboard_access"),
            permission_label(status.permission),
        ));
        if matches!(status.permission, PasteboardPermission::Denied) {
            let refresh_panel = panel.clone();
            group = group.item(SettingItem::new(
                tr!("clipboard.permission_denied"),
                SettingField::render(move |_, _, cx| {
                    let panel = refresh_panel.clone();
                    v_flex()
                        .gap_1()
                        .items_end()
                        .child(caption(tr!("clipboard.permission_denied"), cx))
                        .child(
                            control_button("clipboard-refresh-permission")
                                .label(tr!("clipboard.refresh_permission"))
                                .on_click(move |_, _, cx| {
                                    panel
                                        .update(cx, |_, cx| ClipboardPanel::refresh_permission(cx));
                                }),
                        )
                }),
            ));
        }
        if let Some(error) = status.hotkey_error.clone() {
            group = group.item(text_row(
                tr!("clipboard.hotkey_error_title"),
                SharedString::from(error),
            ));
        }
    }
    group
}
