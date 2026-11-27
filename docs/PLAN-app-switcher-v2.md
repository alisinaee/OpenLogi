# Plan v2: App Switcher — make it good (design, behaviour, tests, CLI, free layout)

Status: ready to implement. Written 2026-11-10 for an implementer model (Haiku).
Read this whole file first. Do the phases **in order**. Do not stop between phases to
ask for confirmation; stop only on a **STOP IF**, and then write what you saw under
"Open problems" at the end of this file. After each phase run its **Proof**, rebuild,
restart the dev app yourself and **take the screenshots the phase asks for** (section
15). Never tell the user to run a command.

Plan v1 (`docs/PLAN-app-switcher-manager.md`) is implemented: widgets, badges, recipes,
templates, full screen, context rows, pages, profiles. The user looked at the result
and judged it "not cool". This plan fixes what is wrong and adds what is missing.
**Sections 1 and 2 of plan v1 (repository map and rules) still apply. Read them.**

## 0. What is wrong today (seen in the user's screenshots)

| # | Problem | Fixed in |
|---|---|---|
| 1 | Page tabs appear twice in the designer (a strip above the stage and the tab row in the card) | Phase 5 |
| 2 | Widget titles are clipped at the top ("CLOCK", "NETWORK"); "free of 995…" is cut | Phase 2 |
| 3 | The Close button sits on top of the last page tab | Phase 2 |
| 4 | The full-screen overlay has its content pushed to the left with large empty areas | Phase 2 |
| 5 | Now Playing with no player is a big empty box with a dash | Phase 2 |
| 6 | The Windows row lists 7 OpenLogi windows, all with the same name | Phase 2 |
| 7 | The designer draws every empty cell as a dark tile; "Hidden" is printed over tiles; "Show row / Hide row" are big text buttons | Phase 5 |
| 8 | The toolbar has a stepper that shows "—"; the full-screen choice is buried in the Inspector | Phase 5 |
| 9 | The app list contains system helpers (AddressBookUrlForwarder, AOSUIPrefPaneLauncher) | Phase 5 |
| 10 | One fixed dark look; no colours, no transparency, no glass | Phase 3 |
| 11 | Profiles are save/load snapshots, not "I am at work now" | Phase 4 |
| 12 | Almost no automated tests for the overlay, the card and the designer's interactions | Phase 1, then every phase |
| 13 | An AI agent or a script cannot change the switcher | Phase 8 |
| 14 | The layout is rows only | Phase 10 |

## 1. Facts verified on 2026-11-10 (in addition to plan v1 section 1)

- HEAD is `c2db24cc`. Five modified files under `crates/openlogi-desktop/src/`
  (`platform/registration*`, `runtime.rs`, `state/settings.rs`) belong to other work:
  **do not touch, stage or revert them**. Stage files by name.
- `PROTOCOL_VERSION` is 45, released is 44: **join 45, never bump**. Wire types are
  append-only (new enum variants last, new struct fields last).
- Config today (`crates/openlogi-core/src/config/settings.rs` ~340–354):
  `app_switcher_rules`, `app_switcher_layout: SwitcherLayout`,
  `app_switcher_pages: Vec<SwitcherPage>`, `app_switcher_profiles: Vec<SwitcherProfile>`.
  The last three exist only on this branch; no release has them.
- `SwitcherLayout`: `cell, columns, labels, titles, never_show, rows, presentation`.
  `Row`: `id, kind, name, enabled, height, fill, block, tiles, when, locked`.
  `Tile`: `col, line, w, h, content, locked`.
- Constants in `switcher_layout.rs`: `PAD 14`, `ROW_GAP 10`, `TITLE_H 18`,
  `TITLE_GAP 4`, `TAB_BAND_H 28`, `TAB_GAP 6`, `MAX_ROWS 8`, `MAX_LISTS 5`,
  `MAX_TILES 160`, `MAX_PAGES 6`, `MAX_PROFILES 12`, `MAX_COLUMNS 24`.
- Geometry: `SwitcherLayout::geometry_paged(filter, pages)` (line ~622) and
  `tab_rects` (~901). `self.columns` is used in 6 places in the layout code.
- Card: `crates/openlogi-ui/src/switcher_card.rs` — `canvas_card` (L551),
  `tile_face` (L277), `widget_face` (L419–502), `page_tabs` (L506), `badge_pill`
  (L254). All colours are `const Hsla` at the top of the file.
- Overlay: `crates/openlogi-overlay/src/app_switcher.rs` — `frame_for` (L275) handles
  `Presentation::FullScreen`; Close button L201–220 (`top 10, right 10, size 26`);
  `BACKDROP 0.45`; `OPEN_FADE 120 ms`. The switcher window never sets
  `window_background`. Other overlay windows use
  `WindowBackgroundAppearance::Transparent` (`ring.rs:347`, `notice.rs:170`).
- gpui is `gpui-pre =0.3.4`. `test-support` is enabled for `openlogi-desktop` and
  `openlogi-overlay`. Existing `#[gpui::test]` examples: `crates/openlogi-overlay/src/ring.rs:539`,
  `lock_key.rs:203`, and `gallery_renders_without_application_state` in
  `crates/openlogi-desktop/src/ui/components/gallery.rs`.
- Tests today: core layout 57, designer model 23 (no interaction), card 4, overlay
  switcher **0**, `agent-core/src/switcher.rs` **0**, dock badges 0. No `proptest`,
  `insta` or `rstest` is a direct dependency (`proptest 1.11.0` is in `Cargo.lock`).
- Designer files: `switcher_designer.rs` + `switcher_designer/{toolbar,stage,sidebar,
  model,sources,pages,profiles,recipes,script_form,tests}.rs`. Context menus exist:
  `row_menu`, `row_body_menu`, `item_menu`, `tile_menu` in `stage.rs`. The toolbar's
  "—" is the row-height read-out when no row is selected (`toolbar.rs` ~L182).
