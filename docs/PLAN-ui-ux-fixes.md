# Plan — UI/UX fix pass (overlay, designer, whole app)

Audience: an implementing model (Haiku). Do the phases in order. Each phase ends
with its tests green, a look at the real screen (section 9), and small commits.
Do not push. Do not open a PR.

This plan comes **before** phases 4–11 of `docs/PLAN-app-switcher-v2.md`. That
plan stays valid for profiles, the designer redesign, CLI, templates and free
layout. Where the two overlap, this file wins.

Read first: `AGENTS.md`, `.agents/rules/rust.md`, `.agents/rules/gui.md`,
`.agents/rules/i18n.md`, `crates/openlogi-desktop/AGENTS.md`,
`crates/openlogi-ipc/AGENTS.md`, and the skills `gpui-kit`,
`gpui-kit-design-guides`, `testing-openlogi-ui`.

Work on branch `master` in
`/Users/ali/Works/openlogi/.claude/worktrees/reverent-babbage-e0e0bf`. **Build and
run the app only from that folder.** Running the dev app from a second checkout
leaves macOS with a stale record for the background agent, and it will not start
after a restart (this happened on 2026-11-11).

## 0. What the owner reported (2026-11-11)

| # | Report | Phase |
|---|---|---|
| R1 | Black edge around the overlay | 2 |
| R2 | Overlay must have one fixed size for all pages: the biggest page's size | 2 |
| R3 | Close button looks and behaves badly | 2 |
| R4 | Tile style is dated; wants a modern look | 3 |
| R5 | App is not fully responsive; sections and text are clipped in many places | 5, 6 |
| R6 | Toolbar control `[ − | — | + ]` does nothing and is unclear | 4 |
| R7 | A tap on a tile starts moving/replacing it; only hold-and-drag may move | 4 |
| R8 | "Show row" / "Hide row" text has bad padding and overlaps the canvas | 4 |
| R9 | Cannot set colour or style for one tile | 3 |
| R10 | Designer does not feel modern | 4 (basics), v2 Phase 5 (redesign) |
| R11 | Sidebar tab "Look" is cut to "Loo"; page tab names are cut | 4, 2 |
| R12 | Empty rows (Pinned, Recent, Most used) take space | 2 |
| R13 | Memory bar is red at 71% | 3 |

## 1. Facts from four audits (code read on 2026-11-11; confirm each line before editing)

Paths are relative to the repo root. `UI = crates/openlogi-ui/src`,
`OV = crates/openlogi-overlay/src`, `CORE = crates/openlogi-core/src`,
`D = crates/openlogi-desktop/src/windows/switcher_designer`,
`DT = crates/openlogi-desktop/src`.

Overlay:
- Default material `Solid` maps to an opaque window: `OV/app_switcher.rs:364-367`,
  applied at `:423-428`. Card is rounded (`UI/switcher_card.rs:618`, `18*scale`) and
  0.96 alpha (`UI/switcher_palette.rs:121`). Window = card size exactly
  (`OV/app_switcher.rs:320-325`); `shadow_lg` (`switcher_card.rs:622`) is clipped by
  the window; native shadow is off (`OV/platform.rs:135-146`).
- Size is per page: `crates/openlogi-agent-core/src/switcher.rs:286-308`
  (`snapshot_page`), `CORE/switcher_layout/view.rs:364`,
  `CORE/switcher_layout.rs:767-824`. On a frame mismatch the window is destroyed and
  reopened centred: `OV/app_switcher.rs:391-414`.
- Close button: `OV/app_switcher.rs:248-267`. 26 px, inset 10, **not multiplied by
  scale** though pick targets are (`:170-171`); colours hard-coded (`:259-262`); no
  hover/pressed. With one page there is no tab band (`switcher_layout.rs:773-774`), so
  it covers the top-right tile.
- Tiles: radius `min(w,h)/5` cap `10*scale` (`switcher_card.rs:639-641`); border fixed
  2 px and same colour as the fill for Filled (`:279, :398, :490`); no shadow; running
  dot `4*scale` in the label's column (`:289-296`); icon `min(w,h)*0.55` cap `64*scale`
  (`:246`); label 11/13 px, shown when `h >= 40*scale` (`:267, :302-305`).
- Wide-label bug: `wide = w >= 2*(cell+gap)` (`switcher_card.rs:589, :644-646`); a
  two-cell tile is `2*cell+gap`, so it never counts as wide.
- Tabs: equal width, no minimum (`switcher_layout.rs:1055-1069`); text truncates
  (`switcher_card.rs:498-538`).
- Empty rows keep full height (`switcher_layout.rs:778-811`); `Row` has only `enabled`.
- Bar colour rule: non-battery `>= 90%` red, battery `<= 15%` red, else accent
  (`switcher_card.rs:336-343`).
- Paper theme: action tile fill lightness 0.19 with text 0.13
  (`switcher_palette.rs:136, :165, :25`). Colours outside the palette:
  `switcher_card.rs:209, :214, :231, :233, :462`; `OV/app_switcher.rs:222, :259-260`.
- `Tile` has no style fields (`switcher_layout.rs:266-280`).

Designer:
- Stepper: `D/toolbar.rs:157-234`. It is the selected row's height. Shows "—" when no
  row is selected; both buttons disabled then; the middle value is a button with no
  action (`:218-222`). Same dead value for columns (`:141-143`).
- Gestures: press starts `Gesture::Move{dragging:false}` (`D/stage.rs:875-894`);
  dragging latches after 4 px, no hold time (`DT/windows/switcher_designer.rs:453`);
  release handled in `finish_gesture` (`:704-782`); a library item click places it in
  the first free cell (`:770-775, :816-834`); release outside the window leaves the
  gesture live (`:1118-1121`).
- Row labels: `title_layers` (`D/stage.rs:459-525`), raw `Button` (`:504-512`) in an
  18 px band (`TITLE_H`).
- Sidebar: fixed 320 px (`D/sidebar.rs:81`), five `flex_1` tabs with `overflow_hidden`
  (`:53-64`).
- Toolbar: left group clips (`D/toolbar.rs:58-62`); `NARROW_W = 1100` (`:29, :44`) but
  the window floor is 1240×780 (`DT/windows/switcher_designer.rs:50`).
- Stage and page strip do not scroll (`D/stage.rs:331-338`, `D/pages.rs:260-265`).
- Page names: default "Page N" uses the count (`D/pages.rs:41-46`); duplicate gives
  "X copy" with no uniqueness check (`:49-57`); a refused save is silent
  (`DT/state/switcher_pages.rs:18-20`).
- Look undo is a separate stack (`DT/windows/switcher_designer.rs:124-126, :387-403`).
- Tile sizes listed twice: 6 in `D/stage.rs:42`, 7 in `D/sidebar.rs:721`.

Rest of the app:
- Chrome sizes are fixed pixels while the UI scale setting changes only the rem size:
  `DT/ui/theme.rs:42-44, :287-304`, `DT/ui/components.rs:41, :47, :98`.
- Light tab: `min_w(440)` + `overflow_hidden` around a fixed 536×460 slot
  (`DT/features/lighting/visual.rs:48-56`).
- Action Ring slot editor fixed `h(420)` (`DT/features/action_ring/editor.rs:55-58`);
  key inspector fixed 320×540 (`DT/features/keyboard/function_row.rs:762-763`).
- Camera rows: label 96 px, value 36 px, auto 46 px fixed
  (`DT/features/camera/controls/rows.rs:129-164`).
- Home header buttons do not shrink (`DT/app/home.rs:81-92`).
- Truncated text with no way to read the full value: 30 `.truncate()` calls, e.g.
  `DT/app/detail.rs:86-91`.
