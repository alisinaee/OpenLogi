# Plan: App Switcher Designer (rows on a pixel-cell grid)

Status: ready to implement. Written 2026-11-09 for an implementer model (Haiku).
Read this whole file before writing code. Do the phases **in order**. Do not stop
between phases to ask for confirmation; stop only if a "STOP IF" condition below
happens. After the last phase, rebuild and restart the app yourself (Phase 8).

## 0. What we are building (the user's words, decided)

The DPI button (bound to "App switcher") opens an overlay while held; moving the
mouse selects a tile and releasing activates it. Today's overlay is ugly and not
configurable. We build:

1. A **new window**, "App Switcher Designer", opened from a button on the device
   page's **Switcher** tab.
2. In the window's centre: the **real overlay**, drawn by the same code the
   overlay process uses, editable in place (Figma-like canvas).
3. A **right sidebar** with Apps, Actions (shortcuts, scripts) and an Inspector.
   Apps and actions are **dragged** onto the overlay.
4. The overlay is a vertical stack of **rows**. Each row is as wide as the overlay.
   A row's height is a whole number of grid cells.
5. Rows can be added, removed, reordered, enabled/disabled, renamed and resized.
6. Each row holds **tiles**. A tile is an app, a shortcut/action, or a script
   (scripts are actions: shell, AppleScript, workflow). Each tile has its own size
   in cells (w×h), so in one row a 2×2 tile can sit beside 1×1 tiles stacked two
   high.
7. The grid is a **pixel cell size** chosen from 5 presets:
   XS 32 px, S 40 px, M 48 px, L 64 px, XL 80 px.
8. **Automatic rows** (Open windows, Recent, Most used) stay. The agent fills them.
   The user sets the **size of each slot** (slot 1 can be 2×1, slots 2..n 1×1),
   and can turn on "fill the rest with 1×1".
9. Overlay size = columns × cell size (width) and the sum of row heights
   (height). If the overlay is larger than **80% of the usable screen** on either
   axis, the designer shows a warning and the overlay is scaled down to fit.
10. Bans: global "Never show" list, and per automatic row "Hide in this row".
11. Undo/redo, context menus, keyboard alternatives, autosave.

The visual reference is the user's Windows Manager app
(`~/Works/windows_manager/Sources/WindowsManagerApp/ProfileStudio/` and
`docs/PLAN-profile-maps.md` section B2): library | canvas | inspector,
grid snapping, 8 resize handles, undo, pointer-free alternatives.

### ASCII of the designer window

```
+----------------------------------------------------------------------------------------------+
| App Switcher Designer   Width [-] 10 cols [+]  Cell [XS|S|M|L|XL]  [Labels][Titles]          |
|                         544 x 300 px · 32% of screen (chip)      Saved ✓   [↶][↷]  [Reset]   |
|------------------------------------------------------------------------+---------------------|
|  · · · · · · · · · · · · · · · · · · · · · · · · · · · · · · · · · ·  | [Apps|Actions|Insp] |
|  · ⠿ 👁 ⋯  +---------------------------------------------------+ ·  ·  | [Search apps____]   |
|  ·          | WORK                                              | ·  ·  | Running             |
|  ·          | +-------+ +---+ +---+                             | ⇔  ·  |  ◉ Safari        ●  |
|  ·          | | Xcode | |Fig| |Sla|                             |    ·  |  ◉ Chrome        ●  |
|  ·          | |  2x2  | +---+ +---+                             |    ·  | Installed           |
|  ·          | |       | |Not| |Mai|                             |    ·  |  ◉ Calculator       |
|  ·          | +-------+ +---+ +---+                             |    ·  |  ◉ Maps             |
|  · ⠿ 👁 ⋯  | OPEN WINDOWS ⚡                                     |    ·  |---------------------|
|  ·          | [ slot1 2x1 ][s2][s3][s4][s5]                     |    ·  | Selected: Xcode     |
|  ·          +----------------------↕----------------------------+    ·  | Size [1x1][2x1][2x2]|
|  ·                      [ + Add row ▾ ]                                 | [Remove][Never show]|
+----------------------------------------------------------------------------------------------+
```

## 1. Ground truth about the repository (verified 2026-11-09)

