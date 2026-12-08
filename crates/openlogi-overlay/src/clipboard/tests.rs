use std::collections::BTreeMap;

use gpui::{TestAppContext, VisualTestContext};
use openlogi_core::clipboard::{ClipSearchMode, PinsPosition, PopupPosition};
use openlogi_core::switcher_layout::Appearance;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::*;

fn item(id: ClipId) -> ClipSummary {
    ClipSummary {
        id,
        kind: ClipKind::Text,
        preview: format!("dummy {id}"),
        direction: TextDirection::Ltr,
        source_app_id: None,
        source_app_name: None,
        first_copied_ms: 0,
        last_copied_ms: 0,
        copy_count: 1,
        byte_size: 8,
        pin_key: (id == 2).then_some('b'),
        custom_title: None,
        image_size: None,
        file_count: 0,
        swatch: None,
        thumbnail_path: None,
        preview_matches: Vec::new(),
        title_matches: Vec::new(),
        last_used_ms: None,
    }
}

fn view(items: u64) -> ClipboardPanelView {
    ClipboardPanelView {
        appearance: Appearance::default(),
        window_scale: 100,
        reduced_motion: true,
        popup_position: PopupPosition::ScreenCenter,
        cursor_origin: None,
        last_origin: None,
        pins_position: PinsPosition::Top,
        search_mode: ClipSearchMode::Mixed,
        preview_delay_ms: 0,
        image_row_height: 40,
        show_app_icon: true,
        show_title: true,
        show_footer: true,
        paste_on_select: false,
        paste_plain_by_default: false,
        paused: false,
        permission: PasteboardPermission::Allowed,
        storage: StorageBacking::EncryptedSqlite,
        initial_page: ClipboardPage {
            items: (1..=items).map(item).collect(),
            total_matches: u32::try_from(items).unwrap_or(u32::MAX),
            regex_error: None,
        },
        app_icons: BTreeMap::new(),
    }
}

type Opened<'a> = (
    gpui::Entity<Panel>,
    UnboundedReceiver<Request>,
    &'a mut VisualTestContext,
);

fn open(cx: &mut TestAppContext, view: ClipboardPanelView) -> Opened<'_> {
    let (requests, received) = unbounded_channel();
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let panel = Panel::new(view, requests, 1.0, cx);
        window.focus(&panel.focus, cx);
        panel
    });
    cx.run_until_parked();
    (panel, received, cx)
}

fn sent(received: &mut UnboundedReceiver<Request>) -> Vec<Request> {
    std::iter::from_fn(|| received.try_recv().ok()).collect()
}

#[gpui::test]
fn a_full_history_draws_and_scrolls_to_its_end(cx: &mut TestAppContext) {
    let (panel, _received, cx) = open(cx, view(999));
    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| assert_eq!(panel.selected, 998));
    cx.simulate_keystrokes("home pagedown down up");
    panel.read_with(cx, |panel, _| assert_eq!(panel.selected, 10));
}

#[gpui::test]
fn the_list_keys_ask_the_agent(cx: &mut TestAppContext) {
    let (_panel, mut received, cx) = open(cx, view(12));
    cx.simulate_keystrokes("down alt-p alt-backspace cmd-alt-backspace cmd-alt-shift-backspace");
    assert_eq!(
        sent(&mut received),
        [
            Request::TogglePin(2),
            Request::Delete(2),
            Request::Clear(ClearScope::UnpinnedOnly),
            Request::Clear(ClearScope::All),
        ]
    );
}

#[gpui::test]
fn each_way_to_choose_copies_or_pastes(cx: &mut TestAppContext) {
    for (keys, expected) in [
        ("enter", Request::Choose { id: 1, plain: None }),
        ("alt-enter", Request::Paste { id: 1, plain: None }),
        (
            "alt-shift-enter",
            Request::Paste {
                id: 1,
                plain: Some(true),
            },
        ),
        ("cmd-3", Request::Choose { id: 3, plain: None }),
        ("alt-3", Request::Paste { id: 3, plain: None }),
        ("cmd-b", Request::Choose { id: 2, plain: None }),
    ] {
        let (_panel, mut received, cx) = open(cx, view(5));
        cx.simulate_keystrokes(keys);
        assert_eq!(sent(&mut received), [expected], "{keys}");
    }
}

