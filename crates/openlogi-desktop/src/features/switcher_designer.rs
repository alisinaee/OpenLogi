//! The app switcher designer: the overlay's canvas, edited where the user sees
//! it. Sections are dragged to move and resized from any of their eight
//! handles, snapped to the layout grid. A list's cells are selectable, so an app
//! can be placed in a chosen cell. Bans sit in the inspector, per automatic
//! section and globally.
//!
//! Every change is checked by [`SwitcherLayout`] before it is kept, so a drop
//! that would overlap, or a size that would cut a section off, leaves the layout
//! as it was. Each finished edit is one undo step and one config write; undo and
//! redo walk those steps.

use std::collections::BTreeMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, SharedString, Styled,
    Subscription, Task, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use openlogi_core::switcher_layout::{
    Canvas, CellItem, MAX_LISTS, MAX_SECTIONS, Rect, Section, SectionKind, SwitcherLayout, fit,
};
use openlogi_core::switcher_rows::SwitcherRows;
use openlogi_ui::switcher_card::canvas_card;

use crate::state::{AppState, StateEvent};
use crate::ui::theme::{self, Typography as _};
use crate::windows::settings::pinned_apps::{Installed, discover_installed};

/// How many installed apps a chooser offers at once.
const APP_CHOICES: usize = 12;
/// The step the overlay size changes by, in canvas pixels.
const SIZE_STEP: u32 = 40;
/// Room kept above the canvas for the section name tags, in pixels.
const TAG_ROOM: f32 = 28.0;
/// The handle's visible square, and its larger invisible hit area.
const HANDLE: f32 = 8.0;
const HANDLE_HIT: f32 = 16.0;

/// Which edges of a section a resize moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Edges {
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
}

/// What a drag on the canvas does to its section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gesture {
    /// Move the section.
    Move,
    /// Resize the section from the edges given.
    Resize(Edges),
}

/// The eight resize handles, each at a side or corner, as fractions of the
/// section's width and height, with the edges it moves.
const HANDLES: [(f32, f32, Edges); 8] = [
    (0.0, 0.0, Edges { left: true, right: false, top: true, bottom: false }),
    (0.5, 0.0, Edges { left: false, right: false, top: true, bottom: false }),
    (1.0, 0.0, Edges { left: false, right: true, top: true, bottom: false }),
    (1.0, 0.5, Edges { left: false, right: true, top: false, bottom: false }),
    (1.0, 1.0, Edges { left: false, right: true, top: false, bottom: true }),
    (0.5, 1.0, Edges { left: false, right: false, top: false, bottom: true }),
    (0.0, 1.0, Edges { left: true, right: false, top: false, bottom: true }),
    (0.0, 0.5, Edges { left: true, right: false, top: false, bottom: false }),
];

/// A drag in progress: the section, what it does, where the pointer began, and
/// the section's rectangle at that moment. Every position is worked out from
/// these, so the draft never drifts from the pointer.
#[derive(Clone, Debug)]
struct Drag {
    id: u16,
    gesture: Gesture,
    start: Point<Pixels>,
    origin: Rect,
}

/// The designer's state.
pub(crate) struct SwitcherDesigner {
    draft: SwitcherLayout,
    /// The selected section.
    selected: Option<u16>,
    /// The selected cell of the selected list, as `(col, row)`.
    selected_cell: Option<(u8, u8)>,
    drag: Option<Drag>,
    /// Layouts before each finished edit, newest last.
    history: Vec<SwitcherLayout>,
    /// Layouts undone and waiting to be redone, newest last.
    future: Vec<SwitcherLayout>,
    installed: Vec<Installed>,
    _state_obs: Subscription,
    _discovery: Task<()>,
}

/// The width the inspector and the page margins take beside the canvas, in
/// pixels. The canvas is drawn no wider than what is left.
const PANE_CHROME: f32 = 600.0;