- Branch `master`, HEAD `0819638f`. The working tree holds an **uncommitted earlier
  attempt** (about 50 files) that already wires a "canvas" through core → agent →
  IPC → overlay. **We build on it** (user decision). Its model is wrong ("free
  sections with a cols×rows grid"); we replace the model with rows and tiles, keep the plumbing.
- Earlier-attempt files you will change:
  - `crates/openlogi-core/src/switcher_layout.rs` (untracked, 1580 lines): model, validation,
    `fit`, `view()` → `CanvasView`, `CanvasSelection` (pointer selection), edit ops.
  - `crates/openlogi-ui/src/switcher_card.rs` (untracked): shared renderer,
    `canvas_card(view, scale)`; also the old `card()` for `SwitcherView`.
  - `crates/openlogi-overlay/src/app_switcher.rs`: draws `canvas_card`.
  - `crates/openlogi-agent-core/src/switcher.rs`: `SwitcherPort`, `ObservableSwitcher::snapshot()`
    builds the view from `openlogi_inject::open_windows()` + `inputs.usage.rows(..)`.
  - `crates/openlogi-agent-core/src/runtime/app_switcher.rs`: press/motion/release using `CanvasSelection`.
  - `crates/openlogi-agent-core/src/orchestrator.rs` ~line 2075: builds `SwitcherInputs`
    with `SwitcherLayout::resolve(stored, pinned, rules)`.
  - `crates/openlogi-ipc/src/ipc.rs`: `NoticeKind::AppCanvas { view: CanvasView }` (appended);
    `PROTOCOL_VERSION = 45` (last release has 44, so 45 is the unreleased bump — **join it,
    do not bump again**; extend its doc note).
  - `crates/openlogi-ipc/tests/wire_format.rs`: golden for `AppCanvas`.
  - `crates/openlogi-core/src/config/settings.rs`: `AppSettings.switcher_layout: SwitcherLayout`
    (`AppSettings` is `deny_unknown_fields`).
  - `crates/openlogi-desktop/src/state/settings.rs:484`: `commit_switcher_layout(layout)`
    (validates, persists, reloads agent).
  - `crates/openlogi-desktop/src/features/switcher_designer.rs` (untracked, 915 lines):
    the rejected in-page editor. **Will be deleted** and replaced by a window.
  - `crates/openlogi-desktop/src/app/detail.rs`: `switcher_tab(panels.app_switcher, cx)`
    embeds that editor on the device page. Will become a launcher card.
  - 24 locale files `crates/openlogi-ui/locales/*.toml` got `[app_switcher]` keys.
  - `DESKTOP_SWITCH_HOLD` was changed 800 ms → 200 ms in `ipc.rs` by an earlier DPI-hold fix.
    **Keep it.**
- Reusable pieces:
  - Window singleton registry: `crates/openlogi-desktop/src/windows.rs`
    (`WindowRegistry` fields, `open_or_focus`, `retitle_open` list at ~line 188).
    Precedent window: `crates/openlogi-desktop/src/windows/flow.rs` (`pub fn open`, `window_title`).
  - Drag and drop precedent: `crates/openlogi-desktop/src/windows/flow/arrangement.rs`
    lines ~325–430 (`.on_drag`, `.drag_over::<T>`, `.on_drop(cx.listener(..))`).
  - Installed apps: `crates/openlogi-desktop/src/windows/settings/pinned_apps.rs`
    (`Installed { name, id }`, `discover_installed(cx)`).
  - Action editor: `crates/openlogi-desktop/src/features/action_ring/editor.rs`
    (`action_library(slot, current, inputs…, pal)`, `PowerUserInputs`) — categories for
    shortcuts, type text, AppleScript, shell command, open app.
  - `ActionRingEntry` (`crates/openlogi-core/src/binding/action_ring.rs:159`) = action + optional
    icon + optional label. It is what a shortcut/script tile stores.
  - App icons: `crates/openlogi-inject/src/inject/macos/spaces/schema.rs`
    (`icon_file_name`, `render_icon(bundle_path, file)`, cache dir `data_dir()/desktop-icons`).
  - Desktop UI owners: `crates/openlogi-desktop/src/ui/components.rs`
    (`control_button`, `control_input`, `control_select`, `CONTROL_H` = 30), `ui/theme.rs` (`Palette`),
    `ui/number_entry.rs`, `ui/gallery.rs`.
- The running dev config `~/.config/openlogi-dev/config.toml` **contains a
  `switcher_layout` table in the old (sections) shape**. Phase 0 removes it, otherwise the app
  fails to load the config after the model changes.

## 2. Rules you must follow (from the repo's AGENTS.md files)

Read these before editing; they are short: `AGENTS.md`, `.agents/rules/rust.md`,
`.agents/rules/gui.md`, `.agents/rules/i18n.md`, `crates/openlogi-ipc/AGENTS.md`,
`crates/openlogi-desktop/AGENTS.md`, `.agents/rules/objc-ffi.md` (only if you touch macOS FFI),
and the skills `.agents/skills/gpui-kit/SKILL.md` + `.agents/skills/gpui-kit-design-guides/SKILL.md`
(read the Design Guides before building the window).

Key points:
- Desktop is a pure IPC client. Any data from the agent goes through a **new IPC method
  appended at the end** of the service trait.
- `openlogi-ui` is shared by desktop and overlay. The overlay must not depend on desktop.
- One owner per decision: geometry (tile rectangles, overlay size) is computed **only** in
  `openlogi-core::switcher_layout`. The renderer, the overlay, the agent's pointer and the designer's
  hit testing all consume that geometry; none recomputes it.
- No `unwrap`/`expect` outside tests. No `#[allow]` (use `#[expect(.., reason = "..")]`).
  rustdoc on every `pub` item. Casts: use `u32::from`, `try_from`, or one helper with one `expect`.
- No `bool` parameters for modes; use small enums.
- Conventional commits, `type(scope): lowercase imperative`. **No AI attribution lines.**
- All user-facing strings go through `tr!` with keys in `crates/openlogi-ui/locales/en.toml`
  and every other locale file (copy the English text into the others, as the existing
  `[app_switcher]` keys do).

## 3. The data model (Phase 1 replaces the sections model with this)

File: `crates/openlogi-core/src/switcher_layout.rs`. Delete `Rect`-based `Section`, `Grid`,
`Cell`, `SectionKind`, `grid_step`, `snap`, `snap_rect`, `clamp_inside`, `Hit`, `hit`,
`MAX_SECTIONS`, `MAX_COLS`, `MAX_ROWS`, `DEFAULT_GRID_STEP` and their tests. Keep and adapt
`Fit`/`fit`, `ViewEntry`, `CanvasView`, `CanvasSelection`, `POINTER_PX_PER_COUNT`,
`resolve`, `from_legacy`, `default_layout`, `is_default`.

```rust
/// The five grid cell sizes the user picks from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellSize { Xs, S, #[default] M, L, Xl }

impl CellSize {
    pub const ALL: [Self; 5] = [Self::Xs, Self::S, Self::M, Self::L, Self::Xl];
    /// Side of one cell in logical px: 32, 40, 48, 64, 80.
    pub const fn px(self) -> u32 { match self { Self::Xs => 32, Self::S => 40, Self::M => 48, Self::L => 64, Self::Xl => 80 } }
    /// Gap between cells in px: 4, 4, 6, 8, 8.
    pub const fn gap(self) -> u32 { match self { Self::Xs | Self::S => 4, Self::M => 6, Self::L | Self::Xl => 8 } }
    /// Short label shown in the segmented control: "XS", "S", "M", "L", "XL".
    pub const fn short(self) -> &'static str { .. }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowKind { Windows, Recent, MostUsed, List }
// keep `is_automatic()` (true for all but List)

/// What a tile holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TileContent {
    /// A slot an automatic row fills with its next entry.
    Slot,
    /// An app by identifier (bundle id on macOS).
    App(String),
    /// A shortcut, script or any other action the Actions Ring accepts.
    Action(ActionRingEntry),
}

/// A tile: position and size in cells inside its row, and its content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tile {
    /// Column of the left edge, 0-based.
    pub col: u8,
    /// Cell row of the top edge inside the row, 0-based.
    pub line: u8,
    /// Width in cells, `1..=MAX_TILE_SPAN`.
    pub w: u8,
    /// Height in cells, `1..=row.height`.
    pub h: u8,
    pub content: TileContent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    /// Stable id, unique in the layout (never reused within one layout).
    pub id: u16,
    pub kind: RowKind,
    /// Title for list rows. Empty for automatic rows (they use the localized name).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub enabled: bool,
    /// Height in cells, `1..=MAX_ROW_HEIGHT`.
    pub height: u8,
    /// Automatic rows only: fill the cells no tile covers with 1x1 slots.
    #[serde(default)]
    pub fill: bool,
    /// Automatic rows only: apps this row never shows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tiles: Vec<Tile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherLayout {
    pub cell: CellSize,
    /// Overlay width in cells, `MIN_COLUMNS..=MAX_COLUMNS`.
    pub columns: u8,
    /// Draw the name under each tile's icon.
    pub labels: Labels,          // enum Labels { Shown, Hidden }
    /// Draw each row's title above it.
    pub titles: Titles,          // enum Titles { Shown, Hidden }
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub never_show: Vec<String>,
    pub rows: Vec<Row>,
}
```

Limits (pub consts): `MIN_COLUMNS = 4`, `MAX_COLUMNS = 24`, `MAX_ROW_HEIGHT = 6`,
`MAX_TILE_SPAN = 6`, `MAX_ROWS = 8`, `MAX_LISTS = 5`, `MAX_TILES = 160`,
`MAX_USABLE_SHARE = 0.8` (keep). Geometry consts: `PAD = 14`, `ROW_GAP = 10`,
`TITLE_H = 18`.

Labels/Titles: small enums with `Shown` default (no bools, per rust.md).

`LayoutError` (thiserror) variants: `TooManyRows`, `TooManyLists`, `DuplicateRowId`,
`Columns`, `RowHeight`, `TileSpan`, `TileOutsideRow`, `TileOverlap`, `SlotInList`,
`ItemInAutomaticRow`, `DuplicateAutomaticKind` (each automatic kind at most once),
`TooManyTiles`. `validate()` checks all of them.

### 3.1 The single geometry owner

```rust
/// Logical-pixel rectangle (top-left origin).
pub struct Rect { pub x: u32, pub y: u32, pub w: u32, pub h: u32 }  // keep `contains`, `overlaps`

/// Which rows the geometry lays out.
pub enum RowFilter { Enabled, All }

pub struct RowGeometry {
    pub id: u16,
    /// Title band, when titles are shown.
    pub title: Option<Rect>,
    /// The row's cell area.
    pub body: Rect,
    /// One rect per *effective* tile, in the same order as `effective_tiles(row)`.
    pub tiles: Vec<Rect>,
}

pub struct Geometry { pub w: u32, pub h: u32, pub rows: Vec<RowGeometry> }

impl SwitcherLayout {
    /// Width: PAD*2 + columns*cell + (columns-1)*gap.
    /// Rows stacked top-down: [title TITLE_H + 4 if titles shown] + body
    /// (height*cell + (height-1)*gap), ROW_GAP between rows, PAD around.
    /// Tile rect: x = body.x + col*(cell+gap), w = w*cell + (w-1)*gap; same for y/h.
    pub fn geometry(&self, filter: RowFilter) -> Geometry;

    /// The tiles a row really shows: its own tiles, then (automatic row with
    /// `fill`) 1x1 slots in every free cell, row-major. Lists return their tiles.
    pub fn effective_tiles(&self, row: &Row) -> Vec<Tile>;

    /// Cell `(col, line)` under a point inside `row`'s body, or None in a gap/outside.
    pub fn cell_at(&self, geometry: &Geometry, row_id: u16, x: u32, y: u32) -> Option<(u8, u8)>;
}
```

Order of slot filling in automatic rows: sort effective tiles by `(line, col)`;
entry 0 goes to the first slot, and so on. Extra entries are dropped. Unfilled slots are not drawn
in the overlay (they are drawn as dashed placeholders in the designer only).

### 3.2 View (sent to the overlay and drawn in the designer)

Replace `ViewSection`/`ViewCell` with:

```rust
pub struct ViewTile { pub rect: Rect, pub entry: ViewEntry }          // filled tiles only
pub struct ViewRow  { pub id: u16, pub kind: RowKind, pub name: String,
                      pub title: Option<Rect>, pub body: Rect, pub tiles: Vec<ViewTile> }
pub struct CanvasView {
    pub w: u32, pub h: u32, pub cell: CellSize, pub labels: Labels,
    pub rows: Vec<ViewRow>,
    pub icons: BTreeMap<String, String>,
    /// The selected tile as (row id, index into that row's `tiles`).
    pub cursor: Option<(u16, u16)>,
}
```

`SwitcherLayout::view(&self, sources: &SwitcherSources) -> CanvasView` (enabled rows only,
bans applied: `never_show` everywhere, `block` per automatic row). Lists resolve
`App(id)` to `ViewEntry::App(RowApp)` (running state from `sources.rows`/windows; unknown →
not running, display name = id until the icon/name is known) and `Action` to `ViewEntry::Action`.

New serde type (it rides the IPC wire in Phase 4):

```rust
/// Everything the agent knows that a switcher view is filled from.
pub struct SwitcherSources {
    pub windows: Vec<SwitcherWindow>,
    pub rows: SwitcherRows,
    pub icons: BTreeMap<String, String>,   // app id -> PNG path
}
impl SwitcherSources {
    /// Fixed sample data for tests, the gallery, and the designer when the agent is unreachable.
    pub fn sample() -> Self;
}
```

`CanvasSelection` keeps its pointer logic but hit-tests `ViewTile.rect`s:
`open()` puts the pointer on the centre of the first tile; `motion(dx, dy)` moves the pointer
`POINTER_PX_PER_COUNT` px per count, clamped to `w`/`h`; over a gap the last selection is kept.

### 3.3 Edit operations (pure, all in core, all return `Result<(), LayoutError>` or `Option<u16>`)

Each op works on a clone, validates, and only then replaces `self` (so a failed edit
changes nothing). Implement on `SwitcherLayout`:

- `set_cell(CellSize)`, `set_columns(u8)` (tiles that would fall outside → error; the UI then shows a shake + tooltip).
- `set_labels(Labels)`, `set_titles(Titles)`.
- `add_row(RowKind) -> Result<u16, _>`: new id = max id + 1; lists get name "List N", height 1;
  automatic rows get `fill: true`, height 1. Appended at the end.
- `remove_row(id)`, `move_row(id, to_index)`, `set_row_enabled(id, bool-free: Visibility enum)`,
  `rename_row(id, String)` (lists only, trimmed, max 32 chars), `set_row_height(id, u8)`
  (shrinking fails if a tile would be cut), `set_row_fill(id, Fill)` (automatic only).
- `place(row_id, col, line, w, h, TileContent)` — new tile; validation decides.
- `place_first_free(row_id, TileContent) -> Result<(u8,u8), _>`: first free 1×1 cell, row-major
  (used by double-click/Enter in the sidebar).
- `move_tile(from_row, index, to_row, col, line)` (moving between rows allowed when the content
  kind fits the target row: Slot only into automatic rows, App/Action only into lists).
- `resize_tile(row_id, index, w, h)`, `remove_tile(row_id, index)`,
  `set_tile_content(row_id, index, TileContent)` (edit an action).
- `set_blocked(row_id, app, Membership)`, `set_never_show(app, Membership)`.

`default_layout()`: `cell M`, `columns 10`, labels/titles shown, rows:
1 Windows (height 1, fill), 2 List "Pinned" (height 1, empty), 3 Recent (fill), 4 MostUsed (fill).
`from_legacy(pinned, rules)`: default layout + pinned apps as 1×1 tiles in row 2 (first 10),
`never_show` and per-row `block`/`enabled` carried over (same as today's function).

Config key: rename the field in `AppSettings` to **`app_switcher_layout`**
(`#[serde(default, skip_serializing_if = "SwitcherLayout::is_default")]`) and update every
reference (`orchestrator.rs`, `state/settings.rs`, tests). Keep `pinned_apps` and
`app_switcher_rules` for `resolve`/`from_legacy`.

### 3.4 Core tests (in `switcher_layout.rs` test modules; replace the old ones)

Write at least these (behavioural, not mirroring the code):
- `cell_sizes_are_32_40_48_64_80`.
- `geometry_width_and_height_follow_cells_gaps_and_titles` (columns 10, cell M → w = 14*2 + 10*48 + 9*6 = 562).
- `a_2x2_tile_spans_two_cells_and_one_gap`.
- `titles_hidden_removes_title_bands`.
- `fill_adds_1x1_slots_only_in_free_cells` (with a 2×1 slot at (0,0) in a 1-high row of 4 → slots at cols 2,3).
- `automatic_entries_fill_slots_in_line_then_col_order`.
- `overlap_tile_outside_slot_in_list_item_in_auto_are_rejected` (one test per error is fine).
- `failed_edit_leaves_layout_unchanged`.
- `shrinking_row_or_columns_that_would_cut_a_tile_fails`.
- `move_tile_between_lists_and_reject_into_auto_row`.
- `never_show_and_block_remove_apps_from_view`.
- `selection_moves_across_mixed_size_tiles_and_keeps_last_over_gap`.
- `from_legacy_puts_pinned_apps_in_the_list_row`.
- `default_layout_validates` and `toml_round_trip` (serialize with `toml`, parse back, equal).

Run: `cargo test -p openlogi-core switcher_layout`.

## 4. Phases

Each phase ends with its check commands and one commit. When cargo is only in devenv,
prefix commands with `direnv exec .`.

### Phase 0 — Safety and clean start (≈5 min)

1. `git switch -c feat/app-switcher-designer`
2. Commit the earlier attempt as-is so it is never lost:
   `git add -A && git commit -m "feat(gui): checkpoint earlier app switcher canvas attempt"`
   (if the pre-commit hook fails, run `git commit --no-verify` **only for this checkpoint commit**
   and say so in the final report; it is a backup point, the final tree must pass the hooks).
3. Back up and clean the dev config:
   `cp ~/.config/openlogi-dev/config.toml ~/.config/openlogi-dev/config.toml.bak-designer`
   then delete the whole `[app_settings.switcher_layout]` table and all its sub-tables
   (`[[app_settings.switcher_layout.sections]]`, `...cells`, etc.) from
   `~/.config/openlogi-dev/config.toml`. Do the same in `~/.config/openlogi/config.toml` if the key is there.
   Check: `grep -n switcher_layout ~/.config/openlogi-dev/config.toml` prints nothing.

### Phase 1 — Core model (`openlogi-core`)

Implement section 3 in `crates/openlogi-core/src/switcher_layout.rs` and the config rename
in `crates/openlogi-core/src/config/settings.rs`. Keep the file's module doc updated
("rows of tiles on a pixel-cell grid"). If the file grows past ~1500 lines, split into
`switcher_layout.rs` + `switcher_layout/{geometry.rs, view.rs, edit.rs, tests.rs}`
(rust.md: `foo.rs` + sibling `foo/`, never `mod.rs`).

Check: `cargo test -p openlogi-core switcher_layout` and `cargo check -p openlogi-core`.
The other crates will not compile yet; that is expected until Phase 4.
Commit: `refactor(core): model the app switcher as rows of grid tiles`.

### Phase 2 — Shared renderer (`openlogi-ui/src/switcher_card.rs`)

Rewrite `canvas_card(view: &CanvasView, scale: f32) -> impl IntoElement` to draw from the
precomputed rects. **No layout math here** except multiplying by `scale`.

Visual spec (same in overlay and designer):
- Card: size `view.w × view.h` × scale, background HSLA(0,0,0.11,0.94), radius 18, 1 px border
  HSLA(0,0,1,0.08), drop shadow (GPUI `shadow_lg`).
- Row title (if `title` rect): 11 px, weight medium, uppercase, letter spacing, colour
  HSLA(0,0,0.62,1). Automatic rows show their localized name (caller passes the strings: add a
  `titles: &dyn Fn(&ViewRow) -> SharedString` parameter, because each binary localizes itself).
- Tile: absolute-positioned div at its rect, background HSLA(0,0,0.20,1), radius
  `min(10, side/5)`. Content centred: icon size = `clamp(min(w,h) * 0.55, 18, 64)` px; label
  (only when `labels == Shown` and tile height ≥ 40 px × scale) 11 px (13 px when tile ≥ 2 cells
  wide), single line, ellipsis. App not running: icon at 55% opacity, no dot; running: 4 px dot
  under the label.
- Action tile: background HSLA(150/360, 0.10, 0.19, 1); shows the action icon (existing
  `openlogi_ui` action icons via the ring's icon for the entry) and, for keyboard shortcuts, the
  key combo in monospace 10 px under the label (⌘⇧⌥⌃ glyphs).
  Script tile (shell/AppleScript/workflow): background HSLA(40/360, 0.10, 0.19, 1), small
  "sh"/"osa" badge in the top-right corner.
- Icon missing: rounded square with the first letter, colour from a hash of the app id
  (pick from 8 muted hues).
- Selected tile (`cursor`): 2 px outline HSLA(0.58, 0.75, 0.56, 1) with 1 px offset, background
  lightened to l=0.27, scale 1.04 (no animation needed).

Also export a function for the designer's *editing* layer to reuse the tile face:
`pub fn tile_face(entry: &ViewEntry, icons: &BTreeMap<String,String>, rect_px: Size<Pixels>, labels: Labels, selected: Selected) -> AnyElement`
(`Selected { Yes, No }` enum). `canvas_card` uses it too, so both stay identical.

Delete the old `card()`, `band()`, `entries()`, `filled_rows()`, `card_size()` if nothing
uses them after Phase 3 (grep first). Update the gallery entry if one exists
(`crates/openlogi-desktop/src/ui/gallery.rs`, search `switcher`), using `SwitcherSources::sample()`.

Check: `cargo check -p openlogi-ui`. Commit: `feat(ui): draw the switcher card from layout geometry`.

### Phase 3 — Overlay (`openlogi-overlay/src/app_switcher.rs`)

- `window_size(view, scale)` = `view.w × view.h × scale` (no other math).
- `scale_for(cx, view)` = `openlogi_core::switcher_layout::fit(..)` against the display's usable
  bounds (keep the existing call; adapt argument types to `(w, h)`).
- Pass the localized row titles closure to `canvas_card`
  (keys `app_switcher.windows`, `.recent`, `.most_used`; list rows use `row.name`).
- `split()` stays (it matches `NoticeKind::AppCanvas`).

Check: `cargo check -p openlogi-overlay`. Commit: `feat(overlay): show the row-and-tile app switcher`.

### Phase 4 — Agent, inject, IPC (data for the live preview)

1. **inject** (`crates/openlogi-inject/src/inject.rs` facade + macOS impl next to `schema.rs`):
   `pub fn app_icons(ids: &[String]) -> BTreeMap<String, String>` — for each bundle id, find
   the bundle path and reuse `icon_file_name` + `render_icon` + the `desktop-icons` cache dir
   (cached file reused; budget 400 ms per call, the rest rendered in background like
   `attach_icons` does). Finding the bundle path by id needs
   `NSWorkspace.URLForApplicationWithBundleIdentifier`: read `.agents/rules/objc-ffi.md` first
   and follow its contract and inventory (or, if the `appcatalog` crate already in the workspace
   exposes an application's path, use that instead — check `cargo tree -p openlogi-desktop | grep appcatalog`
   and its `Application` struct; prefer it, no new FFI). Linux/Windows: return an empty map
   (same function name in each platform file, per rust.md).
2. **agent-core** `switcher.rs`: add `ObservableSwitcher::sources(&self, extra_icon_ids: &[String]) -> SwitcherSources`
   containing exactly what `snapshot()` computes today before calling `view` (windows, rows,
   icons), plus icons for: every app in recent/most-used, every `App` tile in list rows, and
   `extra_icon_ids`. `snapshot()` becomes `inputs.layout.view(&self.sources(&[]))`.
   Update `NoSwitcherOverlay` and the test `RecordingPort` to the new `CanvasView` shape.
   `runtime/app_switcher.rs` should need only type renames (cursor is now `(u16, u16)`).
3. **ipc** `ipc.rs`: append at the **end** of the service trait:
   `async fn switcher_sources(icon_ids: Vec<String>) -> SwitcherSources;`
   Extend the `PROTOCOL_VERSION = 45` doc note with one line about it and about the new
   `CanvasView` shape. Do not change the number.
4. **agent** `crates/openlogi-agent/src/server.rs`: implement it by calling
   `ObservableSwitcher::sources` (find where the agent holds its `ObservableSwitcher`/observable state;
   run it on a blocking thread with `tokio::task::spawn_blocking` because icon rendering does file I/O).
   **Mock agent** `src/bin/mock_agent.rs`: return `SwitcherSources::sample()`.
5. **Goldens** `crates/openlogi-ipc/tests/wire_format.rs`: update the `AppCanvas` golden for the
   new `CanvasView` and add one for `SwitcherSources` (empty vectors/maps). Run the test, take the
   `left` value from the failure message as the new golden (that is the documented procedure).
6. `orchestrator.rs`: use `app_switcher_layout` in `SwitcherInputs`.

Check:
`cargo test -p openlogi-core switcher_layout`,
`cargo test -p openlogi-ipc`,
`cargo test -p openlogi-agent-core switcher`,
`cargo check -p openlogi-agent -p openlogi-overlay`.
Commit: `feat(ipc): serve switcher sources for the live designer preview`.

### Phase 5 — Desktop: state, window, entry point

1. `state/settings.rs`: `commit_switcher_layout` writes `app_switcher_layout` (keep the
   validate + unchanged-check + `persist_and_reload`).
2. Delete `crates/openlogi-desktop/src/features/switcher_designer.rs` and its `mod` line and every use
   (`app.rs` holds an `Entity<SwitcherDesigner>`; remove it).
3. New window module: `crates/openlogi-desktop/src/windows/switcher_designer.rs` with children in
   `windows/switcher_designer/`:
   - `model.rs` — `DesignerModel` (sans-I/O, unit-tested): `draft: SwitcherLayout`, `history: Vec<SwitcherLayout>` (cap 200),
     `future: Vec<SwitcherLayout>`, `selection: Selection { None, Row(u16), Tile(u16, u16) }`,
     `drag: Option<DragState>`. Methods: `apply(|layout| op) -> Result<(), LayoutError>` (pushes history on
     success, clears `future`), `undo()`, `redo()`, `select(..)`, `begin_resize/update_resize/end_resize`
     (one history entry per finished gesture, not per mouse move).
   - `toolbar.rs`, `stage.rs` (canvas + editing layer), `sidebar.rs` (tabs Apps/Actions/Inspector),
     `inspector.rs`, `sources.rs` (IPC polling), `tests.rs`.
   - `switcher_designer.rs` holds `SwitcherDesignerView` (the root entity) and
     `pub fn open(cx: &mut App)` + `pub(crate) fn window_title() -> SharedString { tr!("switcher_designer.title") }`,
     modelled exactly on `windows/flow.rs`. Preferred size **1240 × 780**, floor **980 × 640**.
4. `windows.rs`: add `pub mod switcher_designer;`, a `switcher_designer: Option<WindowHandle<Root>>`
   field on `WindowRegistry`, and an entry in the `retitle_open` list.
5. Device page entry (`app/detail.rs`, `switcher_tab`): replace the embedded editor with a
   card: title `tr!("app_switcher.layout_title")`, one-line description, a live thumbnail
   (`canvas_card(&layout.view(&SwitcherSources::sample_or_last()), 0.35)` — use the last sources the
   designer fetched if any, else sample) and a primary button **"Design overlay…"**
   (`tr!("switcher_designer.open")`) that calls `windows::switcher_designer::open(cx)`.
   The layout is app-wide, so add a muted note under the button: `tr!("switcher_designer.applies_to_all")`
   ("Applies to every device with an App switcher button").

Check: `cargo check -p openlogi-desktop`. Commit: `feat(gui): open the app switcher designer in its own window`.

### Phase 6 — Desktop: the designer's UI and interactions

Use desktop `Palette` colours (`crate::ui::theme`), `control_button`/`control_input`/`control_select`,
gpui-component `Button`, `Switch`, `Tooltip`, `ContextMenu`/`PopupMenu`, `Tab`/`TabBar`, `Input`.
Follow gpui-kit-design-guides: 8-px spacing scale, one accent colour, clear hover/pressed/selected
states, no text below 11 px, every icon button has a tooltip.

**Layout**: `v_flex` → toolbar (height 52, bottom border) + `h_flex` body: stage (flex 1) +
sidebar (width 320, left border).

**Toolbar** (left → right, 8 px gaps, vertically centred):
- Window title text (semibold).
- "Width" label + number entry with −/+ (columns, `MIN_COLUMNS..=MAX_COLUMNS`).
- "Cell" segmented control with 5 buttons XS S M L XL (selected = accent fill). Tooltip shows px.
- Toggle buttons "Labels" and "Titles".
- Size readout chip: "562 × 296 px · 31% of screen". Colour: normal ≤ 70%, warning 70–80%,
  danger > 80% with tooltip `switcher_designer.too_big` ("Bigger than 80% of the screen — the
  overlay will be scaled down to fit"). Percent = max(w/usable_w, h/usable_h) using the window's
  current display `visible_bounds()`.
- Spacer. "Saved ✓" / "Saving…" muted text. Undo, Redo icon buttons (disabled when empty).
  "Reset" (asks with a small confirm popover: "Reset to the default layout?" → Reset / Cancel).

**Stage**:
- Background: neutral (`pal.surface` slightly darker than the sidebar) with a dot grid: paint
  with GPUI `canvas(..)` — 1.5 px dots every 16 px, colour `pal.border` at 60%.
- The overlay is centred. Scale = min(1, available_w / (geometry.w + 120), available_h / (geometry.h + 120)).
  Draw `canvas_card(view, scale)` where `view = draft.view_for_designer(&sources)` (add this in
  core: like `view` but includes disabled rows and returns unfilled slots as
  `ViewEntry::EmptySlot` — or keep a separate list; implementer's choice, but keep it in core).
- **Editing layer** absolutely positioned over the card at the same scale (all rects from
  `draft.geometry(RowFilter::All)`):
  - Faint cell guides (1 px, 8% white) for every cell of every row body.
  - Disabled rows: 40% opacity and a "Hidden" pill at the right of the title.
  - Empty list row: dashed 1 px rounded border over the body + centred hint
    `switcher_designer.drop_here` ("Drag apps or actions here").
  - Unfilled automatic slots: dashed outline with the slot number (1, 2, 3…) in the corner.
  - Hover tile: 1 px accent outline. Selected tile: 2 px accent outline, 4 corner handles
    (8 px white squares, 16 px hit area), a size badge "2×2" above the top-right corner.
  - Row gutter, 28 px left of the card, aligned to each row's title/body top: drag handle icon
    (reorder), eye icon (enabled toggle), "⋯" menu (Rename, Height ▸ 1–6, Fill rest with 1×1 (auto rows),
    Duplicate (lists), Delete).
  - Row bottom-edge handle (full width, 6 px tall hit zone, `ns-resize` cursor): drag to change
    the row's height in cells (snap = round(dy / (cell+gap) / scale)).
  - Overlay right-edge handle (`ew-resize`): drag to change `columns`.
  - Below the card: "+ Add row" button with a menu: Custom list, Open windows, Recent, Most used
    (automatic kinds already present are disabled; Custom list disabled at `MAX_LISTS`).
- **Drag and drop** (follow `windows/flow/arrangement.rs`):
  - Drag payload types: `DraggedApp { id, name }`, `DraggedAction(ActionRingEntry)`,
    `DraggedTile { row: u16, index: u16, w: u8, h: u8 }`. Drag preview: the tile face at 1×1 (or the tile's
    size for `DraggedTile`) at 85% opacity.
  - While `cx.has_active_drag()`, render one drop-target div per cell of every row body
    (≤ 24 × 36 divs — fine). `drag_over` shows a ghost rectangle of the payload's size anchored at that
    cell: green (`pal.success` 30%) if `draft.clone().place/move_tile(..)` would succeed, red otherwise.
    `on_drop` applies the op through `DesignerModel::apply`. Dropping on a red cell does nothing
    (and shows a 1.5 s toast with the `LayoutError` message).
  - Apps/actions can only drop into list rows; tiles of automatic rows (slots) only into automatic rows.
- **Resize**: mouse down on a corner handle → `begin_resize`; window-level mouse move →
  `update_resize` computes w/h in whole cells from the pointer delta and previews it (valid = accent,
  invalid = red); mouse up → `end_resize` commits one history entry. Esc cancels.
- **Context menu** on a tile (right click): Size ▸ (1×1, 2×1, 1×2, 2×2, 3×1, 3×2, 4×2 — invalid ones disabled),
  Edit action… (actions), Replace app… (apps), Hide in this row (automatic rows), Never show (apps),
  Remove. On a row title: same items as the gutter "⋯" menu.
- **Keyboard** (when the stage has focus): Tab/Shift-Tab walk tiles, arrows move the selected tile by one cell,
  Shift+arrows resize, Delete/Backspace remove, ⌘Z / ⇧⌘Z undo/redo, ⌘D duplicate tile (lists), Esc deselect / cancel gesture.
- **Autosave**: after every successful `apply`/undo/redo, debounce 300 ms, then
  `AppState::commit_switcher_layout(draft.clone())`. The agent reloads config, so the real overlay changes
  immediately — the user can hold the DPI button to try it while the window is open.

**Sidebar** (tabs: Apps, Actions, Inspector; Inspector is auto-selected when something is selected):
- Apps tab: search input (filters by name and id, case-insensitive). Section "Running" (apps from
  `sources.windows`, deduplicated, with a green dot) then "Installed" (`discover_installed`). Each row
  36 px: 20 px icon (from `sources.icons`, else letter avatar), name, and a check mark if already placed in a list.
  Rows are draggable (`DraggedApp`). Double-click or Enter → `place_first_free` in the selected list row
  (or the first enabled list row). Request icons for visible installed apps via `switcher_sources(icon_ids)`
  in batches of 40 as the list scrolls (keep a `BTreeMap` cache in the view).
- Actions tab: a "Quick" grid of preset chips, each draggable as `DraggedAction`: Copy ⌘C, Paste ⌘V, Cut ⌘X,
  Undo ⌘Z, New tab ⌘T, Close tab ⌘W, Reopen tab ⇧⌘T, Screenshot ⇧⌘4, Lock screen ⌃⌘Q, Mission Control,
  Show desktop. Build these from the existing `Action` constructors the Actions Ring editor uses (search
  `editor.rs` for how a shortcut action is built). Below: "Custom…" — reuse `action_library` from
  `features/action_ring/editor.rs` (make it `pub(crate)` and replace its `ActionRingSlot` parameter with a
  callback `on_pick: impl Fn(ActionRingEntry, &mut Window, &mut App)`; update the ring editor call site).
  The picked custom action becomes a draggable chip at the top of the tab ("Your action — drag it onto the overlay"),
  and Enter places it in the first free cell of the selected list row. Script types (Shell, AppleScript, Workflow)
  are part of that library.
- Inspector tab:
  - Tile selected: big preview (tile face at 2× size), Size picker grid (buttons 1×1 … 4×3; invalid disabled),
    Label override input (actions and apps; empty = default), for actions an "Edit action…" button opening the
    `action_library` in a popover, Remove button, and "Never show this app" (apps).
  - Row selected: Name input (lists), kind (read-only text), Height stepper 1–6, Visible switch, "Fill the rest with
    1×1" switch (auto rows), "Hidden apps in this row" chip list with remove ×, plus an "Add app" searchable select
    (auto rows), Delete row (danger button).
  - Nothing selected: Overlay section (same Width/Cell/Labels/Titles controls as the toolbar) and the global
    "Never show" chip list with an "Add app" select.

**Live sources** (`sources.rs`): on window open, then every 2 s while the window is active,
call `switcher_sources(visible_icon_ids)` through the desktop IPC client
(`crate::services` — find how other windows call agent methods, e.g. `flow.rs`). If the call fails or the agent is
not connected, use `SwitcherSources::sample()` and show a muted "Sample data — agent not running" pill on the stage.

**Strings**: add every new key under `[switcher_designer]` (and reuse `[app_switcher]` names) in `en.toml`, then the
same English text in the 23 other locale files. Follow `.agents/rules/i18n.md` for `StateEvent::LanguageChanged`.

Tests (`windows/switcher_designer/tests.rs` + `model.rs` unit tests), use GPUI `TestAppContext` like
existing desktop tests (see testing-openlogi-ui skill):
- model: apply success pushes history; failed apply changes nothing; undo/redo; resize gesture = one history entry;
  history cap 200.
- view: the window opens with sample sources and renders without panicking
  (`cargo test -p openlogi-desktop switcher_designer`).
- sidebar search filters apps.

Check: `cargo test -p openlogi-desktop switcher_designer`, `cargo check -p openlogi-desktop`.
Commit in 2–3 focused commits, e.g. `feat(gui): designer stage with drag, drop and resize`,
`feat(gui): designer sidebar with apps, actions and inspector`, `feat(i18n): designer strings`.

### Phase 7 — Final gate

1. `cargo fmt --all -- --check` (fix with `cargo fmt --all`).
2. For each changed crate (core, ui, overlay, inject, agent-core, agent, ipc, desktop):
   `cargo clippy -p <crate> --all-targets -- -D warnings` (if clippy is not installed, say so in the report).
3. `cargo test -p openlogi-core -p openlogi-ipc -p openlogi-agent-core -p openlogi-desktop -p openlogi-ui`.
4. `cargo xtask ci ast-grep` (single-source guards).
5. `grep -rn "switcher_layout\b" crates | grep -v app_switcher_layout | grep -v "mod switcher_layout\|switcher_layout::"`
   must show no stale config-key uses.
Fix the root cause of any failure; never weaken a test.

### Phase 8 — Rebuild, restart, look at it (do this yourself)

1. `pkill -f "target/dev/OpenLogi.app/Contents/MacOS/openlogi-desktop"`
2. Run `cargo run -p openlogi-desktop` in the background (it rebuilds the bundle and restarts agent + overlay).
3. Open a device page → Switcher tab → "Design overlay…". Take a screenshot (computer-use `app_screenshot`
   of OpenLogi) and check against section 0: centre overlay, right sidebar, toolbar, cell guides.
4. Try: drag Safari into the list row; resize it to 2×2; add a "Shortcuts" list; drag Copy ⌘C into it; switch Cell to L;
   hide the Recent row; undo twice. Each must update the stage at once and save.
5. Hold the DPI button (or ask nothing — just report if you cannot press hardware) to confirm the real overlay matches.
6. Report: what works, screenshots taken, anything not verified, branch name and commits. **Do not push.**

## 5. STOP IF (ask the user, in Persian, one short question)

- `appcatalog` has no app path **and** objc-ffi.md forbids adding the NSWorkspace call where needed.
- A GPUI API needed for drag/drop or `canvas` painting does not exist in the pinned gpui-kit rev
  (check `Cargo.lock` / the `~/.cargo/git/checkouts` source) and there is no workaround in the repo.
- Any test outside the files this plan names starts failing and the cause is not in this change.

## 6. Done means

- The designer window opens from the device page and shows the real overlay with live data.
- Every interaction in Phase 6 works by mouse and by keyboard.
- Holding the DPI button shows exactly the layout the designer shows.
- All Phase 7 checks pass. Work is on `feat/app-switcher-designer`, committed, not pushed.