- Installed apps: `discover_installed` → `installed_from` in
  `crates/openlogi-desktop/src/windows/settings/pinned_apps.rs` (L17–50); no filter.
- The agent lists every window (`ObservableSwitcher::sources`, `switcher.rs` L224–240);
  it does not group by app and does not drop OpenLogi's own windows. Window titles are
  always empty (reading them needs Screen Recording).
- CLI: `crates/openlogi-cli/src/cmd.rs` `enum Command` (L21–47). `openlogi config`
  (`cmd/config.rs`, `config/{doc,schema,bindings,tests}.rs`) validates, saves
  atomically, asks the agent to reload, and prints a JSON envelope
  (`super::api::envelope`). There is no `switcher` command.
- The agent skill shipped to users is one embedded file:
  `crates/openlogi-core/assets/agent-skill/SKILL.md` (169 lines), installed by
  `openlogi agent-skill install`.
- Left over from plan v1 (fix in Phase 1):
  `crates/openlogi-cli/src/cmd/fixture/record_profile/tests.rs` `TestAgent` lacks
  `switcher_pick`, `switcher_close`, `switcher_page`, so the CLI test target does not
  compile.
- The user's dev config has a page literally named `Page {number}` (made before commit
  `658e2292` fixed the placeholder) and two pages named `Work copy`. They are data, not
  a code bug. Phase 5 makes a duplicated page get a unique name.

## 2. Design principles (decide with these when the plan is silent)

1. **Lazy user first.** A good result must take three clicks: pick a template, pick a
   theme, done. Every power feature is one level deeper, never in the way.
2. **What you see is what you get.** The designer's stage is the real card. Nothing is
   drawn on the stage that the overlay does not draw, except edit handles that appear
   on hover or selection.
3. **One owner.** Geometry in `openlogi-core::switcher_layout`. Colours in one
   `Appearance → Palette` function. Edits in `switcher_layout/edit.rs`; the designer
   and the CLI both call them.
4. **A test with every change.** No phase is done without the tests it lists.
5. **Calm by default.** No element on the idle overlay that carries no information:
   no empty tiles, no placeholder dashes, no outlines without a purpose.

## 3. Phase 1 — Test foundation (before any redesign)

Goal: a safety net, so later phases cannot break the layout silently.

1. Make the workspace compile for tests: add the missing methods to `TestAgent` in
   `crates/openlogi-cli/src/cmd/fixture/record_profile/tests.rs`.
   Proof: `cargo check --workspace --all-targets`.
2. Add `proptest` as a dev-dependency of `openlogi-core`
   (`cargo add --dev proptest@1.11.0 -p openlogi-core`; `Cargo.lock` must still hold
   one proptest version). New file
   `crates/openlogi-core/src/switcher_layout/properties.rs` (`#[cfg(test)] mod properties;`):
   - a generator `arb_layout()` for valid layouts (columns 4..=24, 1..=6 rows, random
     tiles placed with `place_first_free`, so they are valid by construction);
   - **geometry**: no two tile rectangles of one view overlap; every tile is inside
     its row body; every row body is inside `(w, h)`; tab rectangles never overlap;
   - **edits**: a random sequence of edit operations (each `pub fn` in `edit.rs`,
     random arguments) leaves a layout for which `validate()` is `Ok`; an operation
     that returns `Err` leaves the layout unchanged;
   - **round trip**: `toml` serialize → deserialize gives the same layout;
   - **pointer**: `nearest_tile` is `Some` whenever the view has a tile, and
     `CanvasSelection::motion` never selects a tile index out of range.
3. Unit tests for the files that have none: `switcher_layout/view.rs`
   (`entries_for` per row kind, `never_show`, `block`, `when`, badges and readings
   copied, `set_readings`), `switcher_layout/widget.rs` (`interval`, validation),
   `crates/openlogi-agent-core/src/switcher.rs` (`SwitcherTarget::of` for every
   `ViewEntry`; `pin` twice closes; `pick` with a bad row or slot is `None`).
   `ObservableSwitcher` calls `openlogi_inject` directly, so for `sources()` extract
   the pure part (filtering windows by rules, collecting icon ids) into a function
   that takes the raw windows as an argument and test that.
4. Overlay GPUI tests, new `#[cfg(test)] mod tests` for
   `crates/openlogi-overlay/src/app_switcher.rs`, written like `ring.rs:539`:
   - a `Panel` with an interactive sample view (`SwitcherSources::sample()`) renders;
   - a click on a tile sends `OverlayCommand::PickSwitcherTile { row, slot }` with the
     right ids; a click on Close sends `CloseSwitcher`; a click on a tab sends the
     page command;
   - `frame_for` (pure): Card gives the layout size capped at 80%; FullScreen gives
     the usable area.
5. Card render smoke test in `crates/openlogi-ui` (add `gpui` `test-support` as a
   dev feature there if needed): `canvas_card` renders without panic for each
   `Template` at scale 0.5, 1.0 and 2.0. Every later phase extends this matrix
   (themes, free layout).
6. Designer GPUI test in `switcher_designer/tests.rs`: the window opens with sample
   sources and no agent (see how `gallery_renders_without_application_state` builds
   state), and renders with each sidebar tab selected.

**STOP IF** a GPUI test cannot open a window in the test context of this gpui
version. Keep the pure tests, write the blocker down, and continue.

**Proof:** `cargo test -p openlogi-core switcher_layout`,
`cargo test -p openlogi-agent-core switcher`, `cargo test -p openlogi-overlay app_switcher`,
`cargo test -p openlogi-ui`, `cargo test -p openlogi-desktop switcher_designer`.
Commits: one per item, `test(core): …`, `test(overlay): …`, `fix(cli): …`.