/// The scale the canvas is drawn at: the layout's own size, capped at 80% of
/// the display's usable area, and no wider than the space beside the inspector.
fn scale_for(window: &Window, cx: &App, canvas: Canvas) -> f32 {
    let room = (f32::from(window.viewport_size().width) - PANE_CHROME).max(240.0);
    let by_pane = room / canvas.w.max(1) as f32;
    display_scale(window, cx, canvas).min(by_pane).min(1.0)
}

/// The scale the display's 80% cap allows, on its own. The warning reads this.
fn display_scale(window: &Window, cx: &App, canvas: Canvas) -> f32 {
    window
        .display(cx)
        .map(|display| {
            let usable = display.visible_bounds().size;
            fit(canvas, canvas_of(usable.width, usable.height)).scale
        })
        .unwrap_or(1.0)
}

/// A size in whole pixels, for the cap.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "display sizes are small positive pixel counts; truncation to whole pixels is intended"
)]
fn canvas_of(width: Pixels, height: Pixels) -> Canvas {
    Canvas {
        w: f32::from(width).max(1.0) as u32,
        h: f32::from(height).max(1.0) as u32,
    }
}

/// `value` moved by `by`, never below zero.
fn shifted(value: u32, by: i64) -> u32 {
    u32::try_from((i64::from(value) + by).max(0)).unwrap_or(u32::MAX)
}

/// The name shown on a section: the user's name for a list, the built-in name
/// for the automatic kinds.
fn label_of(section: &Section) -> String {
    if !section.name.is_empty() {
        return section.name.clone();
    }
    match section.kind {
        SectionKind::Windows => tr!("app_switcher.windows").to_string(),
        SectionKind::Recent => tr!("app_switcher.recent").to_string(),
        SectionKind::MostUsed => tr!("app_switcher.most_used").to_string(),
        SectionKind::List => tr!("app_switcher.designer_list_name").to_string(),
    }
}

/// The name tag of a section. The selected one also carries its position and
/// size, so the numbers are read where the section is.
fn tag_of(section: &Section, selected: bool) -> String {
    let name = label_of(section);
    if selected {
        let r = section.rect;
        format!("{name}   {}, {}  ·  {}×{}", r.x, r.y, r.w, r.h)
    } else {
        name
    }
}

/// Write a ban or its removal to `layout`: per section when `scope` names one,
/// globally otherwise.
fn set_ban(layout: &mut SwitcherLayout, scope: Option<u16>, app: &str, banned: bool) -> bool {
    match scope {
        Some(id) => layout.set_blocked(id, app, banned),
        None => layout.set_never_show(app, banned),
    }
}