- Hard-coded English: `DT/windows/settings/wheel_playground.rs:106-250` (page
  registered in release at `DT/windows/settings.rs:621`), `settings/updates.rs:284`,
  `settings/diagnostics.rs:124`, `D/sidebar.rs:108-119`.
- Auxiliary windows set minimum size = authored size (`DT/windows.rs:242-245`).
- Tests: 249 `#[gpui::test]`, 21 `simulate_resize`; none at the 720×680 minimum; no
  locale width test; no screenshot test.

## 2. Design decisions (do not re-decide)

1. **Fixed frame.** Every page of one showing uses the same card size: the maximum
   width and maximum height over the pages. A smaller page is centred horizontally
   and starts at the top. The window is never resized or moved on a page change.
2. **Transparent window, shadow margin.** In card mode the overlay window is always
   non-opaque and larger than the card by a shadow margin on every side.
3. **Header band.** Close and page tabs live in one band above the rows. The band
   exists whenever Close is shown or there is more than one page. Close never
   overlaps a tile.
4. **Palette owns every colour** of the card and overlay. No colour literal outside
   `switcher_palette.rs`.
5. **Everything on the card scales.** Any pixel value in `switcher_card.rs` and the
   overlay is multiplied by `scale`.
6. **Click selects, drag moves.** A tile moves only after the button is held for
   `DRAG_HOLD = 150 ms` and the pointer moved `DRAG_SLOP = 6 px`. A plain click never
   changes the layout.
7. **A control never shows a dead placeholder.** If it has nothing to act on, it is
   hidden or replaced by a hint text.
8. **No text is silently cut.** Text that can truncate shows its full value in a
   tooltip, through one shared helper.
9. **Chrome scales with the text-size setting.** Control heights, header, footer and
   rails derive from the same scale as the text.
10. **Per-tile look is an override**, optional, on top of the switcher-wide look.
11. **Wire format is append-only**: new fields last, with serde defaults; update the
    goldens in `crates/openlogi-ipc/tests/wire_format.rs`; do not bump
    `PROTOCOL_VERSION` (45 is unreleased; join it and extend its `/// v45:` note).

## 3. Phase 1 — Make problems visible (tools and tests first)

### 1.1 Open the overlay without a mouse button
The implementer cannot press a hardware button, so add a way to open it.
- IPC: append `switcher_preview(page: u32)` as the last method of the service trait.
  The agent shows the switcher pinned (click mode) on that page with the live
  sources, exactly as a button press in click mode would. `switcher_close` already
  closes it.
- CLI: `openlogi switcher open [--page N]` and `openlogi switcher close`
  (`crates/openlogi-cli/src/cmd/`, model on `cmd/config.rs`).
- Designer toolbar: a "Preview" button calling the same RPC.
- Tests: CLI argument tests; agent test that preview pins the requested page.

### 1.2 Bounds assertions for UI tests
In `openlogi-desktop` test support, add one helper used by every later phase:

```rust
/// Asserts every element tagged with one of `selectors` lies fully inside the
/// element tagged `parent` (and inside the window).
fn assert_inside(cx: &mut VisualTestContext, parent: &'static str, selectors: &[&'static str]);
```

Build it on GPUI's debug bounds (`debug_selector` on elements, `debug_bounds` in the
test context; `home-any-mouse-entry` in `features/generic_input/view.rs` is an
existing selector). STOP IF `gpui-pre 0.3.4` has no way to read element bounds in
tests: then write under Open problems and rely on section 9 screenshots instead.

### 1.3 The screen matrix test
One table-driven test per window in the inventory below. Each renders the window at
its **minimum** size and its default size, at every UI scale the settings offer, in
locales `en`, `de`, `ru`, and calls `assert_inside` for that window's main regions
(header, toolbar buttons, tab strips, footers, inspectors).

| Window | File | Default | Minimum |
|---|---|---|---|
| Main (home, detail) | `DT/windows/main_window.rs` | 1280×820 | 720×680 |
| Settings | `DT/windows/settings.rs` | 920×640 | = default |
| Add Device | `DT/windows/add_device.rs` | 520×400 | = default |
| Flow | `DT/windows/flow.rs` | 980×640 | = default |
| Any mouse | `DT/windows/generic_input.rs` | 620×640 | = default |
| Update consent | `DT/windows/update_consent.rs` | 380×320 | = default |
| Switcher designer | `DT/windows/switcher_designer.rs` | — | 1240×780 |

These tests are expected to **fail** now. Commit them marked
`#[ignore = "fails until phase N"]` naming the phase that fixes each, and remove the
ignore in that phase. A test that passes today stays on.

Commits: `feat(ipc): switcher preview`, `feat(cli): switcher open and close`,
`test(gui): bounds assertions and the screen matrix`.

## 4. Phase 2 — Overlay frame, edge, header (R1, R2, R3, R11, R12)

### 2.1 Fixed frame (R2)
- Owner: `CORE/switcher_layout/view.rs`. Add
  `pub fn common_frame(views: &[CanvasView]) -> (f32, f32)` returning max `w`, max `h`,
  and `CanvasView::fit_into(&mut self, w, h)` that sets the view to that size and
  shifts every row, tile and tab rect by `((w - old_w) / 2, 0)`. Tab rects are then
  recomputed for the new width.
- `snapshot_page` (`agent-core/src/switcher.rs:286-308`): build the view of every page
  for the current context, compute `common_frame`, `fit_into` the requested page.
  Cache the frame for the showing so a page change does not rebuild all pages.
- Overlay `present` (`OV/app_switcher.rs:391-414`) must then find the same frame on a
  page change. Keep the destroy-and-reopen path only for a real size change (display
  change, new showing).
- The designer stage draws the same frame for every page (same two functions), so the
  canvas does not jump between pages. The size read-out shows the common frame.
- Tests: core unit tests for `common_frame` and `fit_into` (rects stay inside, tiles
  keep their relative positions); property test "all pages of a setup have equal
  frame"; overlay test "a tab click keeps the window frame".

### 2.2 Edge and shadow (R1)
- `OV/app_switcher.rs:364-367`: `Solid` and `Translucent` both use
  `WindowBackgroundAppearance::Transparent`; `Frosted` keeps `Blurred`. The root
  element of the window paints nothing outside the card.
- Add `SHADOW_MARGIN` (in `CORE` next to `PAD`; `28` px, times scale). The window
  frame is the card frame grown by the margin on every side; the card is drawn inset
  by it; pick targets, the Close button and the wheel handler use the same inset. One
  function converts card coordinates to window coordinates; nothing else adds the
  margin.
- Draw the card shadow inside that margin. Keep `setHasShadow(false)`.
- Frosted in card mode: the blur fills the window rectangle, so with the margin it
  would show a blurred rectangle. For `Frosted` in card mode use margin 0 and no drawn
  shadow, and keep the card corner radius; if blurred square corners are visible in
  section 9's screenshot, write it under Open problems (do not hide it).
- Tests: `frame_in` tests updated for the margin; a test that a click at a card corner
  inside the margin hits nothing; `window background` test updated.

### 2.3 Header band and Close (R3)
- Geometry gains a header decision as an enum, not a bool:
  `pub enum Header { None, Band }`. `Band` when the showing is pinned (Close is
  shown) or there is more than one page. With `Band`, rows start below it.
- Close sits in the band, right-aligned, vertically centred with the tabs at every
  density. All its numbers are multiplied by `scale`.
- Look: circle `22*scale`, icon `x.svg` from `crates/openlogi-ui/action-icons` at
  `12*scale`, hit target `30*scale`. Colours from the palette (new roles
  `control`, `control_hover`, `control_pressed`, `control_icon`). Hover and pressed
  states. Tooltip "Close" (localized).
- Tests: Close hit test at scales 0.75, 1 and 1.5; single-page pinned view has a band
  and Close overlaps no tile (extend `properties.rs:190`).