## 4. Phase 2 — Card and behaviour fixes

Each item ends with a test. Files: `switcher_layout.rs`, `view.rs`,
`switcher_card.rs`, `app_switcher.rs` (overlay), `agent-core/src/switcher.rs`.

1. **Widget text clipping.** In `widget_face` give the title an explicit line height
   and `flex_none` so `justify_between` cannot squeeze it: title box height
   `14 * scale`, `line_height(px(14 * scale))`; padding `8 * scale`. Hide the title
   when the tile is shorter than `44 * scale` (primary only). Hide the secondary when
   shorter than `64 * scale`. Extract these decisions into one pure function
   `widget_parts(w, h, scale) -> WidgetParts { title, secondary, primary_px }` and
   table-test it; `widget_face` only draws.
2. **Storage wording.** `Storage`: primary `106 GB`, secondary `free`. `Memory`:
   primary `78%`, secondary `19 / 24 GB`. Short strings never truncate at 1×1.
   (Sampler: `crates/openlogi-agent-core/src/live/system.rs`; update its tests.)
3. **Unavailable widgets.** A widget with `Freshness::Unavailable` draws its title and
   one muted line from a locale key (`app_switcher.nothing_playing`,
   `app_switcher.unavailable`), not a dash. The overlay passes the text through a new
   callback like `widget_title`. No 55% dimming.
4. **Close button.** `tab_rects` leaves `TAB_TRAILING = 36` px free at the right end
   of the tab band (constant beside `TAB_GAP`), so the button never covers a tab.
   Without tabs the button stays at the corner. Property test: no tab rectangle
   intersects the button's rectangle.
5. **Own windows and grouping.** New `Row` field (appended)
   `windows: WindowsMode` — `PerApp` (default) or `PerWindow`:
   - `PerApp`: one tile per app, in order of the app's front-most window; choosing it
     activates that window. This is what Cmd-Tab does and what the user expects while
     window titles are unreadable.
   - Always drop windows whose app id is OpenLogi's own (the desktop app and the
     overlay; read the bundle ids from where the bundle identity is defined, do not
     hard-code a second copy).
   - Do the grouping in the pure function extracted in Phase 1 item 3. Tests: two
     windows of one app give one tile in `PerApp`, two in `PerWindow`; own windows are
     dropped in both.
6. **Centred automatic rows.** New `Row` field (appended) `align: RowAlign` — `Centre`
   (default) or `Start`. For an automatic row with `fill` on, the filled tiles are
   shifted right so the block of filled tiles is centred in the row
   (`entries_for`/geometry in core; whole cells only). List rows ignore it.
   Property test: centred tiles stay inside the row and keep their order.
7. **Card hugs content in full screen.** `frame_for` already scales the card. Make the
   card itself centred in the window on both axes (it is), and add layout option
   `SwitcherLayout.full_scale: FullScale` (appended) — `Fill` (today: scale up to 80%)
   or `Natural` (keep scale ≤ 1.0, only the backdrop covers the screen). Default
   `Natural`: a huge scaled card is what looked bad.
8. **Where the pointer starts.** `SwitcherLayout.start: StartOn` (appended) —
   `First` (today) or `Previous`: the second tile of the first `Windows` row, so a
   quick hold-and-release switches to the previous app like Cmd-Tab. Default
   `Previous`. Implement in `CanvasSelection::open`; fall back to `First` when there
   is no such tile. Tests for both.
9. **Scroll wheel changes page** in click mode: `on_scroll_wheel` on the overlay
   `Panel` sends the existing page command for the next or previous page (one step
   per 120 ms, so one flick is one page). GPUI test.
10. **Escape closes** the click-mode overlay if the window can take key events; see
    Phase 7 for full keyboard control. If it cannot, skip here.

Every new field changes the wire: update the `switcher_canvas` golden and the
`/// v45:` note in the same commit.

**Proof:** the tests above, then screenshots of: the Dashboard template in card mode,
the same in full screen, and a layout with page tabs in click mode.

## 5. Phase 3 — Appearance: themes, colours, transparency, glass

### 5.1 Model (core, new file `switcher_layout/appearance.rs`)

```rust
/// How the overlay looks. One per profile, shared by its pages.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    /// The base colours.
    pub theme: Theme,
    /// The accent: selection, running dot, level bars.
    pub accent: Accent,
    /// What is behind the tiles.
    pub material: Material,
    /// Card opacity in percent, `20..=100`. Used by `Translucent` and `Frosted`.
    pub opacity: u8,
    /// Corner roundness.
    pub corners: Corners,
    /// How tiles are drawn.
    pub tiles: TileStyle,
    /// Space around and between things.
    pub density: Density,
}
pub enum Theme { Graphite /* today, default */, Midnight, Slate, Paper /* light */, Mono }
pub enum Accent { Blue /* default */, Purple, Pink, Red, Orange, Yellow, Green, Teal, Graphite, Custom(Rgb) }
pub struct Rgb { pub r: u8, pub g: u8, pub b: u8 }
pub enum Material { Solid /* default */, Translucent, Frosted }
pub enum Corners { Sharp, Soft /* default */, Round }
pub enum TileStyle { Filled /* default */, Outlined, Bare /* icon and label only */ }
pub enum Density { Compact, Regular /* default */, Roomy }
```

All enums: `Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize`,
`snake_case`. `Appearance` has no floats, so add `Eq` too. Validation: `opacity` in
`20..=100`.