impl SwitcherDesigner {
    /// The designer, starting from the layout the switcher uses now.
    pub(crate) fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = AppState::try_read(cx).map_or_else(SwitcherLayout::default, |state| {
            let settings = state.app_settings();
            SwitcherLayout::resolve(
                &settings.switcher_layout,
                &settings.pinned_apps,
                &settings.app_switcher_rules,
            )
        });
        let state_obs = AppState::repaint_on(cx, |event| {
            matches!(event, StateEvent::SettingsChanged | StateEvent::AgentChanged)
        });
        let discovery = cx.spawn(async move |panel, cx| {
            let installed = discover_installed(cx).await;
            panel
                .update(cx, |panel, cx| {
                    panel.installed = installed;
                    cx.notify();
                })
                .ok();
        });
        Self {
            draft,
            selected: None,
            selected_cell: None,
            drag: None,
            history: Vec::new(),
            future: Vec::new(),
            installed: Vec::new(),
            _state_obs: state_obs,
            _discovery: discovery,
        }
    }

    /// Apply `change` to the draft. A change that is refused, or that alters
    /// nothing, leaves no trace; one that is kept is an undo step, clears the
    /// redo steps, and saves.
    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut SwitcherLayout) -> bool) {
        let before = self.draft.clone();
        if change(&mut self.draft) && self.draft != before {
            self.history.push(before);
            self.future.clear();
            self.save(cx);
        } else {
            self.draft = before;
        }
        cx.notify();
    }

    /// Write the draft to the config.
    fn save(&self, cx: &mut Context<Self>) {
        let layout = self.draft.clone();
        AppState::apply(cx, |state| state.commit_switcher_layout(layout));
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(previous) = self.history.pop() {
            self.future.push(std::mem::replace(&mut self.draft, previous));
            self.save(cx);
            cx.notify();
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.future.pop() {
            self.history.push(std::mem::replace(&mut self.draft, next));
            self.save(cx);
            cx.notify();
        }
    }

    fn begin_drag(
        &mut self,
        id: u16,
        gesture: Gesture,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(section) = self.draft.section(id) else {
            return;
        };
        if self.selected != Some(id) {
            self.selected_cell = None;
        }
        self.selected = Some(id);
        self.drag = Some(Drag {
            id,
            gesture,
            start: position,
            origin: section.rect,
        });
        cx.notify();
    }

    /// Select cell `at` of list `id`.
    fn select_cell(&mut self, id: u16, at: (u8, u8), cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.selected_cell = Some(at);
        cx.notify();
    }

    /// Move or resize the dragged section to where the pointer is now. Each
    /// position is refused if it would overlap or leave the canvas, so the
    /// section stops at its last good place.
    fn drag_to(&mut self, position: Point<Pixels>, scale: f32, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.clone() else {
            return;
        };
        let dx = ((f32::from(position.x) - f32::from(drag.start.x)) / scale).round() as i64;
        let dy = ((f32::from(position.y) - f32::from(drag.start.y)) / scale).round() as i64;
        let o = drag.origin;
        let rect = match drag.gesture {
            Gesture::Move => Rect {
                x: shifted(o.x, dx),
                y: shifted(o.y, dy),
                ..o
            },
            Gesture::Resize(edges) => {
                let (x, w) = if edges.left {
                    (shifted(o.x, dx), shifted(o.w, -dx))
                } else if edges.right {
                    (o.x, shifted(o.w, dx))
                } else {
                    (o.x, o.w)
                };
                let (y, h) = if edges.top {
                    (shifted(o.y, dy), shifted(o.h, -dy))
                } else if edges.bottom {
                    (o.y, shifted(o.h, dy))
                } else {
                    (o.y, o.h)
                };
                Rect { x, y, w, h }
            }
        };
        if self.draft.try_set_rect(drag.id, rect) {
            cx.notify();
        }
    }

    /// End the drag: a moved section is one undo step, saved once.
    fn end_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        let moved = self
            .draft
            .section(drag.id)
            .is_some_and(|section| section.rect != drag.origin);
        if moved {
            let mut before = self.draft.clone();
            if let Some(section) = before.sections.iter_mut().find(|s| s.id == drag.id) {
                section.rect = drag.origin;
            }
            self.history.push(before);
            self.future.clear();
            self.save(cx);
        }
        cx.notify();
    }

    /// The name of an installed app, or its identifier when it is not listed.
    fn app_name(&self, id: &str) -> String {
        self.installed
            .iter()
            .find(|app| app.id == id)
            .map_or_else(|| id.to_owned(), |app| app.name.clone())
    }

    /// What a placed item is called in the inspector and on the canvas.
    fn item_name(&self, item: &CellItem) -> String {
        match item {
            CellItem::App(id) => self.app_name(id),
            CellItem::Action(entry) => entry.custom_label().unwrap_or("—").to_owned(),
        }
    }

    /// The row of ban chips for `scope`: one chip per banned app that removes
    /// it when clicked, then a chip per installed app that adds it.
    fn ban_chips(&self, cx: &mut Context<Self>, scope: Option<u16>, banned: &[String]) -> AnyElement {
        let removes: Vec<_> = banned
            .iter()
            .map(|app| {
                let name = self.app_name(app);
                let app = app.clone();
                Button::new(SharedString::from(format!("ban-{scope:?}-{app}")))
                    .small()
                    .ghost()
                    .label(format!("{name} ×"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let app = app.clone();
                        this.edit(cx, |layout| set_ban(layout, scope, &app, false));
                    }))
            })
            .collect();
        let adds: Vec<_> = self
            .installed
            .iter()
            .filter(|app| !banned.iter().any(|b| *b == app.id))
            .take(APP_CHOICES)
            .map(|app| {
                let app_id = app.id.clone();
                Button::new(SharedString::from(format!("ban-add-{scope:?}-{}", app.id)))
                    .small()
                    .ghost()
                    .label(format!("+ {}", app.name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let app_id = app_id.clone();
                        this.edit(cx, |layout| set_ban(layout, scope, &app_id, true));
                    }))
            })
            .collect();
        v_flex()
            .gap_2()
            .child(h_flex().gap_1().flex_wrap().children(removes))
            .child(h_flex().gap_1().flex_wrap().children(adds))
            .into_any_element()
    }

    /// The inspector: the selected section, its selected cell, or the overlay's
    /// own settings when nothing is selected.
    fn inspector(&self, cx: &mut Context<Self>) -> AnyElement {
        let pal = theme::palette(cx);
        let Some(section) = self.selected.and_then(|id| self.draft.section(id)).cloned() else {
            return v_flex()
                .gap_3()
                .child(div().text_body().text_color(pal.text_muted).child(tr!("app_switcher.designer_no_selection")))
                .child(div().text_body().text_color(pal.text_primary).child(tr!("app_switcher.never_show")))
                .child(self.ban_chips(cx, None, &self.draft.never_show.clone()))
                .into_any_element();
        };
        let id = section.id;
        let grid = section.grid;
        let is_list = section.kind == SectionKind::List;
        let title = div()
            .text_body()
            .text_color(pal.text_primary)
            .child(SharedString::from(label_of(&section)));
        let header = h_flex()
            .gap_2()
            .child(
                Button::new(SharedString::from(format!("designer-shown-{id}")))
                    .small()
                    .ghost()
                    .label(tr!("app_switcher.designer_shown"))
                    .selected(section.enabled)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = !this.draft.section(id).is_some_and(|s| s.enabled);
                        this.edit(cx, |layout| layout.set_enabled(id, next));
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("designer-clear-{id}")))
                    .small()
                    .ghost()
                    .label(tr!("app_switcher.designer_clear"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.selected = None;
                        this.selected_cell = None;
                        cx.notify();
                    })),
            )
            .when(is_list, |row| {
                row.child(
                    Button::new(SharedString::from(format!("designer-delete-{id}")))
                        .small()
                        .ghost()
                        .label(tr!("app_switcher.designer_delete"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(cx, |layout| layout.remove_section(id));
                            this.selected = None;
                            this.selected_cell = None;
                        })),
                )
            });
        let steppers = v_flex()
            .gap_2()
            .child(stepper(
                pal,
                tr!("app_switcher.designer_columns").to_string(),
                grid.cols.into(),
                ("cols", id),
                cx,
                move |this, cx, next| {
                    this.edit(cx, |layout| {
                        let rows = layout.section(id).map_or(1, |s| s.grid.rows);
                        let gap = layout.section(id).map_or(8, |s| s.grid.gap);
                        u8::try_from(next).is_ok_and(|cols| layout.set_grid(id, cols, rows, gap))
                    });
                },
            ))
            .child(stepper(
                pal,
                tr!("app_switcher.designer_rows").to_string(),
                grid.rows.into(),
                ("rows", id),
                cx,
                move |this, cx, next| {
                    this.edit(cx, |layout| {
                        let cols = layout.section(id).map_or(1, |s| s.grid.cols);
                        let gap = layout.section(id).map_or(8, |s| s.grid.gap);
                        u8::try_from(next).is_ok_and(|rows| layout.set_grid(id, cols, rows, gap))
                    });
                },
            ))
            .child(stepper(
                pal,
                tr!("app_switcher.designer_gap").to_string(),
                grid.gap,
                ("gap", id),
                cx,
                move |this, cx, next| {
                    this.edit(cx, |layout| {
                        let cols = layout.section(id).map_or(1, |s| s.grid.cols);
                        let rows = layout.section(id).map_or(1, |s| s.grid.rows);
                        layout.set_grid(id, cols, rows, next)
                    });
                },
            ));
        let body = v_flex()
            .gap_3()
            .child(title)
            .child(header)
            .child(steppers);
        if is_list {
            body.child(self.cell_panel(cx, &section)).into_any_element()
        } else {
            body.child(div().text_body().text_color(pal.text_primary).child(tr!("app_switcher.designer_hide_here")))
                .child(self.ban_chips(cx, Some(id), &section.block.clone()))
                .into_any_element()
        }
    }

    /// The selected cell of a list: its item with a remove button, or the apps
    /// that can be placed in it.
    fn cell_panel(&self, cx: &mut Context<Self>, section: &Section) -> AnyElement {
        let pal = theme::palette(cx);
        let id = section.id;
        let Some(at) = self.selected_cell else {
            return div()
                .text_body()
                .text_color(pal.text_muted)
                .child(tr!("app_switcher.designer_add_app"))
                .into_any_element();
        };
        let (col, row) = (at.0, at.1);
        let title = tr!("app_switcher.designer_cell_item", col => col + 1, row => row + 1).to_string();
        let placed = section.cells.iter().find(|cell| cell.at == at);
        match placed {
            Some(cell) => {
                let name = self.item_name(&cell.item);
                v_flex()
                    .gap_2()
                    .child(div().text_body().text_color(pal.text_muted).child(title))
                    .child(div().text_body().text_color(pal.text_primary).child(name))
                    .child(
                        Button::new(SharedString::from(format!("designer-remove-cell-{id}")))
                            .small()
                            .ghost()
                            .label(tr!("app_switcher.designer_remove_cell"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit(cx, |layout| layout.remove_item_at(id, at));
                            })),
                    )
                    .into_any_element()
            }
            None => {
                let placed_apps: Vec<&str> = section
                    .cells
                    .iter()
                    .filter_map(|cell| match &cell.item {
                        CellItem::App(app) => Some(app.as_str()),
                        CellItem::Action(_) => None,
                    })
                    .collect();
                let choices: Vec<_> = self
                    .installed
                    .iter()
                    .filter(|app| !placed_apps.contains(&app.id.as_str()))
                    .take(APP_CHOICES)
                    .map(|app| {
                        let app_id = app.id.clone();
                        Button::new(SharedString::from(format!("designer-place-{id}-{}", app.id)))
                            .small()
                            .ghost()
                            .label(app.name.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let app_id = app_id.clone();
                                this.edit(cx, |layout| {
                                    layout.place_item_at(id, at, CellItem::App(app_id))
                                });
                            }))
                    })
                    .collect();
                v_flex()
                    .gap_2()
                    .child(div().text_body().text_color(pal.text_muted).child(title))
                    .child(h_flex().gap_1().flex_wrap().children(choices))
                    .into_any_element()
            }
        }
    }

    /// The overlay size controls and the cap warning.
    fn size_controls(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pal = theme::palette(cx);
        let canvas = self.draft.canvas;
        let scale = display_scale(window, cx, canvas);
        let warning = (scale < 1.0).then(|| {
            let percent = (scale * 100.0).round() as u32;
            tr!("app_switcher.designer_cap_warning", percent => percent).to_string()
        });
        v_flex()
            .gap_2()
            .child(div().text_body().text_color(pal.text_muted).child(tr!("app_switcher.designer_size")))
            .child(stepper(
                pal,
                tr!("app_switcher.designer_width").to_string(),
                canvas.w,
                ("canvas-w", 0),
                cx,
                |this, cx, next| {
                    this.edit(cx, |layout| {
                        let h = layout.canvas.h;
                        layout.set_canvas(next, h)
                    });
                },
            ))
            .child(stepper(
                pal,
                tr!("app_switcher.designer_height").to_string(),
                canvas.h,
                ("canvas-h", 0),
                cx,
                |this, cx, next| {
                    this.edit(cx, |layout| {
                        let w = layout.canvas.w;
                        layout.set_canvas(w, next)
                    });
                },
            ))
            .when_some(warning, |column, text| {
                column.child(div().text_body().text_color(cx.theme().warning).child(text))
            })
    }
}

