//! Studio ⌘K fuzzy command palette searching context-menu actions and global Run / Apply commands.

use gpui::{
    AnyElement, App, Context, Focusable as _, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::{h_flex, v_flex};
use openlogi_core::workspaces::default_window_size_presets;
use openlogi_workspaces_core::menu::{
    self, MenuCommand, MenuTarget, PaletteEntry, flatten_entries_for_palette, fuzzy_score,
};

use super::WorkspacesView;
use super::context_menu::resolve_entry_label;
use crate::state::AppState;
use crate::ui::theme::{Palette, Typography as _};

/// Resolve the searchable display string for a [`PaletteEntry`].
#[must_use]
pub(super) fn resolve_palette_label(entry: &PaletteEntry) -> String {
    if entry.label_key.is_empty() {
        entry.dynamic_label.clone().unwrap_or_default()
    } else if let Some(dyn_val) = &entry.dynamic_label {
        let translated = rust_i18n::t!(entry.label_key);
        if translated.contains("%{name}") {
            translated.replace("%{name}", dyn_val)
        } else if translated.contains("%{number}") {
            translated.replace("%{number}", dyn_val)
        } else {
            format!("{translated} {dyn_val}")
        }
    } else {
        rust_i18n::t!(entry.label_key).into_owned()
    }
}

/// Filter and rank `items` by [`fuzzy_score`] against `query` (descending score).
#[must_use]
pub(super) fn filter_palette_items(
    items: &[PaletteEntry],
    query: &str,
    label_fn: impl Fn(&PaletteEntry) -> String,
) -> Vec<(usize, u32)> {
    let mut matches: Vec<(usize, u32)> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            let label = label_fn(item);
            fuzzy_score(query, &label).map(|score| (idx, score))
        })
        .collect();
    matches.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    matches
}

/// Collect contextual and global [`PaletteEntry`] items for the open Studio view.
pub(super) fn collect_palette_items(view: &WorkspacesView, cx: &App) -> Vec<PaletteEntry> {
    let mut out = Vec::new();
    let active_disp = view.active_monitor_uuid_or_first();
    let ctx_menu = view.menu_context_for(
        active_disp.as_deref(),
        view.selected_window_id,
        view.selected_profile_id,
        cx,
    );

    if let Some(win_id) = view.selected_window_id {
        let entries = menu::build(MenuTarget::WindowTile { window_id: win_id }, &ctx_menu);
        out.extend(flatten_entries_for_palette(
            &entries,
            "workspaces.palette.cat_window",
        ));
    }

    if let Some(du) = active_disp {
        let entries = menu::build(MenuTarget::Monitor { display_uuid: du }, &ctx_menu);
        out.extend(flatten_entries_for_palette(
            &entries,
            "workspaces.palette.cat_monitor",
        ));
    }

    let bg_entries = menu::build(MenuTarget::CanvasBackground, &ctx_menu);
    out.extend(flatten_entries_for_palette(
        &bg_entries,
        "workspaces.palette.cat_canvas",
    ));

    for prof in &view.profiles {
        out.push(PaletteEntry {
            command: MenuCommand::RunProfile(prof.id),
            label_key: "workspaces.palette.run_profile",
            dynamic_label: Some(prof.name.clone()),
            category_key: "workspaces.palette.cat_workspaces",
            key_hint: None,
            shortcut: prof.hotkey.clone(),
        });
    }

    for sc in &view.shortcuts {
        out.push(PaletteEntry {
            command: MenuCommand::RunShortcut(sc.id),
            label_key: "workspaces.palette.run_profile",
            dynamic_label: Some(sc.name.clone()),
            category_key: "workspaces.sidebar.section_shortcuts",
            key_hint: None,
            shortcut: sc.hotkey.clone(),
        });
    }

    let presets = AppState::try_global(cx).map_or_else(default_window_size_presets, |s| {
        s.read(cx).workspace_settings().size_presets.clone()
    });
    for preset in presets {
        if preset.show_in_menus {
            out.push(PaletteEntry {
                command: MenuCommand::ApplySizeToFrontmost(preset.id),
                label_key: "workspaces.palette.apply_frontmost",
                dynamic_label: Some(preset.title),
                category_key: "workspaces.palette.cat_front_window",
                key_hint: None,
                shortcut: preset.hotkey,
            });
        }
    }

    out
}