`Density` is geometry, so core owns it: `PAD`, `ROW_GAP`, the cell gap and the tile
padding become functions of `Density` (Compact 10/8/−2/3, Regular 14/10/±0/4,
Roomy 20/14/+2/6 for pad / row gap / gap delta / tile padding). Replace the constants
with one `Metrics` struct built by `Metrics::of(cell, density)` and used by every
geometry function. Property tests from Phase 1 must pass for all three.

Until Phase 4 gives profiles their own appearance, store it as
`SwitcherLayout.appearance` is **wrong** (per page). Do Phase 4's config type first if
that is easier; the two phases may be swapped, but both must end as described.

### 5.2 Palette (ui, one owner)

In `switcher_card.rs` replace the colour constants with

```rust
/// Every colour and radius the card uses, derived from an appearance.
pub struct Palette { pub card: Hsla, pub border: Hsla, pub tile: Hsla, pub tile_selected: Hsla,
    pub action: Hsla, pub accent: Hsla, pub label: Hsla, pub text: Hsla, pub glyph: Hsla,
    pub alert: Hsla, pub backdrop: Hsla, pub card_radius: f32, pub tile_radius_cap: f32 }
impl Palette { pub fn of(appearance: &Appearance) -> Self }
```

`Graphite` + `Blue` + `Solid` + `Soft` + `Filled` must give **exactly today's
colours** (test it against the old constant values before deleting them).
`CanvasView` gains `appearance: Appearance` (appended); `canvas_card` builds the
palette from it. Nothing else in the workspace may hold a switcher colour: the
designer's stage chrome uses the desktop `ui::theme::Palette` only for its own
handles.

| Theme | card | tile | text |
|---|---|---|---|
| Graphite | l 0.11 | l 0.20 | l 0.92 |
| Midnight | h 0.63 s 0.30 l 0.09 | h 0.63 s 0.22 l 0.17 | l 0.94 |
| Slate | h 0.58 s 0.10 l 0.16 | h 0.58 s 0.08 l 0.25 | l 0.93 |
| Paper | l 0.96 | l 1.00 | l 0.13 |
| Mono | l 0.00 | l 0.10 | l 1.00 |

Check text contrast for each theme with a test: contrast ratio of `text` on `tile`
and `label` on `card` is at least 4.5 (write a small WCAG ratio helper in the test
module). `TileStyle::Outlined`: transparent fill, 1 px `border`. `Bare`: no fill, no
border; the selected tile still gets the accent outline and a 10% accent fill.

### 5.3 Transparency and glass (overlay)

- `Translucent`: the card colour's alpha is `opacity / 100`. The switcher window must
  set `window_background: WindowBackgroundAppearance::Transparent` (it does not set it
  today; do it where the options from `placement.openings()` are consumed, as
  `ring.rs:347` does).
- `Frosted`: the same alpha, plus `WindowBackgroundAppearance::Blurred` on macOS.
  - Full screen: the whole screen blurs behind a transparent backdrop. This is the
    Launchpad look and it has no shape problem. Draw the backdrop at alpha 0.20 here.
  - Card: the window is the card's bounding box, so the blur may show **square
    corners** around the rounded card. Build it, take a screenshot over a bright
    wallpaper, and look.
  - Off macOS, `Frosted` behaves as `Translucent`.

**STOP IF** the card-mode screenshot shows square blurred corners. Then make
`Frosted` use the blur only in full screen and behave as `Translucent` in card mode,
say so in the Appearance tab with one line of help text, and note it. Do not write
`NSWindow`/`CALayer` FFI to mask the window in this plan.

### 5.4 Designer: an Appearance tab

A fifth sidebar tab "Appearance": theme cards (each a 96×60 px live mini card drawn
with `canvas_card` at small scale), nine accent swatches plus a colour field for
`Custom`, material segmented control, an opacity slider (shown unless `Solid`),
corners, tile style, density. Every change is an undo step and shows on the stage at
once.

**Tests:** palette equality with the old constants; contrast per theme; validation of
`opacity`; card smoke test matrix × every `Theme` × every `TileStyle`.
**Proof:** screenshots of the real overlay in Graphite, Paper and Midnight, and one
with `Frosted` full screen.

## 6. Phase 4 — Profiles that mean something

Today a profile is a snapshot you save and load. The user wants "Work" and "Home",
each with its own pages and look, and to switch between them.

### 6.1 One config owner

Replace the three branch-only fields with one (they were never released, so this is
a rename, not a compatibility layer):

```rust
/// `AppSettings.app_switcher`
#[serde(default, deny_unknown_fields)]
pub struct SwitcherSetup {
    /// Index into `profiles` of the profile in use.
    pub active: usize,
    /// At least one, at most `MAX_PROFILES`.
    pub profiles: Vec<SwitcherProfile>,
}
#[serde(deny_unknown_fields)]
pub struct SwitcherProfile {
    pub name: String,
    #[serde(default)]
    pub appearance: Appearance,
    /// At least one, at most `MAX_PAGES`. Page 1 is `pages[0]`.
    pub pages: Vec<SwitcherPage>,
}
pub struct SwitcherPage {
    pub name: String,
    pub layout: SwitcherLayout,
    /// Open on this page when one of these apps is in front. Empty for never.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<String>,
}
```

- Keep `app_switcher_layout`, `app_switcher_pages`, `app_switcher_profiles` readable
  only: `#[serde(default, skip_serializing)]`. One function
  `SwitcherSetup::from_legacy(layout, pages, profiles)` builds the setup when
  `app_switcher.profiles` is empty: profile "Default" from the live layout and pages,
  then each saved profile. Test it with the three shapes (nothing stored; layout
  only; layout + pages + profiles). `pinned_apps` and `app_switcher_rules` keep
  feeding `SwitcherLayout::resolve` as today.