#[gpui::test]
fn return_pastes_when_the_setting_is_on(cx: &mut TestAppContext) {
    let mut shown = view(2);
    shown.paste_on_select = true;
    let (_panel, mut received, cx) = open(cx, shown);
    cx.simulate_keystrokes("enter");
    assert_eq!(sent(&mut received), [Request::Paste { id: 1, plain: None }]);
}

#[gpui::test]
fn escape_clears_the_search_then_closes(cx: &mut TestAppContext) {
    let (panel, mut received, cx) = open(cx, view(3));
    cx.simulate_input("ab");
    panel.read_with(cx, |panel, _| assert_eq!(panel.query, "ab"));
    assert_eq!(sent(&mut received).len(), 2);
    cx.simulate_keystrokes("escape");
    panel.read_with(cx, |panel, _| assert!(panel.query.is_empty()));
    assert_eq!(sent(&mut received), []);
    cx.simulate_keystrokes("escape");
    assert!(matches!(sent(&mut received)[..], [Request::Close(Some(_))]));
}

#[gpui::test]
fn a_late_search_page_is_dropped(cx: &mut TestAppContext) {
    let (panel, _received, cx) = open(cx, view(3));
    cx.simulate_input("a");
    panel.update(cx, |panel, cx| {
        panel.apply_reply(
            Reply::Page {
                turn: 0,
                page: ClipboardPage::default(),
            },
            cx,
        );
        assert_eq!(panel.page.items.len(), 3);
        panel.apply_reply(
            Reply::Page {
                turn: 1,
                page: ClipboardPage::default(),
            },
            cx,
        );
        assert!(panel.page.items.is_empty());
    });
}

#[gpui::test]
fn space_opens_and_closes_the_preview(cx: &mut TestAppContext) {
    let (panel, mut received, cx) = open(cx, view(3));
    cx.simulate_keystrokes("space");
    assert_eq!(sent(&mut received), [Request::Preview(1)]);
    cx.simulate_keystrokes("down");
    assert_eq!(sent(&mut received), [Request::Preview(2)]);
    cx.simulate_keystrokes("space");
    panel.read_with(cx, |panel, _| assert!(!panel.preview_open));
}

#[gpui::test]
fn a_rename_is_sent_and_search_is_kept(cx: &mut TestAppContext) {
    let (panel, mut received, cx) = open(cx, view(3));
    panel.update_in(cx, |panel, window, cx| {
        panel.run_menu(MenuItem::Rename, 2, window, cx);
    });
    cx.simulate_input("hi");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        sent(&mut received),
        [Request::Rename {
            id: 2,
            title: Some("hi".to_owned())
        }]
    );
    panel.read_with(cx, |panel, _| assert!(panel.query.is_empty()));
}

#[gpui::test]
fn every_empty_state_draws(cx: &mut TestAppContext) {
    for (storage, paused, permission) in [
        (
            StorageBacking::EncryptedSqlite,
            false,
            PasteboardPermission::Allowed,
        ),
        (
            StorageBacking::Disabled,
            false,
            PasteboardPermission::Allowed,
        ),
        (
            StorageBacking::EncryptedSqlite,
            true,
            PasteboardPermission::Allowed,
        ),
        (
            StorageBacking::EncryptedSqlite,
            false,
            PasteboardPermission::Denied,
        ),
    ] {
        let mut shown = view(0);
        shown.storage = storage;
        shown.paused = paused;
        shown.permission = permission;
        let (panel, _received, cx) = open(cx, shown);
        panel.read_with(cx, |panel, _| {
            assert_eq!(
                panel.banner().is_some(),
                paused || permission == PasteboardPermission::Denied
            );
        });
    }
}

#[test]
fn highlights_never_split_a_letter_or_overlap() {
    let palette = Palette::of(&Appearance::default());
    let spans = |pairs: &[(u32, u32)]| -> Vec<MatchSpan> {
        pairs
            .iter()
            .map(|&(start, end)| MatchSpan { start, end })
            .collect()
    };
    let found = highlights("سلام", &spans(&[(0, 4), (1, 3), (2, 6), (6, 90)]), &palette);
    assert_eq!(
        found
            .into_iter()
            .map(|(range, _)| range)
            .collect::<Vec<_>>(),
        std::iter::once(0..4).collect::<Vec<_>>()
    );
}

#[test]
fn ages_use_their_largest_unit() {
    assert_eq!(age_of(-5), "0s");
    assert_eq!(age_of(59_000), "59s");
    assert_eq!(age_of(3_600_000), "1h");
    assert_eq!(age_of(200_000_000), "2d");
}