impl WorkspacesView {
    pub(super) fn open_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popovers();
        self.palette_open = true;
        self.palette_selected_idx = 0;
        self.palette_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.palette_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        cx.notify();
    }

    pub(super) fn step_palette_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let items = collect_palette_items(self, cx);
        let query = self.palette_input.read(cx).value().to_string();
        let filtered = filter_palette_items(&items, &query, resolve_palette_label);
        if filtered.is_empty() {
            self.palette_selected_idx = 0;
            return;
        }
        let len = isize::try_from(filtered.len()).unwrap_or(isize::MAX);
        let curr = isize::try_from(self.palette_selected_idx).unwrap_or(0);
        let next = (curr + delta).rem_euclid(len);
        self.palette_selected_idx = usize::try_from(next).unwrap_or(0);
        cx.notify();
    }

    pub(super) fn activate_palette_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = collect_palette_items(self, cx);
        let query = self.palette_input.read(cx).value().to_string();
        let filtered = filter_palette_items(&items, &query, resolve_palette_label);
        if let Some((idx, _)) = filtered
            .get(self.palette_selected_idx)
            .or_else(|| filtered.first())
            && let Some(entry) = items.get(*idx)
        {
            let cmd = entry.command.clone();
            self.palette_open = false;
            self.dispatch_menu_command(cmd, window, cx);
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one GPUI render or dispatch unit whose builder chain reads top to bottom; splitting it would scatter shared captures"
)]
pub(super) fn render_command_palette(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> Option<AnyElement> {
    if !view.palette_open {
        return None;
    }

    let items = collect_palette_items(view, cx);
    let query = view.palette_input.read(cx).value().to_string();
    let ranked = filter_palette_items(&items, &query, resolve_palette_label);
    let selected_idx = view
        .palette_selected_idx
        .min(ranked.len().saturating_sub(1));

    let mut rows = v_flex()
        .id("ws-palette-list")
        .gap_0p5()
        .max_h(px(320.0))
        .overflow_y_scroll();
    if ranked.is_empty() {
        rows = rows.child(
            div()
                .px_3()
                .py_4()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.palette.no_matches")),
        );
    } else {
        for (ri, (item_idx, _)) in ranked.iter().take(40).enumerate() {
            let entry = &items[*item_idx];
            let active = ri == selected_idx;
            let cmd = entry.command.clone();
            let label = resolve_palette_label(entry);
            let category = rust_i18n::t!(entry.category_key).into_owned();
            let hint = entry
                .shortcut
                .as_ref()
                .map(openlogi_core::binding::KeyCombo::compact_macos_label)
                .or_else(|| entry.key_hint.clone());
            rows = rows.child(
                h_flex()
                    .id(("ws-pal-row", ri))
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(6.0))
                    .justify_between()
                    .items_center()
                    .cursor_pointer()
                    .bg(if active {
                        rgba(0x5c6b_f040)
                    } else {
                        rgba(0x0000_0000)
                    })
                    .hover(|el| el.bg(rgba(0x5c6b_f02c)))
                    .on_click(cx.listener(move |v, _, win, cx| {
                        v.palette_open = false;
                        v.dispatch_menu_command(cmd.clone(), win, cx);
                    }))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(rgba(0x2325_31ff))
                                    .text_size(px(9.5))
                                    .text_color(pal.text_muted)
                                    .child(category),
                            )
                            .child(
                                div()
                                    .text_caption()
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child(label),
                            ),
                    )
                    .when_some(hint, |row, h| {
                        row.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.0))
                                .bg(pal.control)
                                .text_size(px(10.0))
                                .text_color(pal.text_muted)
                                .child(h),
                        )
                    }),
            );
        }
    }

    let _ = resolve_entry_label;

    Some(
        div()
            .id("ws-palette-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x0000_0078))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(56.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    v.palette_open = false;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("ws-palette-card")
                    .w(px(520.0))
                    .p_2p5()
                    .gap_2()
                    .rounded(px(12.0))
                    .bg(rgba(0x1819_22fa))
                    .border_1()
                    .border_color(rgba(0x3a3d_4fff))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(Input::new(&view.palette_input).small())
                    .child(rows),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use openlogi_workspaces_core::menu::{MenuCommand, PaletteEntry};
    use uuid::Uuid;

    use super::filter_palette_items;

    #[test]
    fn palette_fuzzy_finds_run_profile_and_emits_run_command() {
        let work_id = Uuid::from_u128(101);
        let play_id = Uuid::from_u128(102);
        let items = vec![
            PaletteEntry {
                command: MenuCommand::RunProfile(play_id),
                label_key: "",
                dynamic_label: Some("Run Play".to_owned()),
                category_key: "workspaces.palette.cat_workspaces",
                key_hint: None,
                shortcut: None,
            },
            PaletteEntry {
                command: MenuCommand::RunProfile(work_id),
                label_key: "",
                dynamic_label: Some("Run Work".to_owned()),
                category_key: "workspaces.palette.cat_workspaces",
                key_hint: None,
                shortcut: None,
            },
        ];
        let ranked = filter_palette_items(&items, "run w", |e| {
            e.dynamic_label.clone().unwrap_or_default()
        });
        assert_eq!(ranked.len(), 1);
        assert_eq!(items[ranked[0].0].command, MenuCommand::RunProfile(work_id));
    }
}