- `SwitcherSetup::validate`, `active_profile()`, and edit methods `add_profile`,
  `duplicate_profile`, `rename_profile`, `remove_profile` (never the last one),
  `set_active`. A duplicated profile or page gets a unique name: "Work 2", "Work 3".
- Remove `AppState::commit_switcher_layout` leftovers; the designer saves the whole
  setup through one `commit_switcher_setup`. (`state/settings.rs` is one of the five
  files with foreign edits: add your method in `state/switcher_pages.rs` or a new
  `state/switcher.rs`, and leave `settings.rs` alone.)
- Agent: `SwitcherInputs` carries the active profile's pages and appearance
  (`publish_switcher_inputs` in `orchestrator.rs`).

### 6.2 Switching

- Designer toolbar: the Profiles button becomes a **profile switcher**: the active
  profile's name with a menu — one item per profile (check mark on the active one),
  then New, Duplicate, Rename, Delete. Edits always go to the active profile and
  autosave. There is no separate "Save as profile" any more.
- Overlay: when the setup has more than one profile, the tab band shows a small chip
  with the active profile's name at its left; in click mode, clicking it cycles to
  the next profile (new IPC method `switcher_profile(index)`, appended last; it sets
  `active`, saves the config and re-pins).
- New action for buttons and tiles is **not** added (no new `Action` variant). A tile
  can switch profile through the CLI of Phase 8:
  `openlogi switcher profile use Work` as a shell-command tile.
- Page `when`: `snapshot` picks the first page whose `when` contains the frontmost
  app, else page 1.

**Tests:** setup validation and edit methods; `from_legacy`; config TOML round trip in
`crates/openlogi-core/src/config/tests/app_settings.rs`; designer model tests for
switching the active profile (one undo step each); wire golden for any new field.
**STOP IF** the legacy read makes `deny_unknown_fields` on `AppSettings` reject the
user's existing dev config (`~/.config/openlogi-dev/config.toml`). Fix the read, do
not delete the user's config.

## 7. Phase 5 — Designer UX for a lazy user

Load the skills `gpui-kit-design-guides` and `testing-openlogi-ui` before this phase.

1. **First run.** When the active profile is the untouched default, the designer opens
   with a centred sheet "Start from a template": a grid of template cards (live mini
   cards, name, one line of description) and "Start empty". Choosing one applies it
   and closes the sheet. The toolbar's Templates button opens the same sheet.
2. **One tab row.** Delete the separate page strip (`pages.rs` `page_strip`). The
   card's own tab row on the stage becomes the page control: click to switch,
   double-click to rename in place, right-click for the menu that `tab_menu` has now
   (rename, duplicate, move, delete), and a `+` after the last tab. A profile with one
   page shows a quiet "+ Add page" chip above the card instead, because the overlay
   then has no tab row.
3. **Quiet stage.** Empty cells are not drawn. While a drag is in progress, the row
   under the pointer shows a dot at each free cell's centre and the target outline.
   An empty list row shows one dashed outline with "Drop here or press +".
4. **Rows.** Replace the "Show row / Hide row" text buttons with one row handle at the
   left edge of each row, visible on hover or selection: grip (drag to reorder), eye
   (toggle), lock, and "⋯" (the row menu). A hidden row collapses to a 24 px bar with
   its name and an eye icon. No "Hidden" text over tiles.
5. **Add anything fast.** Every free cell shows a `+` on hover. Clicking it, or
   pressing ⌘K, opens the **Add palette**: one search field over four groups — Apps,
   Actions, Widgets, Recipes — with keyboard navigation and Enter to place at that
   cell (or at the first free cell of the selected row). The sidebar's Apps, Actions
   and Widgets tabs become one "Library" tab with the same search and group chips;
   dragging from it still works. This is the answer to "better GUI for adding
   shortcuts and apps".
6. **Shortcut in an app** (open problem from v1): build a small key-capture control in
   `crates/openlogi-desktop/src/ui/components/` — a focused field that turns the next
   key-down with modifiers into a `KeyCombo` — and use it in the recipe row and in the
   Actions Ring's `shortcut_editor`, replacing its text box (one owner). Add it to the
   component gallery.
7. **Inspector follows selection.** Selecting a tile or a row switches the sidebar to
   the Inspector; clicking empty stage shows the page's settings (columns, cell size,
   labels, titles, presentation, full-screen scale, start-on). Remove the
   presentation toggle's only home in the Inspector by also adding "Card | Full
   screen" to the toolbar's View menu.
8. **Toolbar.** Hide the row-height stepper when no row is selected (no "—").
   Add a **Preview** button: asks the agent to open the real overlay in click mode
   (new IPC method `switcher_preview()`, appended; it calls `pin`).
9. **Apps list.** In `installed_from`, keep only apps whose bundle path is under
   `/Applications`, `/System/Applications` or `~/Applications` (any depth), and drop
   anything under a `CoreServices` or `PrivateFrameworks` folder. Pure function,
   table test with the two helper names from the screenshot.
10. **Context menus.** One builder per target, same order everywhere, with icons and
    a danger style for destructive items:
    - tile: Open inspector · Size ▸ · Change icon… · Rename… · Duplicate · Lock ·
      Move to page ▸ · Remove
    - app tile adds: Never show this app · Add a row only for this app
    - row: Rename… · Show only in ▸ · Windows: per app / per window · Align ▸ ·
      Insert line · Lock · Hide · Delete
    - empty cell: Add… (palette) · Paste · Insert line here
    - page tab: Rename · Duplicate · Open on apps ▸ · Move left/right · Delete
    Add edit ops `duplicate_tile` and `move_tile_to_page` in core with tests.
    ⌘C/⌘V/⌘D/Delete/arrow keys act on the selected tile.
