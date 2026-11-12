//! Decode round-trips over the bincode transport codec.
//!
//! The goldens in `wire_format.rs` prove what the encoder writes. They cannot
//! prove the decoder reads it back: a field the encoder skips (for example via
//! `skip_serializing_if`) still exists on the decoder side, so every later byte
//! is misread, and a golden regenerated from the broken encoder agrees with
//! itself. These tests decode what was encoded and compare the values.

#![expect(
    clippy::tests_outside_test_module,
    reason = "integration test file; helpers live at file scope"
)]

use std::collections::BTreeMap;
use std::fmt::Debug;

use bincode::Options;
use openlogi_core::binding::{Action, ActionRingEntry, RingAction};
use openlogi_core::switcher_layout::{
    Accent, Appearance, CanvasView, CellSize, Freshness, FullScale, Presentation, Reading, Rect,
    RowKind, ScriptWidget, TileLook, TileStyle, ViewEntry, ViewRow, ViewTile, Visibility,
    WhenEmpty, Widget, WidgetView,
};
use openlogi_ipc::{Notice, NoticeKind, NoticeObservation};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Encode with the transport's codec, decode it back, and require equality.
#[track_caller]
fn assert_round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let bytes = bincode::DefaultOptions::new()
        .serialize(value)
        .expect("wire types serialize");
    let decoded: T = bincode::DefaultOptions::new()
        .deserialize(&bytes)
        .expect("wire types deserialize");
    assert_eq!(
        &decoded, value,
        "decoded value differs from the encoded one"
    );
}

fn rect(x: u32, y: u32, w: u32, h: u32) -> Rect {
    Rect { x, y, w, h }
}

fn canvas_with(rows: Vec<ViewRow>) -> CanvasView {
    CanvasView {
        w: 1040,
        h: 528,
        cell: CellSize::M,
        labels: Visibility::Shown,
        rows,
        icons: BTreeMap::new(),
        cursor: None,
        interactive: true,
        presentation: Presentation::default(),
        badges: BTreeMap::new(),
        pages: vec![String::new(), "Work".to_owned()],
        page: 1,
        tabs: vec![rect(0, 0, 60, 18), rect(64, 0, 60, 18)],
        tab_cursor: Some(1),
        full_scale: FullScale::Fill,
        appearance: Appearance::default(),
        tab_strip: rect(14, 14, 200, 22),
        tab_scroll: 6,
    }
}

fn tile(x: u32, look: TileLook) -> ViewTile {
    ViewTile {
        rect: rect(x, 20, 80, 80),
        entry: ViewEntry::EmptySlot,
        look,
    }
}

fn row(id: u16, tiles: Vec<ViewTile>) -> ViewRow {
    ViewRow {
        id,
        kind: RowKind::Recent,
        name: format!("row {id}"),
        title: Some(rect(0, 0, 300, 16)),
        body: rect(0, 20, 1000, 100),
        tiles,
    }
}

fn notice(view: CanvasView) -> NoticeObservation {
    NoticeObservation {
        generation: 6,
        notices: vec![Notice {
            id: 12,
            kind: NoticeKind::AppCanvas { view },
        }],
        language: None,
    }
}

#[test]
fn canvas_notice_defaults_round_trip() {
    let plain = row(
        1,
        vec![tile(0, TileLook::default()), tile(90, TileLook::default())],
    );
    assert_round_trip(&notice(canvas_with(vec![plain])));
}

#[test]
fn canvas_notice_tile_looks_round_trip() {
    // A default look between two styled ones: the case a skipped `look` breaks.
    let styled = TileLook {
        tint: Some(Accent::Purple),
        style: Some(TileStyle::Outlined),
    };
    let tiles = vec![
        tile(0, styled),
        tile(90, TileLook::default()),
        tile(
            180,
            TileLook {
                tint: None,
                style: Some(TileStyle::Bare),
            },
        ),
    ];
    assert_round_trip(&notice(canvas_with(vec![
        row(1, tiles),
        row(2, Vec::new()),
    ])));
}

#[test]
fn canvas_notice_non_default_appearance_round_trips() {
    let mut view = canvas_with(Vec::new());
    view.appearance.accent = Accent::Red;
    view.appearance.tiles = TileStyle::Bare;
    assert_round_trip(&notice(view));
}

#[test]
fn tile_look_round_trips_alone() {
    assert_round_trip(&TileLook::default());
    assert_round_trip(&TileLook {
        tint: Some(Accent::Pink),
        style: None,
    });
}

#[test]
fn canvas_entries_with_skippable_fields_round_trip() {
    // Action entries with no icon and no label, and a script widget with an
    // empty `on_choose`: each was a `skip_serializing_if` field on the wire.
    let action = ActionRingEntry::new(RingAction::new(Action::NewTab).expect("valid ring action"));
    let labelled = action.clone().with_label("New tab");
    let widget = ViewEntry::Widget(WidgetView {
        widget: Widget::Script(ScriptWidget {
            command: "date".to_owned(),
            every_s: 5,
            title: "Clock".to_owned(),
            on_choose: String::new(),
        }),
        reading: Reading {
            primary: "12:00".to_owned(),
            secondary: String::new(),
            percent: None,
            freshness: Freshness::Fresh,
        },
    });
    let tiles = vec![
        ViewTile {
            rect: rect(0, 20, 80, 80),
            entry: ViewEntry::Action(action),
            look: TileLook::default(),
        },
        ViewTile {
            rect: rect(90, 20, 80, 80),
            entry: ViewEntry::Action(labelled),
            look: TileLook::default(),
        },
        ViewTile {
            rect: rect(180, 20, 80, 80),
            entry: widget,
            look: TileLook::default(),
        },
    ];
    assert_round_trip(&notice(canvas_with(vec![row(3, tiles)])));
}

#[test]
fn switcher_sources_sample_round_trips() {
    assert_round_trip(&openlogi_core::switcher_layout::SwitcherSources::sample());
    assert_round_trip(&openlogi_core::switcher_layout::SwitcherSources::default());
}

#[test]
fn when_empty_variants_round_trip() {
    for when in [WhenEmpty::Hide, WhenEmpty::Keep] {
        assert_round_trip(&when);
    }
}