/// A labelled number with − and + buttons. `apply` gets the new value, one
/// step away, as a plain number.
fn stepper<F>(
    pal: theme::Palette,
    label: String,
    value: u32,
    key: (&'static str, u16),
    cx: &mut Context<SwitcherDesigner>,
    apply: F,
) -> impl IntoElement + use<F>
where
    F: Fn(&mut SwitcherDesigner, &mut Context<SwitcherDesigner>, u32) + Clone + 'static,
{
    let down = apply.clone();
    let up = apply;
    let step = if key.0.starts_with("canvas") { SIZE_STEP } else { 1 };
    h_flex()
        .gap_2()
        .items_center()
        .child(div().w(px(96.0)).text_body().text_color(pal.text_primary).child(label))
        .child(
            Button::new(SharedString::from(format!("{}-{}-minus", key.0, key.1)))
                .small()
                .ghost()
                .label("−")
                .on_click(cx.listener(move |this, _, _, cx| {
                    down(this, cx, value.saturating_sub(step));
                })),
        )
        .child(div().w(px(56.0)).text_body().text_color(pal.text_primary).child(value.to_string()))
        .child(
            Button::new(SharedString::from(format!("{}-{}-plus", key.0, key.1)))
                .small()
                .ghost()
                .label("+")
                .on_click(cx.listener(move |this, _, _, cx| {
                    up(this, cx, value.saturating_add(step));
                })),
        )
}

/// The eight handles of a selected section, each in a larger hit area.
fn handles(
    cx: &mut Context<SwitcherDesigner>,
    id: u16,
    rect: Rect,
    scale: f32,
) -> Vec<AnyElement> {
    let (w, h) = (rect.w as f32 * scale, rect.h as f32 * scale);
    HANDLES
        .into_iter()
        .map(|(fx, fy, edges)| {
            let (cx_px, cy_px) = (w * fx, h * fy);
            div()
                .absolute()
                .left(px(cx_px - HANDLE_HIT / 2.0))
                .top(px(cy_px - HANDLE_HIT / 2.0))
                .w(px(HANDLE_HIT))
                .h(px(HANDLE_HIT))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.begin_drag(id, Gesture::Resize(edges), event.position, cx);
                        cx.stop_propagation();
                    }),
                )
                .child(
                    div()
                        .w(px(HANDLE))
                        .h(px(HANDLE))
                        .rounded(px(2.0))
                        .border_1()
                        .border_color(theme::accent())
                        .bg(cx.theme().background),
                )
                .into_any_element()
        })
        .collect()
}