11. **Motion.** Tiles already animate between rectangles (`Motion` in
    `switcher_designer.rs`). Use one curve and one duration everywhere: 160 ms
    ease-out. A dropped tile settles from the pointer to its cell; a removed tile
    fades for 120 ms; a new tile scales from 0.9. No animation longer than 200 ms.

**Tests:** GPUI tests for: palette opens on ⌘K, typing filters, Enter places a tile;
double-click on a tab starts rename; the row eye toggles `enabled`; a simulated drag
(`simulate_mouse_down/move/up`) moves a tile one cell; each context menu contains its
items in order. Pure tests for the app filter and the two new edit ops.
**Proof:** screenshots of the first-run sheet, the idle stage, a drag in progress,
the Add palette, and the tile context menu, in light and dark app themes.

## 8. Phase 6 — Per-app rows and pages made easy

The model exists (`Row.when`, and `SwitcherPage.when` from Phase 4). This phase is
discoverability:

- Apps list and app tile context menu: "Add a row only for this app" creates a list
  row named after the app with `when = [app]`, selects it and opens the Add palette.
- A context row shows a small chip with the app's icon in its handle. The stage has a
  "Preview as: ‹app›" picker in the toolbar's View menu; it sets the frontmost app
  used for the designer's view, so context rows and pages can be seen without
  switching apps. Default: show all.
- Starter content: when a context row is created for a known browser (Safari, Chrome,
  Arc, Firefox, Edge, Brave — bundle ids in one table in core) offer "Add browser
  shortcuts" (New tab, Close tab, Reopen tab, Reload, Back, Forward); for a terminal
  (Terminal, iTerm2, Ghostty, WezTerm) offer nothing automatic, only the Run in
  Terminal recipe at the top of the palette.

**Tests:** creating the row is one undo step; `view` with a frontmost app shows or
hides the row (exists; extend for pages); the browser table has no duplicate ids.

## 9. Phase 7 — Overlay behaviour

1. **Selection that moves.** In hold mode the accent outline slides from the old tile
   to the new one in 90 ms instead of jumping (animate the outline's rectangle in
   `Panel`, keyed by the cursor; the tiles do not move).
2. **Page change** cross-fades in 120 ms.
3. **Keyboard in click mode**: arrows move the selection (nearest tile in that
   direction — pure function `CanvasView::neighbour(cursor, Direction)` in core, with
   tests), Enter chooses, Escape closes, 1–6 choose a page, Tab cycles pages.
4. **Type to filter** in click mode: letters dim every app and action tile whose name
   does not contain the typed text and move the selection to the first match;
   Backspace edits; the text shows in a small pill at the bottom of the card.
5. **Right-click on an overlay tile** (click mode) opens a small menu drawn inside
   the card: for an app — Open, Hide, Quit, Show in Finder; for a window tile — the
   same; for a script widget — Run now. New IPC method
   `switcher_tile_command(row, slot, TileCommand)` appended, `TileCommand` a new
   wire enum (`Open, Hide, Quit, Reveal, Refresh`). Agent side in
   `openlogi-inject`: `hide_app` and `quit_app` through `NSRunningApplication`
   (`hide()`, `terminate()`) beside `activate_app` in `app_focus.rs`, facade
   functions with a no-op elsewhere; Reveal is `open -R <bundle path>`.
6. **Haptic tick.** The Actions Ring already plays a haptic on hover for devices that
   support it (the coalescing player in `crates/openlogi-agent/src/server.rs`, near
   `switcher_close`). Play the same light tick when the hold-mode selection changes.

**STOP IF** (items 3, 4) the overlay's pop-up window cannot receive key events
without becoming the active app — that would change the frontmost app and break
context rows. Then skip 3 and 4 and note it. **STOP IF** (item 6) the haptic player
cannot be reached from the hold runtime without a new dependency between crates;
skip it and note it.

**Tests:** `neighbour` table tests; filter matching (pure); GPUI tests for arrow +
Enter and for the right-click menu sending `TileCommand::Quit`; golden for the new
method and enum.

## 10. Phase 8 — CLI and agent skill

Goal: an AI agent or a script can read and change everything the designer can.

### 10.1 `openlogi switcher`

New `Command::Switcher` in `crates/openlogi-cli/src/cmd.rs`, module
`cmd/switcher.rs` (+ `switcher/` children). Follow `cmd/config.rs` exactly for
`--config <PATH>`, `--no-reload`, the JSON envelope, atomic save and agent reload.
Every edit calls the core edit ops; **no layout logic in the CLI**.

| Command | Does |
|---|---|
| `switcher show [--json] [--profile N]` | The whole setup, or one profile |
| `switcher schema` | JSON Schema of `SwitcherSetup` (see how `config/schema.rs` builds its schema and reuse it) |
| `switcher apply (--file F \| --stdin) [--dry-run]` | Validate a whole setup or one profile (JSON or TOML), then save |
| `switcher validate (--file F \| --stdin)` | Validate only; errors carry a code and a path |
| `switcher profile list \| add NAME \| use NAME \| duplicate NAME \| rename OLD NEW \| remove NAME` | |
| `switcher page list \| add NAME \| rename N NAME \| remove N \| when N [--app ID]…` | In the active profile, or `--profile` |
| `switcher row list \| add (--list NAME \| --windows \| --recent \| --most-used) \| remove ID \| set ID [--height N] [--hidden] [--when ID]…` | `--page N`, default 1 |
| `switcher tile list` | Every tile with `row`, `index`, position, size and content |
| `switcher tile add --row ID (--app ID \| --command CMD \| --terminal CMD \| --shortcut NAME \| --url URL \| --key CHORD [--in-app ID] \| --widget KIND) [--at COL,LINE] [--size WxH] [--label T] [--icon NAME]` | Uses `recipe::*`; without `--at`, first free cell |
| `switcher tile move \| resize \| remove --row ID --index N …` | |
| `switcher template list \| apply NAME [--page N]` | |
| `switcher theme show \| set [--theme T] [--accent A] [--material M] [--opacity N] [--corners C] [--tiles S] [--density D]` | |
| `switcher open \| close` | Preview the real overlay (IPC `switcher_preview` / `switcher_close`) |
| `switcher catalog apps \| widgets \| icons \| actions` | What can be put in a tile: installed apps with ids, widget kinds, icon names, preset actions |
| `switcher agent-guide` | Prints the guide of 10.2 |