### 2.4 Page tabs (R11)
- `tab_rects` (`switcher_layout.rs:1055-1069`): width follows the name (measure in the
  card with the tab font; core receives the measured widths or uses
  `chars * 6.5 + 20` as the estimate, whichever the existing code structure allows
  without core depending on GPUI), clamped to `[56, 160]`, left-aligned, gap 6. When
  the sum exceeds the band, shrink all tabs equally down to 44; below that keep 44 and
  let the names end in an ellipsis.
- Tab height 22, radius from `Corners`, selected tab filled with the accent at low
  alpha plus accent text; unselected has hover fill.
- Tests: no tab overlaps Close; six 32-character names still fit the band.

### 2.5 Empty rows (R12)
- `Row` gains, as its **last** field,
  `when_empty: WhenEmpty { Hide (default), Keep }`.
- The overlay view drops a row that resolves to zero tiles when `Hide`. The designer
  always shows it. The designer's row inspector gets a "Hide when empty" toggle.
- Tests: view test for both values; TOML round trip; wire golden.

Commits: one per sub-section, `fix(switcher): …` / `feat(switcher): …`.

## 5. Phase 3 — Modern tiles, widgets, per-tile look (R4, R9, R13)

### 3.1 Palette is the only colour owner
Move every literal listed in section 1 into `switcher_palette.rs` as named roles.
Add an ast-grep rule beside the palette that fails on `hsla(`/`rgb(`/`rgba(` in
`switcher_card.rs` and `OV/app_switcher.rs` (workflow:
`.agents/rules/ci.md#ast-grep-rules`). STOP IF `ast-grep` is not installed: skip the
rule, note it.

Extend `every_theme_keeps_text_readable` to check, for every theme × accent: label on
tile, label on **selected** tile, label on **action** tile, secondary text on widget
and on selected widget, tab text on tab, Close icon on its circle. Minimum 4.5:1.
Fix the palette until it passes (Paper action tiles fail today).

### 3.2 Tile look
All values times `scale`. `S = min(w, h)`.

| Part | Rule |
|---|---|
| Radius | `Corners::Sharp` 4, `Soft` `S*0.22` cap 14, `Round` `S*0.32` cap 22 |
| Filled | fill from palette; 1 px border = fill lightened 6%; 1 px top inner highlight (white at 6% alpha); soft drop shadow (y 2, blur 6, black 22% alpha) |
| Outlined | transparent fill, 1.5 px border (text colour at 22% alpha) |
| Bare | no fill, no border |
| Hover (pointer over) | fill +4% lightness |
| Pressed | fill −3% lightness |
| Selected | 2 px accent ring outside the border, plus accent glow (blur 10, accent at 35% alpha); fill +5% |
| Icon | no label shown: `S*0.64`; label shown: `S*0.50`; cap 96 |
| Label | shown when the tile height is at least 64; one line, ellipsis, width `w - 8`; size 11, or 13 when `w >= 2*cell + gap` (fixes the off-by-one) |
| Small tiles (< 64) | no label inside. The **selected** tile's name is drawn as a chip centred under it, above its neighbours, clamped inside the card |
| Running mark | a 10×3 pill centred at the bottom edge, 3 above the edge, accent colour; never in the label's line (when a label is shown, the label moves up by 5) |
| Badge | unchanged size; colour from the palette |
| Unlit app | 0.55 icon opacity instead of 0.8 on the whole tile |

Hover needs the overlay to track the pointer position over tiles; reuse the existing
pointer/selection path, do not add a second hit-test.