impl Render for SwitcherDesigner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = theme::palette(cx);
        let scale = scale_for(window, cx, self.draft.canvas);
        let preview = self
            .draft
            .view(&[], &SwitcherRows::default(), BTreeMap::new());
        let canvas = self.draft.canvas;
        let accent = theme::accent();
        let mut layers: Vec<AnyElement> = Vec::new();
        for section in self.draft.sections.iter().filter(|section| section.enabled) {
            let id = section.id;
            let selected = self.selected == Some(id);
            let at = |v: u32| px(v as f32 * scale);
            let tag_color = if selected { accent } else { pal.text_muted };
            let mut layer = div()
                .absolute()
                .left(at(section.rect.x))
                .top(at(section.rect.y))
                .w(at(section.rect.w))
                .h(at(section.rect.h))
                .border_2()
                .border_color(if selected { accent } else { gpui::transparent_black() })
                .rounded(px(12.0 * scale))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.begin_drag(id, Gesture::Move, event.position, cx);
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .top(px(-(TAG_ROOM - 6.0)))
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(pal.panel)
                        .text_size(px(11.0))
                        .text_color(tag_color)
                        .child(SharedString::from(tag_of(section, selected))),
                );
            if section.kind == SectionKind::List {
                for row in 0..section.grid.rows {
                    for col in 0..section.grid.cols {
                        let Some(rect) = section.cell_rect(col, row) else {
                            continue;
                        };
                        let cell_selected = selected && self.selected_cell == Some((col, row));
                        layer = layer.child(
                            div()
                                .absolute()
                                .left(at(rect.x - section.rect.x))
                                .top(at(rect.y - section.rect.y))
                                .w(at(rect.w))
                                .h(at(rect.h))
                                .rounded(px(8.0 * scale))
                                .border_2()
                                .border_color(if cell_selected {
                                    accent
                                } else {
                                    gpui::transparent_black()
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                        this.select_cell(id, (col, row), cx);
                                        this.begin_drag(id, Gesture::Move, event.position, cx);
                                    }),
                                ),
                        );
                    }
                }
            }
            if selected {
                layer = layer.children(handles(cx, id, section.rect, scale));
            }
            layers.push(layer.into_any_element());
        }
        let inspector = self.inspector(cx);
        let size = self.size_controls(window, cx);
        let lists = self
            .draft
            .sections
            .iter()
            .filter(|s| s.kind == SectionKind::List)
            .count();
        let has_room = lists < MAX_LISTS && self.draft.sections.len() < MAX_SECTIONS;
        let canvas_w = px(canvas.w as f32 * scale);
        let canvas_h = px(canvas.h as f32 * scale);
        let capped = display_scale(window, cx, canvas) < 1.0;
        let frame = if capped { cx.theme().warning } else { gpui::transparent_black() };
        v_flex()
            .gap_4()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("designer-undo")
                            .small()
                            .ghost()
                            .label(tr!("app_switcher.undo"))
                            .disabled(self.history.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                    )
                    .child(
                        Button::new("designer-redo")
                            .small()
                            .ghost()
                            .label(tr!("app_switcher.designer_redo"))
                            .disabled(self.future.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
                    )
                    .child(
                        div()
                            .text_body()
                            .text_color(pal.text_muted)
                            .child(tr!("app_switcher.designer_lists", count => lists, max => MAX_LISTS).to_string()),
                    )
                    .when(has_room, |row| {
                        row.child(
                            Button::new("designer-add-list")
                                .small()
                                .ghost()
                                .label(tr!("app_switcher.designer_add_list"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let mut added = None;
                                    this.edit(cx, |layout| {
                                        added = layout.add_list_section();
                                        added.is_some()
                                    });
                                    this.selected = added;
                                    this.selected_cell = None;
                                })),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_6()
                    .items_start()
                    .child(
                        div()
                            .pt(px(TAG_ROOM))
                            .flex_none()
                            .child(
                                div()
                                    .relative()
                                    .w(canvas_w)
                                    .h(canvas_h)
                                    .border_1()
                                    .border_color(frame)
                                    .child(canvas_card(&preview, scale))
                                    .children(layers)
                                    .on_mouse_move(cx.listener(
                                        move |this, event: &MouseMoveEvent, window, cx| {
                                            let scale = scale_for(window, cx, this.draft.canvas);
                                            this.drag_to(event.position, scale, cx);
                                        },
                                    ))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_drag(cx)),
                                    )
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_drag(cx)),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_4()
                            .w(px(340.0))
                            .flex_none()
                            .child(inspector)
                            .child(size),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_canvas_size_is_whole_pixels() {
        let c = canvas_of(px(1280.4), px(800.9));
        assert_eq!((c.w, c.h), (1280, 800));
    }

    #[test]
    fn a_shift_never_goes_below_zero() {
        assert_eq!(shifted(8, -40), 0);
        assert_eq!(shifted(8, 16), 24);
    }

    #[test]
    fn every_handle_moves_at_least_one_edge() {
        for (_, _, edges) in HANDLES {
            assert!(edges.left || edges.right || edges.top || edges.bottom);
        }
    }
}