Errors: one `error.code` per `LayoutError` variant (snake case) with a human message
that says what to do next. `--dry-run` prints the resulting setup and saves nothing.

### 10.2 Skill

- Extend `crates/openlogi-core/assets/agent-skill/SKILL.md` with a section
  "App switcher" of at most 40 lines: what the switcher is, the loop
  (`show --json` → edit → `apply --dry-run` → `apply` → `open`), the ten most useful
  commands with one example each, and "run `openlogi switcher agent-guide` and
  `openlogi switcher schema` before anything unusual".
- `agent-guide` prints a longer embedded Markdown file
  (`crates/openlogi-core/assets/agent-skill/switcher-guide.md`): the model in plain
  words (profile → pages → rows or zones → tiles), every tile kind with a JSON
  example, six worked recipes (Cmd-Tab strip; a Work profile; "New tab only in Arc";
  a VPN status tile from a script; a glass dashboard; export and import), limits, and
  safety rules (always `--dry-run` first; never remove the last profile; script tiles
  run shell commands, so show the command to the user before adding it).
- Update `docs/USAGE.md` and document the schema in `docs/CONFIGURATION.md`.

**Tests:** copy the pattern of `cmd/config/tests.rs` (temporary config file,
`--config`): each subcommand's happy path and one error path; `apply --dry-run`
writes nothing; `apply` of an invalid setup changes nothing; a `show --json` →
`apply --stdin` round trip is a no-op; every `LayoutError` variant maps to a distinct
code (exhaustive match, no `_`). Test that every command named in `SKILL.md` and
`switcher-guide.md` parses with clap (extract the lines that start with
`openlogi switcher` from the embedded files and run the parser on them).

## 11. Phase 9 — Templates worth choosing

Replace the three plain templates with eight designed ones. Each is a function in
`switcher_layout/templates.rs` returning a full profile part: pages + appearance.
`Template::ALL` drives the sheet, the CLI and the tests.

| Template | Idea |
|---|---|
| **Switcher** | One centred row of running apps, XL cells, no titles. Cmd-Tab, but yours |
| **Dock** | Open apps, then a row of favourites; compact; `Bare` tiles |
| **Launcher** | Windows, Recent, and a 2-line Favourites list; `Soft`, Graphite |
| **Dashboard** | Apps in the middle, Clock/CPU/Memory/Storage/Network around them; Midnight |
| **Glass board** | Full screen, `Frosted`, roomy: big clock, apps, now playing |
| **Developer** | Page 1 apps; page 2 "Tools": Run in Terminal tiles (empty examples), CPU, memory, Wi-Fi name script, a row shown only in the terminal |
| **Focus** | Two pages: Work and Break, each a short list; Paper theme |
| **Command centre** | Free layout (Phase 10): windows strip on top, widgets column at the right, favourites grid at the left. Add this one in Phase 10 |

Rules: every template validates; no template leaves an automatic row and a list row
both empty; widgets are at least 2×1 except in Compact; names and descriptions are
locale keys. The template sheet draws each with the real renderer and sample sources.

**Tests:** every template validates and renders in the smoke matrix; no two templates
are equal; the screenshot of the sheet is taken and looked at.

## 12. Phase 10 — Free layout (zones)

The user wants to "draw a rectangle and say: recent apps go here". Today a row is
always as wide as the card. A **zone** is a row with a position and a width on the
page grid. Rows mode stays the default; nothing changes for existing layouts.

### 12.1 Model (core)

- `SwitcherLayout.arrangement: Arrangement` (appended) — `Stacked` (default: today)
  or `Free`.
- `Row.zone: Zone` (appended, `#[serde(default)]`):
  `pub struct Zone { pub col: u8, pub line: u8, pub w: u8 }`. Used only in `Free`.
- One helper `SwitcherLayout::row_columns(&self, row) -> u8`: `self.columns` in
  `Stacked`, `row.zone.w` in `Free`. Replace the six `self.columns` uses that are
  about a row's own width (tile validation, `effective_tiles`, edit ops) with it.
  Phase 1's property tests must still pass unchanged for `Stacked`.
- Limits: `MAX_LINES = 24` page lines; zones inside `0..columns`; `zone.w >= 1`; zones
  do not overlap (`LayoutError::ZoneOverlap`, `ZoneOutside`, appended).
- Automatic zones (Windows, Recent, Most used) may be any size; their slots fill the
  zone left to right, top to bottom, as today.

### 12.2 Geometry (still the single owner)

`geometry_paged` branches on `arrangement`. `Free`:

- columns share one grid: `x(col) = PAD + col * (cell + gap)`.
- lines share one grid with title bands: `y(line) = top + line * (cell + gap) +
  bands(line) * (TITLE_H + TITLE_GAP)`, where `bands(line)` counts the distinct
  lines `<= line` at which a titled zone starts (0 when titles are hidden) and `top`
  is `PAD` plus the tab band.
- a zone's body is `x(zone.col) .. x(zone.col + zone.w - 1) + cell` by
  `y(zone.line) .. y(zone.line + height - 1) + cell`; its title sits in the band
  above its first line, as wide as the zone.