### 3.3 Widgets
- Bars: accent below 75%, amber 75–90%, red at 90% and above; battery: red at 15% and
  below, amber at 30% and below. One function owns the rule. **First reproduce R13**:
  write a test with memory at 71% and find why the owner saw red (check which value
  feeds `percent` for memory, and whether another widget's reading is used). Fix the
  cause; do not only change the threshold.
- Text: secondary/title/note minimum 11; primary clamp `[13, 34]`.
- Now Playing with nothing playing: a dimmed music icon and "Nothing playing" centred
  together, not a title in the corner and a note far below.
- Selected widget keeps 4.5:1 for secondary text (covered by 3.1).

### 3.4 Per-tile look (R9)
- `Tile` gains, as its **last** field, `look: TileLook` with serde default and
  `skip_serializing_if` default:
  ```rust
  /// Per-tile overrides of the switcher-wide look. `None` inherits.
  pub struct TileLook { pub tint: Option<Accent>, pub style: Option<TileStyle> }
  ```
- Palette: one function returns the tile's colours from `(&Palette, &TileLook,
  state)`. A tint replaces the fill hue (same lightness/saturation rules as the theme)
  and the selection ring colour.
- Edit op `set_tile_look(row, tile, TileLook)` in `CORE/switcher_layout/edit.rs`, with
  undo.
- Designer inspector for a selected tile: "Colour" swatches (Inherit + the accents,
  each with a tooltip naming the colour) and "Style" (Inherit, Filled, Outlined,
  Bare). Multi-select is not in scope.
- Row menu: "Colour all tiles in this row".
- Tests: TOML round trip; wire golden; palette test for a tinted tile's contrast;
  render test with mixed tiles.

Commits: `refactor(ui): palette owns every switcher colour`,
`feat(switcher): modern tile and widget look`, `feat(switcher): per-tile colour and style`.

## 6. Phase 4 — Designer fixes (R6, R7, R8, R10, R11)

### 4.1 Click selects, hold-and-drag moves (R7)
- Extract the gesture logic from `DT/windows/switcher_designer.rs` (`moved_tile`,
  `finish_gesture`, `begin_item`) into a pure reducer in a new file
  `D/gesture.rs`: `fn step(state, event, now) -> (state, Option<Command>)` with events
  Press, Move, Release, Cancel. No GPUI types in it.
- Rules: Move becomes a drag only when `now - press_time >= DRAG_HOLD (150 ms)` **and**
  travel `>= DRAG_SLOP (6 px)`. Movement before the hold time does not start a drag and
  does not move anything. Release without a drag selects. While dragging, the tile
  follows the pointer and the drop target is outlined; the layout changes only on
  Release.
- Library items: a click selects the item in the list and does nothing to the canvas.
  Adding is by drag onto the canvas, by double-click, or by the item's "+" button.
  Nothing a click does may replace an occupied tile.
- Cancel on Escape, on the pointer leaving the window with the button released
  elsewhere, and on window deactivation.
- Cursor: open hand over a movable tile, closed hand while dragging.
- Tests (pure, table-driven): click; fast flick under 150 ms; hold then drag; drag then
  Escape; release outside; locked tile; library click, double-click, drag.

### 4.2 Row height control (R6)
- With no row selected: the whole group is hidden. Selecting a tile counts as selecting
  its row.
- With a row selected: label "Row height", `[−]`, plain text "2 lines" (not a button),
  `[+]`. The columns value (`toolbar.rs:141-143`) also becomes plain text.
- Tests: toolbar renders no "—" in any selection state; buttons change the height.

### 4.3 Row show/hide (R8)
- Replace the text button in the title band with a 16 px eye / eye-off icon button
  with a tooltip, vertically centred in the 18 px band, 4 px from the right edge.
- A hidden row collapses on the canvas to a 24 px bar with its name and the eye icon.
- Tests: `assert_inside` for the icon in the band.

### 4.4 Sidebar tabs (R11)
- Five icon tabs of equal width with tooltips, selected tab accent-underlined; the
  panel title under the strip names the tab (it already shows "Look").
- Sidebar width: 320 default, user-resizable between 280 and 420 by dragging its left
  edge.
- Tests: `assert_inside` for all five tabs at 280.

### 4.5 Toolbar and stage at small sizes
- Window floor becomes 1000×640. Items that do not fit move, in this order, into the
  "View" overflow menu: profiles, templates, width. Undo, redo, Saved and Preview never
  leave the bar. Remove the stale `NARROW_W` logic in favour of measuring.
- The stage scrolls in both directions when the scaled card is larger than its area.
  The page strip scrolls horizontally.
- Tests: screen-matrix test for the designer at 1000×640 passes (remove its ignore).

### 4.6 Pages
- New page name: the first unused "Page N". Duplicate: "X copy", then "X copy 2", ….
- On load, a page whose name contains the literal text `{number}` is renamed to the
  first unused "Page N" (old data from a fixed bug).
- A refused save shows a notice with the reason.
- Tests for each.

### 4.7 Consistency (R10 basics)
- Every button goes through `control_button` (list in section 1 audit: `stage.rs:504`,
  `sidebar.rs:609, 618, 640-653, 725-795`).
- Radii: 6 for controls, 10 for cards and panels, 999 for pills. Font sizes: 12 labels,
  13 controls, 14 titles. Replace the nine radii in use.
- Tooltips on: accent swatches, opacity buttons, tile size buttons.
- One undo history: Look changes join the layout history; Cmd-Z undoes both in order.
- `TILE_SIZES` has one owner used by the menu and the inspector.
- Localize the presets in `D/sidebar.rs:108-119`.
- Reset layout and "replace with template" show a notice with an Undo button instead of
  acting silently.
- The larger redesign (template sheet, add palette, quiet stage) stays in
  `PLAN-app-switcher-v2.md` Phase 5.

## 7. Phase 5 — Whole app: clipping and responsiveness (R5)

### 5.1 Scale-aware chrome
`DT/ui/theme.rs` becomes the owner of scaled metrics: `control_h(cx)`, `header_h(cx)`,
`footer_h(cx)`, `detail_rail_w(cx)`, `row_h(cx)`, each the current constant times the
UI scale factor. Replace the direct constant uses (`ui/components.rs:41, 47, 98, 605`,
`ui/status.rs:16`, `features/pointer/dpi.rs:341`, `theme.rs:42-44`). Minimum click
target 28 at scale 1. Verify with the component gallery at every scale.

### 5.2 One truncation helper
In `DT/ui/components.rs`: `truncated(text)` returning an element that truncates with
an ellipsis and shows the full text in a tooltip. Replace the 30 `.truncate()` call
sites in `openlogi-desktop`. Add an ast-grep rule that fails on `.truncate()` in
`crates/openlogi-desktop/src` outside the helper. STOP IF a call site truncates
something that is not user-readable text (leave it, add it to the rule's ignore list
with a reason).

### 5.3 Specific fixes
| Place | Fix |
|---|---|
| `features/lighting/visual.rs:48-56` | Product slot scales to the available width, keeping its aspect ratio; no fixed 536×460 |
| `features/action_ring/editor.rs:55-58` | `max_h` from the available height, body scrolls |
| `features/keyboard/function_row.rs:762-763, 686-687` | Inspector height follows the window, list scrolls |
| `features/camera/controls/rows.rs:129-164` | Label `min_w(96)` and flexible; value and auto cells sized by content |
| `app/home.rs:81-92` | Buttons `flex_shrink_0`; under 900 px wide they become icon buttons with tooltips; title truncates |
| `app/detail.rs:202-240` | Rail labels use `truncated`; rail width from `detail_rail_w` |
| `windows/flow.rs:219` | Toolbar wraps or collapses to icons under its content width |
| `windows.rs:242-245` | Read the comment first. If the only reason is "content does not reflow", make each auxiliary window body scroll and set its minimum to 80% of its default. STOP IF the comment gives another reason |
| `windows/settings.rs:621` | Wheel playground registered only in debug builds |
| `settings/updates.rs:284`, `settings/diagnostics.rs:124` | Localize |

### 5.4 Sweep
After 5.1–5.3, run the screen matrix (remove every remaining ignore). For each failure
fix the layout at its owner. Then grep `w(px(`, `h(px(`, `overflow_hidden` in
`crates/openlogi-desktop/src`; read each remaining use; fix the ones that clip at the
minimum size, and list the ones left with a one-line reason in the Open problems
section.

## 8. Not in this plan

Profiles, the designer redesign, per-app rows UI, overlay keyboard control, the full
`openlogi switcher` CLI, templates, free layout (all in `PLAN-app-switcher-v2.md`);
new widgets (`TODO-switcher-widgets.md`); Linux and Windows visual checks.

## 9. Look at the real screen (every phase)

Tests are not enough: the first two plans shipped problems no test saw.

- Build and run from the worktree only:
  `DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer cargo run -p openlogi-desktop`.
  Quit a running instance first (`pkill -x openlogi-desktop`).
- Use computer use. **Work only on the display named "PA248QV".** The owner uses his
  other displays; never click, type or move windows there. Use the `app_*` tools only
  (no full-screen control), with access to OpenLogi only. Move the OpenLogi windows to
  PA248QV first; if that is not possible, stop and say so.
- Open the overlay with `target/debug/openlogi switcher open --page N` (Phase 1).
- For each phase save before and after screenshots under
  `docs/images/ui-fixes/phase-N/`, and look at them. A phase is not done while a
  screenshot shows text cut off, an overlap, a black area, or a control that does
  nothing.
- Never click destructive or persistent controls (Forget, Reset, Delete, Quit,
  updates, permission and login toggles). The owner's switcher pages are real data:
  test edits on a page you add and then delete, or undo every change.
- Settings backup exists at `~/.config/openlogi-dev-backup-20261110-before-any-mouse`.

Per-phase checks:
- Phase 2: card on a light and a dark wallpaper (no black corner or band); all pages
  in turn (window does not move or resize); Close hover and click; long tab names.
- Phase 3: each theme × tile style; a tinted tile; selected, hover; widgets at 1×1 and
  2×2; memory bar at the real value.
- Phase 4: click a tile (nothing moves), hold and drag (moves), row height control,
  eye icon, five tabs, window at 1000×640.
- Phase 5: every window at its minimum size, at the largest text size, in German.

## 10. Verify and commit

- Inner loop: the focused test. When a phase is stable: `cargo fmt --check`, the
  crate's tests, `cargo clippy -p <crate> --all-targets -- -D warnings` once per
  changed crate. If `cargo` has no `fmt`/`clippy`, use the stable toolchain's `bin`
  directory, and say so in the report.
- Locale keys go in every file of `crates/openlogi-ui/locales/` at the same position.
- No `unwrap`/`expect` outside tests; `#[expect(.., reason)]` not `#[allow]`; rustdoc on
  every pub item; no bool mode parameters.
- Do not edit `DT/state/settings.rs`, `DT/runtime.rs`, `DT/platform/registration*`
  beyond what a step names.
- Conventional commits, English, small. Follow the attribution rule of the session you
  run in.

## 11. Done means

- [ ] R1–R13 each fixed and seen fixed in a screenshot under `docs/images/ui-fixes/`.
- [ ] `openlogi switcher open/close` and the designer Preview button work.
- [ ] The screen matrix has no ignored test and passes.
- [ ] All pages of a showing share one frame (property test).
- [ ] No colour literal in the card or overlay outside the palette.
- [ ] Contrast test covers selected, action and widget text in every theme.
- [ ] Gesture reducer tests cover click, flick, hold-drag, cancel.
- [ ] A tile can carry its own colour and style; it survives save and load.
- [ ] `cargo fmt --check`, tests and clippy pass for every changed crate.
- [ ] Open problems lists every STOP IF that happened and every fixed-size use left.

## 12. On-screen audit of 2026-11-11

A Haiku looked at the running app with computer use on PA248QV. It covered the
**main window only** (Devices, MX Master tabs, MX Keys tabs, three window sizes).
Screenshots: `/private/tmp/claude-501/-Users-ali-Works-openlogi/9bcf2315-e23d-46c0-9a24-b9d70edf612c/scratchpad/audit/`
(copy the ones you use as "before" into `docs/images/ui-fixes/before/`).
The planner confirmed V7 and V18 by eye.

### 12.1 Issues seen (each is an item of the phase named)

| # | Screen | What is wrong | Phase |
|---|---|---|---|
| V1 | All | A "Grid" tooltip stays on screen (top centre) after hovering the view switch, on every later screen | 5 |
| V2 | Devices, carousel | With two devices the Next arrow does nothing visible; Previous turns bright | 5 |
| V3 | Devices, carousel | Arrows are faint | 5 |
| V4 | Devices, grid | "More actions" (…) on a device card opens no menu | 5 |
| V5 | Devices, grid | "…" buttons small and low contrast | 5 |
| V6, V7 | MX Master, Buttons, 1080 px wide | The right inspector is cut off by the window edge ("Tap and hold… Run one action on a tap and a", "Use ges"). The canvas plus the 328 px inspector need more than 1080 px | 5 |
| V8 | MX Master, Buttons, app profile | "Add app" touches the right edge; inspector clipped | 5 |
| V9, V33 | Actions Ring | Icon grid's last row is cut at the panel bottom, at every window height (fixed-height box) | 5 |
| V10, V26 | Actions Ring | Custom shortcut placeholder cut ("…or Page") | 5 |
| V11 | Actions Ring | Ring centre is an unlabelled dark circle | 5 |
| V12 | Pointer | Sensitivity slider is dimmed with no reason given | 5 |
| V13 | Pointer | Pointer-tuning card shorter than its neighbour, gap under it | 5 |
| V14 | Device tab | "Settings" and "Config folder" sit on the bottom edge with no padding | 5 |
| V16 | Device tab | Rename popover opens at the top of the window, far from its button | 5 |
| V17 | MX Master, Switcher | Overlay preview labels unreadable; sample tiles show raw bundle ids ("com.anthropic.claudefo…") | 4 |
| V18 | MX Master, Switcher, 720 px | On/Off toggles are off the right edge and cannot be reached; descriptions cut; the size radio row is cut | 5 |
| V19, V22, V23, V35 | 1100×1800 | Content stays in a narrow strip at the top-left; the rest of the window is empty | 5 |
| V20 | MX Master, Buttons, 720 px | Binding cards collapse to dots without labels; inspector clipped | 5 |
| V21, V25 | Devices and detail header | "MX Keys Mini for Business" cut with no tooltip | 5 |
| V24 | MX Keys, Keys | Four keys show an unlabelled dot, no binding, no explanation | 5 |
| V36 | MX Keys, Device | "Disabled keys" shows only "Offline" | 5 |
| V27–V32 | Settings, Flow, Add Device, Any mouse, Designer | **Each opens on the built-in display, not on the display of the window that opened it.** With Stage Manager it lands in the side strip there | 1 (new step 1.0) |

Add to Phase 5.3 for V6/V7/V8/V20: on the Buttons tab the inspector must never be cut.
Below a width where canvas + inspector fit, the inspector moves under the canvas (or
becomes a slide-over panel opened by selecting a button). Binding cards keep their
label down to the minimum width, or the minimum width is raised to the smallest size
at which they do. For V19 and the others in its row: content is centred with a maximum
width, or grows to use the space; decide per screen and keep it consistent.

### 12.2 New step 1.0 — auxiliary windows open beside their parent
`DT/windows.rs` `open_or_focus`: a new auxiliary window opens on the display that
holds the window that asked for it (the main window, or the frontmost OpenLogi
window), centred on that display's visible area and fitted to it. A window that is
already open is brought to the front where it is. Test: the bounds chosen for a parent
on a secondary display with a negative origin (PA248QV is at x 1512, y −1435 in
top-left coordinates, 1200×1920) lie inside that display. Do this **first**: without
it the windows below cannot be audited on PA248QV.

### 12.3 Still not looked at — you must audit these after step 1.0
Settings (every page, scrolled to the end); Flow; Add Device; Any mouse (toggle the
switch on and back, the pickers, type `cmd+shift+k` then remove it, type a bare letter
and capture the error); the App Switcher Designer (toolbar in every selection state,
page tabs, canvas, Show/Hide row, all five sidebar tabs, Inspector with a tile and
with a row selected, Look controls then undo, every right-click menu, and editing
tests on a page you create and then delete: click a tile, click a library item,
hold-drag, resize, undo/redo; and the window at its minimum size); the overlay on
every page (after step 1.1). Hover states on every button.

Number what you find V38 onward, add it to the table above with the phase that will
fix it, then fix it in that phase. If computer-use access is denied, write that under
Open problems and continue with tests only.

Known obstacles: the Mac may lock (stop and report; do not try to unlock); background
scrolling of some lists is refused (use a taller window instead); with Stage Manager a
window opened on another display is not listed by System Events.

## Open problems

(The implementer writes here when a STOP IF happens: phase, what was tried, what was seen.)

### Progress log (implementer, final pass, worktree `reverent-babbage-e0e0bf`, master, no push)

Computer use: the second and third requests for OpenLogi Dev were refused by the tool
(first: `user_denied`; then the names `OpenLogi Dev` and the bundle id were "not installed",
the app index is incomplete). No further requests were made. **Not verified on screen:**
everything in this log, including every Phase 2–5 item and the 12.3 audit. Screenshots under
`docs/images/ui-fixes/` were not taken.

**Done (commits after `59a1133e`, see `git log`):** 1.0 aux windows beside parent; 1.1 switcher
preview (IPC, CLI, designer button); 1.2 `assert_inside`; 2.1 common frame (overlay); 2.2 shadow
margin and transparent window; 2.3 Close disc, hover/press, header band; 2.4 name-sized tabs;
2.5 `when_empty`; 3.1 palette owns the card and overlay colours, contrast test covers selected,
action, widget, tab, Close text in every theme (Slate label and Paper action/close glyph fixed);
3.2 tile corner radius, icon size, dimming, running pill; 3.3 bar tones (amber), widget text
≥11, Now Playing idle note centred; 3.4 per-tile `TileLook` model, edit op, palette tint (not
drawn per tile, not in designer); 4.1 drag only after 150 ms hold and 6 px travel (pure
function `drag_has_started`, tested); 4.2 row height as text, group hidden with no row, columns
as text; 4.3 eye icon with tooltip in the row band; 4.6 unique page names and `{number}`
repair on load; 5.3 home header buttons keep width, wheel playground debug only.

**Not done / deviations:**
- 1.3 screen matrix test (no ignored tests added).
- 2.1: designer stage does not use the common frame; no frame cache; no property test.
- 2.3: Close tooltip missing; Close not centred on the tab row.
- 2.4: below 44 px per tab the tabs keep shrinking (to keep Close clear; the 44 floor is not kept).
- 2.5: designer "Hide when empty" toggle missing.
- 3.1: `ast-grep` is not installed, so the colour-literal guard rule was not added.
- 3.2: Filled/Outlined/Bare borders, hover/pressed lightness, selected ring/glow, small-tile
  selected chip not done. Tile style and tint not applied per tile in the view.
- 3.3: R13 (memory red at 71%) not reproduced at this head; `bar_tone(Memory, 71)` is accent.
- 3.4: no per-tile look in `ViewTile`/card drawing; no designer inspector Colour/Style controls;
  no "Colour all tiles in this row" menu item.
- 4.1: gesture logic not moved into a reducer file; library item click still places the item
  (plan: select only; add by drag, double-click or +); Escape/window-leave cancel not checked.
- 4.2: no test that the toolbar renders no dash.
- 4.4 (five equal icon tabs with tooltips, sidebar resize 280–420), 4.5 (window floor 1000×640,
  overflow menu, stage scrolling), 4.7 (control_button sweep, radii/font sizes, one undo history,
  TILE_SIZES owner, localised presets, notice with Undo for Reset/replace): not done.
- 4.6: a refused save shows no notice (the state layer in `state/switcher_pages.rs` is untouched).
- 5.1 scale-aware chrome, 5.2 `truncated` helper and rule, 5.3 lighting/action ring/keyboard/
  camera/detail sizing, settings localisation (`wheel_playground`, `updates.rs:284`,
  `diagnostics.rs:124`, `D/sidebar.rs:108-119`), 5.4 sweep and the 12.1 V-items: not done.

**Clippy (per the peer's instruction, pre-existing failures listed once):** `cargo clippy -D warnings`
still fails on master in files this pass did not change, so it is not a green gate. Pre-existing
(not from this pass): `openlogi-core` test-only lints (`config/tests/per_app.rs:471,480,557`,
`switcher_layout/appearance.rs:188,212`); `openlogi-agent-core` `runtime/button.rs:714,715,727`
(similar names) and `capture_plan.rs:322` (too many lines); `openlogi-overlay` `platform/placement.rs:147,166–179`
(casts) and `app_switcher.rs` none left; `openlogi-desktop` `features/mouse/inspector.rs:944`,
`state/settings.rs:580,622`, `windows/settings/pinned_apps.rs:49`, `windows/switcher_designer/sidebar.rs:514`,
`windows/switcher_designer/stage.rs:219` (too many lines, `stage()` already long on master).
Clean with `-D warnings`: openlogi-ui, openlogi-ipc, openlogi-cli. Fixed in this pass: the
`similar_names` and palette lints my changes introduced.

**Test counts (after the last commit):** openlogi-core 693; openlogi-agent-core 920; openlogi-overlay 89;
openlogi-ui 26 + 1 catalog parity; openlogi-cli 223; openlogi-agent 85 + 41; openlogi-ipc 11 + 35
(wire goldens unchanged, defaults are skipped); openlogi-desktop (bin) 857.
`cargo fmt --check` on the changed files: clean (the workspace has unrelated drift).

### Round 3 (implementer, worktree `reverent-babbage-e0e0bf`, master)

Done since the last log: per-tile look drawn in the card (`ViewTile.look`, appended, serde
default, wire goldens pass); Outlined tile outline at the plan's 22% label colour; designer tile
inspector Colour (Inherit + accents) and Style (Inherit, Filled, Outlined, Bare) with tooltips;
row menu "Colour all tiles in this row" (copies the selected tile's look to the row); "Hide when
empty" toggle for list rows; a library click only selects, adding is by drag or the "+" button
(double-click not done); designer drag cancels on window deactivation (Escape already cancelled).

Still open: 1.3 screen matrix test; designer uses the common frame; 4.4 icon tabs and sidebar
resize; 4.5 window floor 1000×640, overflow menu, scrolling stage and page strip; 4.7
consistency (control_button sweep, radii, undo history, TILE_SIZES owner, presets localisation,
Reset/replace notice); refused-save notice; Close tooltip and centring; Filled/Bare borders,
hover and pressed, selected glow, small-tile name chip; Phase 5 (5.1, 5.2, rest of 5.3, sweep)
and V1–V37 in 12.1 (V1 stuck tooltip, V2/V3 carousel arrows, V4 More actions, V6–V8/V20
inspector cut-off, V9/V33 Actions Ring grid, V18 toggles at 720 px, and the rest).

Computer use and screen capture: refused by the user; the peer's read-only route
(screencapture of PA248QV and System Events window moves) was not used because it is the same
control under another name. **No screenshots exist; nothing above is verified on screen.**

Tests after the last commit (`ebc9e38c`): openlogi-core 694; openlogi-ui 26 + 1; openlogi-desktop
(bin) 862; openlogi-overlay 89; openlogi-agent-core 920 (last run before the designer changes).

### Round 4 (implementer, worktree `reverent-babbage-e0e0bf`, master, last commit `710b957f`)

Done: V6/V7/V8/V20 partly: under 1096 px the Buttons-tab inspector moves under the canvas
(`features/mouse/view.rs`, `inspector_stacks`, tested at 1080 and 1200). Its width is still 328 px
and it is not full width when stacked; the cards' labels were not checked.

Not done (no code yet): V18 toggles at 720 px; V4 "More actions" menu; V2/V3 carousel arrows;
V1 stuck "Grid" tooltip; V9/V33 Actions Ring grid height (`features/action_ring/editor.rs` has a
fixed `h(420)` panel); 4.4 icon tabs and sidebar resize; 4.5 window floor, overflow menu, scrolling
stage and page strip; Phase 3 leftovers (Filled/Bare borders, hover/pressed, selected ring and
glow, small-tile name chip, Close tooltip and centring); 5.1, 5.2, rest of 5.3; 4.7; refused-save
notice; 1.3 screen matrix test. No `assert_inside` tests were added for these layouts.

Screen capture and window moves by script: not done (the owner has not approved them).


### Tile and Close chunk (2026-11-12, worktree `reverent-babbage-e0e0bf`)

Done (commit):
- Tile states 3.2 (`71e2ddef`): filled tile 1 px border, top highlight and shadow; bare has no fill or
  border; hover +4% and pressed -3% fill via `Palette::shade`; selected +5% fill, 2 px accent ring and glow.
  Hover comes from the overlay's existing `hovered` pointer state, passed into `canvas_card`.
  Light themes shift the other way (darker on hover) so the change is visible on Paper.
- Small tiles (`71e2ddef`): the selected tile under 64 px shows its name as a chip under it, drawn last,
  clamped inside the card (`name_chip_box`).
- Wide-label rule (`71e2ddef`): now `w >= 2*cell + gap` (`is_wide`); the old code used `2*(cell+gap)`.
- Close (`5dd46456` locale key, `99c7b70c` overlay): disc top is the density's padding, the same as the tab
  row, so it is centred on the tabs; localized "Close" tooltip in 24 locales.
- Tests (`71e2ddef`): palette contrast for text on hovered and pressed tiles; render matrix now covers
  every template x theme x style x scale x (no pointer, first tile hovered); chip stays inside the card and
  sits under its tile; wide rule edge; Close centre matches the tab row at Compact, Regular and Roomy.
- Refactor (`ce415ecd`): clippy line-limit and clone fixes; no behaviour change.

Not done:
- Page tabs 44 px floor (2.4): a 44 px floor makes a tab overlap Close in narrow cards with many pages
  (`no_tab_sits_under_the_close_button` fails at cell M, 4 columns). The "never under Close" rule wins.
  Needs a redesign (a scrolling page strip or a minimum card width). Reverted.
- Pressed state (3.2): the palette and card draw it (`TileState::Pressed`), but the overlay does not
  track pointer-down, because a mouse-down sends the pick and the switcher closes.
- Outlined and bare tiles have no hover fill change: they have no fill to lighten.
- Clippy: `openlogi-ui` is clean with `-D warnings`. `openlogi-overlay` fails only in
  `platform/placement.rs` and `platform.rs`, which this chunk did not touch (pre-existing).

Process note: two core files were reverted with `git checkout --` to undo my own uncommitted floor edit.

### Designer chunk (2026-11-12, worktree `reverent-babbage-e0e0bf`)

**Done**
- 4.4 sidebar: five icon tabs with tooltips and accent underline; the panel title names the tab; sidebar resizes 280–420 px from its left edge. Commit `ebda3423`. `assert_inside` test at width 280 passes.
- 3 common frame: every page is drawn in `common_frame` (core), the current page centred in it with the same half-shift as `fit_into`. Commit `ebda3423`. No property test yet.
- 4.5 partly: window opens at the 1000×640 floor (the aux-window helper uses one size for both, so the preferred size dropped from 1240×780); stage scrolls both ways (`designer-stage`); toolbar history controls asserted inside the toolbar at 1000 px. Commit `ebda3423`.
- 4.1 leftovers: a move with no button held cancels the gesture (release outside the window). Escape and window deactivation already cancelled. Commit `ebda3423`.
- 4.6 refused save: the designer checks the same validators before saving and shows the reason as a notice. Commit `ebda3423`.
- 4.7 partly: `TILE_SIZES` has one owner (`stage::TILE_SIZES`, now seven sizes, so the tile menu gains 3×2); tooltips on choice buttons (accent swatches), opacity buttons, size buttons; raw `Button` sweep in designer (`7cb66b2f`, `ebda3423`).

**Not done**
- 4.5 toolbar overflow: profiles, templates, width are not moved into the View menu. Needs nested menus inside the View popover, or measured widths, and the window-width thresholds were not written. Page strip horizontal scroll not done.
- 4.1: gesture logic not extracted into a reducer, so no table tests for flick, hold, cancel.
- 4.7: one undo history (Look changes still separate); presets in `sidebar.rs` not localised (needs keys in all 24 locales); Reset and "replace with template" notice with Undo not done; radii and font-size sweep not done.
- Screenshots not taken (not permitted in this chunk).

**Verification and blockers**
- `cargo test -p openlogi-desktop switcher_designer`: 41 passed, run in a scratch copy of the worktree. The shared checkout does not compile at HEAD: `app/detail.rs` calls `canvas_card` with six arguments, but `ce415ecd` (openlogi-ui) made it seven. That file belongs to the main-window worker and was not touched; the scratch copy added `None` for the hover argument only.
- `cargo check -p openlogi-desktop --all-targets` in the shared checkout: blocked by the same `detail.rs` error.
- Commits `7cb66b2f` and `ebda3423` are not pushed.

### Main-window pass (2026-11-12, worker, worktree `reverent-babbage-e0e0bf`, master, no push)

Compile fix first: `97a43a7c` (switcher preview passes no hover to `canvas_card`).

Fixed (commit, verified by a focused GPUI test unless stated):
- V20 `e88b23d2`: labels gated on the canvas room, not the 960 px viewport; test at 720 px.
- V18 `5d37e295`: test only. The toggle `flex_shrink_0`, text `min_w_0` and wrapping radios were already in code; the test passes at 720 px but does not reproduce the audit's cut. **Not confirmed on screen.**
- V4 `3c061266`: the ellipsis sits in a slot that stops the card click; test clicks it, the grid stays and the menu builder runs.
- V2/V3 `7479fef0`: arrows outlined (were ghost); test clicks Next and Previous and the selected device moves.
- V14 `6bf5f6fa`: test only at 1280×900 and 1000×640; the edge was not reproduced.
- V9/V33 `d979ec9d`: slot editor height from the window (420–760 px); test checks it grows and stays inside.
- V12 and V36 `fa315dfe`: reason lines (new keys in every locale; non-English text is the English string until translated). No layout test.
- V21/V25 `2672ff21`: tooltip with the full device name (grid and list). No test.

Not done:
- V1 (stuck "Grid" tooltip): cause is gpui's tooltip lifecycle. A visible tooltip is cleared only by mouse handlers of the element, which are not registered once the Home header unmounts. Fix needs a gpui-side change or removing the tooltip from the segmented control. Not reproduced in a test.
- V10/V26 (placeholder cut): needs the shortcut placeholder shortened across locales and an input-width test.

Test count after the pass: openlogi-desktop 872 passed, 0 failed. `cargo check -p openlogi-desktop --all-targets` clean.
Nothing was seen on screen; no screenshots were taken.

### Chunk 4 (2026-11-12, worktree `reverent-babbage-e0e0bf`, master, no push)

**Done**
- 1.3 screen matrix, commit `f9a4b60b`: `src/screen_matrix.rs`, one test per window (main home, device detail, designer, Settings, Add Device, Flow, Any mouse, Update consent), each over en/de/ru × four UI scales × the plan's sizes. Added `assert_in_window` to `test_support.rs`, and tags `home-header`, `flow-toolbar`, `flow-footer`, `settings-window`, `add-device-window`, `any-mouse-window`. Result: 6 pass, 2 ignored (below). Settings, Add Device, Flow, Any mouse and Update consent frames check only their root or footer tags, so they are weak checks.
- 3.2 placeholder (plan V10/V26), commit `6b7a4c4f`: the cut placeholder is the Any mouse shortcut field (`generic_input.shortcut_placeholder`). The Action Ring custom-shortcut input sets no placeholder. All 24 locales now read `cmd+shift+k`. Test `the_shortcut_field_keeps_room_for_its_placeholder_in_every_locale` (620 px, en/de/ru, field ≥ 200 px).

**Ignored matrix cases (`#[ignore]` in `screen_matrix.rs`)**
- `the_main_window_keeps_its_header_inside_at_every_frame`: `header-add-device` leaves `home-header` at 720×680 in de at ExtraLarge (125%). Fixed by 5.3 (home header buttons go icon-only under 900 px).
- `the_device_detail_keeps_its_tabs_inside_at_every_frame`: no `detail-tab-body` element found after selecting Buttons at 1280×820 in en at Small. Not diagnosed; probably a harness issue.

**Not done**
- 5.1 scale-aware chrome: several uses are in `const` contexts (`KEYS_HORIZONTAL_RESERVE`, `SIDE_BY_SIDE_MIN_W`), so the metrics cannot become `cx` functions without a redesign. Not started.
- 5.2 `truncated()` helper and ast-grep rule: not started.
- 5.3 rows (lighting, action ring editor height, keyboard inspector, camera rows, detail rail, Flow toolbar, settings localisation, aux-window minimum): not started. The `windows.rs` comment gives a reason beyond "content does not reflow" (rows clip trailing controls below the floor), so the STOP IF applies.
- V1 stuck tooltip: not fixed. Reading `gpui-pre-0.3.4` `elements/div.rs` confirms the tooltip is cleared only by window mouse listeners registered during prepaint by the tooltip's element. But the home header is mounted at the same position in every non-detail branch (`app.rs` ~769), so the view-switch click does not unmount it, which contradicts the earlier "unmounted while hovered" theory. Not reproduced; needs a live check before any fix.
- Step 7 (remove ignores fixed by later steps): nothing fixed yet, so both ignores stay.

**Verification:** `DEVELOPER_DIR=… cargo test -p openlogi-desktop -p openlogi-ui` passes (879 + 33 + 1, 2 ignored). `cargo check -p openlogi-desktop --all-targets` is clean. No screenshots taken. `ast-grep` not run (no guard added in this chunk).

### Chunk 5 (2026-11-12, worktree `reverent-babbage-e0e0bf`, master, no push)

**Done (commits, oldest first)**
- Item 1, home header at 720 px: `f7a707bf`. Buttons drop their labels under 900 px (`HeaderLabels`, tooltips kept). Matrix case removed.
- Item 2, detail matrix: `67131618`. Cause: `buttons_tab` has no `tab_body`, so the Buttons tab had no `detail-tab-body` tag; the test's comment was wrong. Tagged the Buttons root; its body was 5 px wider than the 1280 px window, fixed with `min_w_0`. Matrix case removed.
- Item 3, `truncated()`: `5a85db00`. `truncated` and `truncated_with_id` in `ui/components.rs`; 25+ sites migrated (designer `line`, `profile_item`, `device_name` use `truncated_with_id`). Only the helper still calls `.truncate()`. No ast-grep rule (ast-grep is not installed).
- Item 4, rows: lighting hero scales with width (`3ceb9a64`, aspect ratio, generated fallback still fixed 536×460); camera label/value/auto sized by content (`930c31ee`); detail rail labels use `truncated` (`e1c592a5`); Flow toolbar wraps, with `assert_inside` for `flow-enabled`/`flow-add` (`b6632c28`); Updates source link and diagnostics caption localized (`0f85649a`, three keys in 24 locales).
- Item 5, scale-aware chrome: `63f9582c`. Used rem accessors `theme::control_h()`, `header_h()`, `footer_h()`, `detail_rail_w()` (no `cx` needed; rem size follows the UI scale, the house pattern of `ContentWidth::rems`). Plan named them `(cx)`; this differs. Still `const`/pixel: `mouse/view.rs:99,106` (`SIDE_BY_SIDE_MIN_W`), `function_row.rs:101` (`KEYS_HORIZONTAL_RESERVE`), and the `DETAIL_RAIL_W`/`CONTROL_H` px constants themselves.
- Item 6, Add Device and Any mouse: `de55b528` (`pairing-cancel`, `any-mouse-shortcut-field` asserted inside their windows).

**Not done (reason)**
- Item 4 keyboard inspector height follows the window: `e95c83bd` capped the height, which moved the key board when a key was selected (`selecting_a_key_leaves_the_board_where_it_was`); reverted in `e442e8eb`. Needs a window-derived height passed into the panel.
- Item 4 lighting, camera and rail `assert_inside` tests: no fixture for a standalone light or a keyboard function row in the matrix harness. Only the Flow change has a test.
- Item 6 Settings: its sidebar and content belong to gpui-component's `Settings` widget; the window root is the only tag this crate can set.
- Item 4 aux-window minimum: left alone as instructed.
- Item 6 `truncated` on device-name tooltips is the only tooltip change; `truncated` tooltips show even when text fits.

**Remaining ignored matrix cases:** none (`grep '#\[ignore' screen_matrix.rs` is empty).

**Verification:** `DEVELOPER_DIR=… cargo test -p openlogi-desktop -p openlogi-ui`: 881 + 33 + 1 passed. `cargo check -p openlogi-desktop --all-targets` clean. Not run: clippy, screenshots, the app (no launch, per instruction). Pre-existing rustfmt drift remains in `home.rs`, `home/views.rs` and other files; my lines were checked.

### Chunk 6B (2026-11-12, worktree `reverent-babbage-e0e0bf`, master, no push)

**Done**
- 2.4 page tabs, commit `99ae7ff4` (core): tabs keep their natural width in `[56, 160]`, never narrower than 56. When they do not fit left of Close they scroll in a strip (`tab_layout` returns a `TabStrip`; the canvas carries `tab_strip` and `tab_scroll`, appended last with serde defaults). The selected tab is scrolled fully into view. The tab click target is only the visible part (`CanvasView::tab_hit`, `tab_at`); `tab_fades` says which side is clipped. `fit_into` moves the strip, not the tabs.
- 2.4 drawing and the pressed tile, commit `03062dca` (ui, overlay): `page_tabs` clips the strip and draws a soft fade per clipped side. `canvas_card_pressed` takes the pressed tile; `canvas_card` keeps its signature and passes none. The overlay picks a tile on mouse-up over the same tile; a release elsewhere cancels (`on_mouse_up_out`). Hold-to-switch cards are not interactive, so they have no tile targets and are unchanged.
- Tests: core property tests (`tab_strip_is_contiguous_and_clear_of_the_close_button`, `a_click_on_a_clipped_tab_part_picks_nothing`, 1..=6 pages, names to 32 chars, all cells and densities), core unit tests for scroll and clamp; overlay GPUI tests (click on a visible tab after scrolling, click in the clipped gap does nothing, press and release on a tile, press released off it); card render test with six long-named pages at 0.75, 1 and 1.5. Wire golden for `switcher_canvas` regenerated.
- Outside my list, forced by the appended fields: `openlogi-agent-core` (two struct literals in `switcher.rs` and `notices/tests.rs`) and `openlogi-ipc/tests/wire_format.rs`. Commit `99ae7ff4`.

**Not done (reason)**
- Screenshots: not taken (no screen capture in this chunk).
- `openlogi-agent-core` and `openlogi-desktop` were not built: the brief limits builds to core, ui and overlay. The two agent-core literal edits are unchecked by a compiler.
- No manual strip scroll: a clipped tab is reached by wheel paging or by the selection, as the brief asks.
- Clippy (`cargo-clippy` from the stable toolchain): no new lint in my hunks. The reported lines are pre-existing in `config/tests/per_app.rs`, `switcher_layout/appearance.rs`, `properties.rs:210`, `tests.rs:524` and `overlay/platform*`.

**Verification:** `cargo test -p openlogi-core -p openlogi-ui -p openlogi-overlay`: 697 + 94 + 34 + 1 passed. `cargo check -p openlogi-ui -p openlogi-overlay --all-targets`: clean. `cargo test -p openlogi-ipc --test wire_format`: 35 passed.

### Chunk 6A (2026-11-12, worktree `reverent-babbage-e0e0bf`, master, no push)

**Done (commits, oldest first)**
- Item 1, designer toolbar (4.5): `539a5d58`. The bar measures its text in the window font and moves profiles, then templates, then width into the View popover as plain buttons; undo, redo, Saved and Preview stay. `NARROW_W` removed. Matrix test checks the left group at 1000×640 in every locale (`designer-toolbar-left`). Unit tests cover the move order. Not verified on screen; the View popover sections are not rendered by any test.
- Item 2, page strip (4.5): `777c56eb`. Tabs scroll sideways in their own area; Add sits outside it. Test: six pages of 32-character names.
- Item 3, one undo history (4.7): `323d9f58`. The Look appearance is part of the model's page snapshot; the separate Look stack and its Undo button are gone. Test `look_changes_are_undone_one_step_at_a_time` rewritten; new test `a_layout_edit_and_a_look_change_undo_in_the_order_made`. Unused `look_undo` key removed from all locales: `48055c70`.
- Item 4, notices (4.7): `7332cdb4`, keys `673e3f2a`. Reset and "replace with template" show "Layout reset…" or "Layout replaced with …" with an Undo button when they change the draft. Tests: offers undo and undo restores; no change, no notice. The commit also formats the designer files it touches (`sidebar.rs` diff is mostly formatting).
- Item 5, presets (4.7): `6e9246cf`, keys `88942b95`. Twelve `switcher_designer.preset_*` keys in every locale, with English values (not translated). Row ids use the key.
- Item 6, key inspector (5.3): `60171b7a`. Column height = window height less `KEYS_VERTICAL_RESERVE` (min 320), passed to the overview and the panel. Test `the_inspector_column_takes_its_height_from_the_window`; `selecting_a_key_leaves_the_board_where_it_was` passes.
- Item 7, parity: `locale_files_have_the_same_keys` passes after each locale commit.

**Not done (reason)**
- Screenshots and an on-screen check of items 1, 2, 4 and 6: not permitted in this chunk.
- Item 6, panel list: `editor_scroll_list` (shared with the mouse panel) caps its own height, so the key panel does not fill the column. Changing it is a shared-helper change, left out.
- Item 1, row-selected toolbar: the matrix test runs with no selection, so the wider row group at 1000×640 is not asserted.
- Rustfmt drift remains in `screen_matrix.rs` and parts of `switcher_designer/tests.rs`, `function_row.rs` and `model.rs` that predate this chunk; only the lines written here were formatted.

**Verification:** `DEVELOPER_DIR=… cargo test -p openlogi-desktop -p openlogi-ui`: 889 + 34 + 1 passed, 0 failed. `cargo check -p openlogi-desktop --all-targets`: 0 errors (warnings are pre-existing). Not pushed.