- a tile's rectangle uses the same `x` and `y` with page coordinates
  (`zone.col + tile.col`, `zone.line + tile.line`), so tiles of neighbouring zones
  stay aligned even when a band passes through a tall zone.
- the card is as tall as the lowest used line.

The result is the same `Geometry` type, so the view, the card, the pointer and the
overlay need **no change**.

- Edit ops (with tests): `set_arrangement` (to `Free`: stack the rows into zones of
  full width, keeping order; to `Stacked`: order rows by `(line, col)`, widen each to
  the page — refuse with `LayoutError::TileOutsideRow` handled by first widening the
  page if a zone is wider than... no: a zone is never wider than the page, so this
  always works), `add_zone(kind, col, line, w, height)`, `move_zone(id, col, line)`,
  `resize_zone(id, w, height)` (refuses when a tile would fall outside),
  `page_cell_at(geometry, x, y) -> Option<(u8, u8)>`.
- Property tests: for `Free` layouts from a new generator, every Phase 1 geometry
  property holds; zone bodies never overlap; `move_zone` and `resize_zone` keep the
  layout valid or return `Err` and change nothing.

### 12.3 Designer

- Toolbar View menu: "Rows | Free layout" (one undo step; converting keeps
  everything).
- In Free layout the stage shows the page grid as faint dots, and:
  - **Draw a zone**: an "Add zone" button with a kind menu (Open windows, Recent,
    Most used, List), then drag a rectangle on free cells; the outline snaps to cells
    and turns red where it would overlap.
  - **Move** a zone by its handle; **resize** it by its edges and corners.
  - Tiles inside a zone behave exactly as in a row.
- CLI: `switcher zone add|move|resize|remove`, `switcher layout --free|--rows`.
- Add the **Command centre** template.

**STOP IF** making `effective_tiles` and the tile edit ops zone-aware breaks more than
a handful of the existing 57 layout tests in ways that are not a simple
`columns → row_columns` substitution. Stop, revert the phase's uncommitted work, and
describe which invariant conflicts.

**Proof:** property tests, GPUI test "drag on free cells creates a zone", and
screenshots of the Command centre template in the designer and on the real overlay.

## 13. Phase 11 — Small things that make it feel finished

- **Export / import** in the profile menu: "Export profile…" writes one profile as
  TOML; "Import profile…" validates and adds it (unique name). Same code path as
  `switcher apply`.
- **Reset** asks before discarding; undo still restores.
- **Localized readings.** The agent sends widget readings without words:
  `Reading.secondary` for Memory is `19 / 24 GB`; for the clock the agent sends the
  date formatted with the UI language it already has in `SwitcherInputs.language`.
  Check what `chrono` offers without new features; if month names need a new
  dependency, send `2026-11-10` style in non-English locales and note it.
- **Docs.** `docs/USAGE.md`: a section "App switcher" with the template sheet, the
  appearance tab, profiles, per-app rows, free layout and the CLI.
- **Component gallery**: a "Switcher" page showing every template × theme, for quick
  visual checks (`OPENLOGI_COMPONENT_GALLERY=1`, see the skill `testing-openlogi-ui`).

## 14. Not in this plan

- Window thumbnails (needs Screen Recording permission).
- Switching profile automatically by Wi-Fi network, display or time of day.
- A folder tile that opens its contents as a sub-page; clipboard history; recent files.
- Sliders (scroll on a volume or brightness tile).
- Rounded-window masking for glass in card mode through native window code.
- A shared online template gallery.

## 15. Build, run, verify, show (every phase)

```sh
cargo check -p <crate>
cargo test -p <crate> <filter>
cargo clippy -p <crate> --all-targets -- -D warnings      # once, when the phase is stable
cargo fmt --all -- --check
cargo test -p openlogi-ipc --test wire_format              # after any wire change
cargo test -p openlogi-ui locale                           # after any locale change
```

Prefix with `direnv exec .` when `cargo` is not on PATH. Run the app yourself: quit
the running dev instance, then `cargo run -p openlogi-desktop` in the background.

**Screenshots are part of "done".** After each phase that changes what the user
sees, open the designer and the real overlay, capture them (`screencapture -x` into
`docs/images/switcher-v2/phase-N-*.png`), **look at the image**, and compare it with
the list in section 0 and the principles in section 2. If text is clipped, something
overlaps, or spacing is uneven, fix it before committing. Do not commit the images
unless the phase says so; list their paths in your final report.

Commits: `type(scope): lowercase imperative`, small, English, staged by file name.
This plan does not authorize a push or a PR.

## 16. Done means

- [ ] Phase 1 tests exist and pass; `cargo check --workspace --all-targets` passes.
- [ ] Nothing from the table in section 0 is still visible in a fresh screenshot.
- [ ] Five themes, accents, three materials, corners, tile styles and densities work;
      glass works in full screen, and in card mode or is noted.
- [ ] Profiles: one active profile, each with its own pages and look; switch from the
      designer, the overlay and the CLI.
- [ ] The designer opens on a template sheet, has one tab row, a quiet stage, the Add
      palette, a key-capture control and consistent context menus.
- [ ] Per-app rows and per-app pages can be made in one click.
- [ ] Overlay: moving selection, page fade, keyboard and type-to-filter (or noted),
      right-click menu.
- [ ] `openlogi switcher …` covers everything; the skill and the guide are embedded
      and their examples parse.
- [ ] Eight templates.
- [ ] Free layout with zones, or its blocker is written down.
- [ ] `PROTOCOL_VERSION` is still 45; goldens, locale parity, clippy and fmt pass.

## Open problems

(The implementer writes here when a STOP IF happens: phase, what was tried, what was seen.)
