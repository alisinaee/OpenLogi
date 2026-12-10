//! Unit and property tests for `openlogi_core::clipboard`.

use std::collections::{HashMap, HashSet};

use proptest::prelude::*;
use unicode_segmentation::UnicodeSegmentation;

use super::*;
use crate::switcher_layout::Rgb;

fn enabled_settings() -> ClipboardSettings {
    ClipboardSettings {
        enabled: true,
        ..ClipboardSettings::default()
    }
}

fn text_clip(text: &str) -> NewClip {
    let kind = ClipKind::classify_text(text, false);
    NewClip {
        kind,
        content_hash: content_hash(kind, &[text.as_bytes()]),
        preview: text.to_owned(),
        source_app_id: Some("com.apple.TextEdit".to_owned()),
        source_app_name: Some("TextEdit".to_owned()),
        byte_size: text.len() as u64,
        image_size: None,
        ocr_text: None,
        file_count: 0,
    }
}

#[test]
fn settings_are_off_by_default_and_round_trip_through_toml() {
    let default = ClipboardSettings::default();
    assert!(!default.enabled);
    assert_eq!(default.max_items.get(), 200);
    assert_eq!(default.max_age_days, 0);
    assert_eq!(default.max_item_bytes, 10 * 1024 * 1024);
    assert_eq!(default.max_store_bytes, 200 * 1024 * 1024);
    assert!(default.kept_kinds.text && default.kept_kinds.images && default.kept_kinds.files);
    assert_eq!(default.effective_hotkey(), None);
    assert!(default.is_default());

    let mut custom = enabled_settings();
    custom.max_items = ClipMaxItems::try_new(500).expect("valid");
    custom.max_age_days = 30;
    custom.sort_by = ClipSort::Count;
    custom.search_mode = ClipSearchMode::Regex;
    custom.pins_position = PinsPosition::Bottom;
    custom.popup_position = PopupPosition::ScreenCenter;
    custom.paste_on_select = true;
    custom.ocr_images = true;
    assert!(custom.effective_hotkey().is_some());

    let serialized = toml::to_string_pretty(&custom).expect("serialize");
    let parsed: ClipboardSettings = toml::from_str(&serialized).expect("deserialize");
    assert_eq!(parsed, custom);

    // Out-of-range max_items must fail deserialization.
    toml::from_str::<ClipboardSettings>("max_items = 0").unwrap_err();
    toml::from_str::<ClipboardSettings>("max_items = 1000").unwrap_err();
}

#[test]
fn detects_links_and_hex_colors_accurately() {
    assert_eq!(
        detect_hex_color(" #3b82f6 "),
        Some(Rgb {
            r: 0x3b,
            g: 0x82,
            b: 0xf6
        })
    );
    assert_eq!(
        detect_hex_color("#f0a"),
        Some(Rgb {
            r: 0xff,
            g: 0x00,
            b: 0xaa
        })
    );
    assert_eq!(
        detect_hex_color("#11223380"),
        Some(Rgb {
            r: 0x11,
            g: 0x22,
            b: 0x33
        })
    );
    assert_eq!(detect_hex_color("3b82f6"), None);
    assert_eq!(detect_hex_color("#12345"), None);

    assert!(is_link("https://example.com/path?x=1#top"));
    assert!(is_link("http://localhost:8080/api"));
    assert!(is_link("mailto:dev@openlogi.org"));
    assert!(!is_link("https://not a link"));
    assert!(!is_link("just plain text"));
    assert!(!is_link("http://invalid_no_tld"));

    assert_eq!(ClipKind::classify_text("#ff00aa", false), ClipKind::Color);
    assert_eq!(
        ClipKind::classify_text("https://rust-lang.org", true),
        ClipKind::Link
    );
    assert_eq!(
        ClipKind::classify_text("styled words", true),
        ClipKind::RichText
    );
    assert_eq!(
        ClipKind::classify_text("plain words", false),
        ClipKind::Text
    );
}

#[test]
fn privacy_type_and_app_filters_enforce_mandatory_and_custom_rules() {
    let mut settings = enabled_settings();
    settings.ignored_pasteboard_types.clear();

    // Mandatory NSPasteboard markers are skipped even when custom list is empty.
    for marker in ALWAYS_IGNORED_PASTEBOARD_TYPES {
        assert!(
            settings.should_skip_pasteboard_types(&[marker]),
            "{marker} must always be skipped"
        );
    }
    assert!(!settings.should_skip_pasteboard_types(&["public.utf8-plain-text"]));

    // Default settings skip 1Password and KeeWeb markers.
    let defaults = enabled_settings();
    assert!(defaults.should_skip_pasteboard_types(&["com.agilebits.onepassword"]));
    assert!(defaults.should_skip_pasteboard_types(&["net.antelle.keeweb"]));

    // App blocklist vs allowlist.
    settings.ignored_apps = vec!["com.1password.1password".to_owned()];
    settings.app_filter_mode = AppFilterMode::IgnoreListed;
    assert!(!settings.allows_app(Some("com.1password.1password")));
    assert!(settings.allows_app(Some("com.apple.Safari")));
    assert!(settings.allows_app(None));

    settings.app_filter_mode = AppFilterMode::OnlyListed;
    assert!(settings.allows_app(Some("com.1password.1password")));
    assert!(!settings.allows_app(Some("com.apple.Safari")));
    assert!(!settings.allows_app(None));
}

#[test]
fn invalid_regexes_never_panic_in_filter_or_search() {
    let mut settings = enabled_settings();
    settings.ignored_regexes = vec![
        "(".to_owned(),
        "[unclosed".to_owned(),
        "^secret:".to_owned(),
    ];
    assert_eq!(settings.invalid_ignored_regexes().len(), 2);
    assert!(settings.should_skip_text("secret:token"));
    assert!(!settings.should_skip_text("ordinary note"));

    let mut index = ClipIndex::new();
    index.insert(
        text_clip("ordinary note"),
        &settings,
        &settings.compiled_ignore(),
        1_000,
    );
    let res = index.search("([unclosed", &settings, Some(ClipSearchMode::Regex));
    assert!(res.hits.is_empty());
    assert!(res.regex_error.is_some());
}

#[test]
fn persian_arabic_letters_digits_direction_and_grapheme_truncation() {
    assert_eq!(text_direction("سلام دنیا"), TextDirection::Rtl);
    assert_eq!(text_direction("123 سلام"), TextDirection::Rtl);
    assert_eq!(text_direction("Hello سلام"), TextDirection::Ltr);
    assert_eq!(text_direction("12345"), TextDirection::Ltr);

    // Emoji family ZWJ sequence + Persian ZWNJ word: truncation must keep valid graphemes.
    let tricky = "👨‍👩‍👧‍👦 سه‌شنبه کتاب";
    for limit in 1..=15 {
        let truncated = truncate_graphemes(tricky, limit);
        assert!(truncated.graphemes(true).count() <= limit);
    }

    let settings = enabled_settings();
    let mut index = ClipIndex::new();
    // Copy contains Arabic Yeh/Kaf and Persian digits.
    let InsertOutcome::Inserted { id, .. } = index.insert(
        text_clip("يک کد ۱۲۳۴ و ٥٦٧٨ در تهران"),
        &settings,
        &settings.compiled_ignore(),
        1_000,
    ) else {
        panic!("expected insert");
    };

    for mode in [
        ClipSearchMode::Exact,
        ClipSearchMode::Fuzzy,
        ClipSearchMode::Regex,
        ClipSearchMode::Mixed,
    ] {
        // Query uses Persian Yeh/Keheh and ASCII + Arabic-Indic digits.
        let result = index.search("یک کد 1234", &settings, Some(mode));
        assert_eq!(result.regex_error, None);
        assert_eq!(result.hits.len(), 1, "mode {mode:?} failed to match");
        assert_eq!(result.hits[0].meta.id, id);
        assert!(!result.hits[0].preview_matches.is_empty());
        for span in &result.hits[0].preview_matches {
            // Every span must slice the UTF-8 string cleanly on char boundaries.
            let slice = &result.hits[0].meta.preview[span.as_range()];
            assert!(!slice.is_empty());
        }

        let digits_result = index.search("۵۶۷۸", &settings, Some(mode));
        assert_eq!(digits_result.hits.len(), 1, "digit equivalence in {mode:?}");
    }
}

#[test]
fn dedupe_moves_to_top_increments_count_and_preserves_pin_and_title() {
    let settings = enabled_settings();
    let mut index = ClipIndex::new();

    let InsertOutcome::Inserted { id: first_id, .. } = index.insert(
        text_clip("alpha"),
        &settings,
        &settings.compiled_ignore(),
        1_000,
    ) else {
        panic!("insert alpha");
    };
    let pin = index.pin(first_id).expect("pin alpha");
    index.rename(first_id, Some("Pinned Alpha".to_owned()));

    index.insert(
        text_clip("beta"),
        &settings,
        &settings.compiled_ignore(),
        2_000,
    );
    assert_eq!(index.ordered(&settings)[0].id, first_id); // pinned stays on top

    let mut unpinned_top_settings = settings.clone();
    unpinned_top_settings.pins_position = PinsPosition::Bottom;
    assert_eq!(index.ordered(&unpinned_top_settings)[0].preview, "beta");

    let InsertOutcome::Deduplicated {
        id: dedup_id,
        copy_count,
        ..
    } = index.insert(
        text_clip("alpha"),
        &settings,
        &settings.compiled_ignore(),
        3_000,
    )
    else {
        panic!("dedupe alpha");
    };
    assert_eq!(dedup_id, first_id);
    assert_eq!(copy_count, 2);
    let meta = index.get(first_id).expect("alpha exists");
    assert_eq!(meta.first_copied_ms, 1_000);
    assert_eq!(meta.last_copied_ms, 3_000);
    assert_eq!(meta.pin_key, Some(pin));
    assert_eq!(meta.custom_title.as_deref(), Some("Pinned Alpha"));
}

#[test]
fn pins_survive_clear_unpinned_age_item_limit_and_store_budget() {
    let mut settings = enabled_settings();
    settings.max_items = ClipMaxItems::try_new(10).expect("valid");
    settings.max_age_days = 1;
    settings.max_store_bytes = 1_000;

    let mut index = ClipIndex::new();
    let InsertOutcome::Inserted { id: p1, .. } = index.insert(
        text_clip("pin-one"),
        &settings,
        &settings.compiled_ignore(),
        100,
    ) else {
        panic!("insert p1");
    };
    let k1 = index.pin(p1).expect("pin p1");

    let InsertOutcome::Inserted { id: p2, .. } = index.insert(
        text_clip("pin-two"),
        &settings,
        &settings.compiled_ignore(),
        200,
    ) else {
        panic!("insert p2");
    };
    let k2 = index.pin(p2).expect("pin p2");
    assert_ne!(k1, k2);

    let InsertOutcome::Inserted { id: p3, .. } = index.insert(
        text_clip("pin-three"),
        &settings,
        &settings.compiled_ignore(),
        300,
    ) else {
        panic!("insert p3");
    };
    let k3 = index.pin(p3).expect("pin p3");

    let InsertOutcome::Inserted { id: unpinned, .. } = index.insert(
        text_clip("ephemeral"),
        &settings,
        &settings.compiled_ignore(),
        400,
    ) else {
        panic!("insert unpinned");
    };

    // Tighten limits below the already-pinned count & bytes and advance 10 days:
    // unpinned expires/evicts, while all 3 pins survive with their original letters.
    settings.max_items = ClipMaxItems::try_new(2).expect("valid");
    settings.max_store_bytes = 20;
    let ten_days_later = 10 * 86_400_000;
    let evicted = index.enforce_retention(&settings, ten_days_later);
    assert_eq!(evicted, vec![unpinned]);
    assert_eq!(index.len(), 3);
    assert_eq!(index.get(p1).and_then(|m| m.pin_key), Some(k1));
    assert_eq!(index.get(p2).and_then(|m| m.pin_key), Some(k2));
    assert_eq!(index.get(p3).and_then(|m| m.pin_key), Some(k3));

    // When pins already exceed max_items, new unpinned inserts are cleanly skipped
    // rather than evicting a pin or claiming an insert that vanished, while repeating
    // an existing pin still deduplicates and increments its count.
    assert_eq!(
        index.insert(
            text_clip("another-unpinned"),
            &settings,
            &settings.compiled_ignore(),
            ten_days_later + 1_000
        ),
        InsertOutcome::Skipped(InsertSkipReason::CapacityHeldByPins)
    );
    assert!(matches!(
        index.insert(text_clip("pin-one"), &settings, &settings.compiled_ignore(), ten_days_later + 2_000),
        InsertOutcome::Deduplicated { id, copy_count: 2, .. } if id == p1
    ));

    assert!(index.clear_unpinned().is_empty());
    assert_eq!(index.len(), 3);

    assert_eq!(index.clear_all().len(), 3);
    assert!(index.is_empty());
}

#[derive(Clone, Debug)]
enum IndexOp {
    Insert { bucket: u8, bytes: u16, dt_ms: u32 },
    PinSlot(usize),
    UnpinSlot(usize),
    DeleteSlot(usize),
    ClearUnpinned,
    Search(String, ClipSearchMode),
}

fn arb_op() -> impl Strategy<Value = IndexOp> {
    let mode = prop_oneof![
        Just(ClipSearchMode::Exact),
        Just(ClipSearchMode::Fuzzy),
        Just(ClipSearchMode::Regex),
        Just(ClipSearchMode::Mixed),
    ];
    prop_oneof![
        (0u8..16, 1u16..200, 0u32..200_000_000).prop_map(|(bucket, bytes, dt_ms)| {
            IndexOp::Insert {
                bucket,
                bytes,
                dt_ms,
            }
        }),
        (0usize..16).prop_map(IndexOp::PinSlot),
        (0usize..16).prop_map(IndexOp::UnpinSlot),
        (0usize..16).prop_map(IndexOp::DeleteSlot),
        Just(IndexOp::ClearUnpinned),
        ("([a-z0-9(\\[]{0,8}|سلام|۱۲۳)", mode).prop_map(|(q, m)| IndexOp::Search(q, m)),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(160))]

    #[test]
    fn index_invariants_hold_for_limits_dedupe_pins_and_regex(
        max_items in 1u16..=12,
        max_store_bytes in 50u64..=800,
        max_age_days in 0u16..=3,
        ops in prop::collection::vec(arb_op(), 1..60),
    ) {
        let mut settings = enabled_settings();
        settings.max_items = ClipMaxItems::clamped(max_items);
        settings.max_store_bytes = max_store_bytes;
        settings.max_item_bytes = max_store_bytes;
        settings.max_age_days = max_age_days;

        let mut index = ClipIndex::new();
        let mut pinned_letters: HashMap<ClipId, char> = HashMap::new();
        let mut now_ms: i64 = 1_000_000;

        for op in ops {
            match op {
                IndexOp::Insert { bucket, bytes, dt_ms } => {
                    now_ms = now_ms.saturating_add(i64::from(dt_ms));
                    let text = format!("item-{bucket}-سلام-{}", bucket % 5);
                    let mut clip = text_clip(&text);
                    clip.byte_size = u64::from(bytes);
                    let _ = index.insert(clip, &settings, &settings.compiled_ignore(), now_ms);
                }
                IndexOp::PinSlot(slot) => {
                    if !index.is_empty() {
                        let id = index.entries()[slot % index.len()].meta.id;
                        if let Some(ch) = index.pin(id) {
                            if let Some(&prev) = pinned_letters.get(&id) {
                                prop_assert_eq!(ch, prev, "pin letter changed on re-pin");
                            } else {
                                pinned_letters.insert(id, ch);
                            }
                        }
                    }
                }
                IndexOp::UnpinSlot(slot) => {
                    if !index.is_empty() {
                        let id = index.entries()[slot % index.len()].meta.id;
                        if index.unpin(id) {
                            pinned_letters.remove(&id);
                        }
                    }
                }
                IndexOp::DeleteSlot(slot) => {
                    if !index.is_empty() {
                        let id = index.entries()[slot % index.len()].meta.id;
                        if index.delete(id) {
                            pinned_letters.remove(&id);
                        }
                    }
                }
                IndexOp::ClearUnpinned => {
                    let _ = index.clear_unpinned();
                }
                IndexOp::Search(query, mode) => {
                    // Must never panic even on arbitrary broken regex inputs.
                    let res = index.search(&query, &settings, Some(mode));
                    for hit in &res.hits {
                        for span in &hit.preview_matches {
                            prop_assert!(hit.meta.preview.get(span.as_range()).is_some());
                        }
                    }
                }
            }

            // Invariant 1: Every tracked pinned item still exists and keeps its exact letter.
            for (&pinned_id, &expected_letter) in &pinned_letters {
                let meta = index.get(pinned_id);
                prop_assert!(meta.is_some(), "pinned item {pinned_id} expired or disappeared");
                prop_assert_eq!(meta.unwrap().pin_key, Some(expected_letter));
            }

            // Invariant 2: Pin letters are globally unique across the index.
            let mut seen_letters = HashSet::new();
            let mut seen_hashes = HashSet::new();
            for entry in index.entries() {
                prop_assert!(
                    seen_hashes.insert(entry.content_hash),
                    "duplicate content hash remained in index"
                );
                if let Some(ch) = entry.meta.pin_key {
                    prop_assert!(seen_letters.insert(ch), "duplicate pin letter {ch}");
                }
            }

            // Invariant 3: Whenever any unpinned item remains, count and byte limits hold.
            let unpinned_count = index.entries().iter().filter(|e| !e.meta.is_pinned()).count();
            if unpinned_count > 0 {
                prop_assert!(index.len() <= usize::from(settings.max_items.get()));
                prop_assert!(index.stats().total_bytes <= settings.max_store_bytes);
            }
        }
    }
}

fn imported(last_ms: i64, pin: Option<char>) -> ImportedHistory {
    ImportedHistory {
        first_copied_ms: last_ms - 10,
        last_copied_ms: last_ms,
        copy_count: 4,
        title: None,
        pin,
    }
}

#[test]
fn imported_pin_survives_a_full_history_and_keeps_its_letter_and_history() {
    let mut settings = enabled_settings();
    settings.max_items = ClipMaxItems::try_new(3).expect("valid");
    let mut index = ClipIndex::new();
    for (n, text) in ["new-a", "new-b", "new-c"].into_iter().enumerate() {
        let at = 1_000 + i64::try_from(n).expect("small");
        let _ = index.insert(text_clip(text), &settings, &settings.compiled_ignore(), at);
    }

    // Older than everything stored and the history is full: an unpinned
    // import is the eviction victim, a pinned one must stay with its letter.
    let pinned = index.insert_imported(
        text_clip("old-pinned"),
        imported(5, Some('h')),
        &settings,
        &settings.compiled_ignore(),
        2_000,
    );
    let InsertOutcome::Inserted { id, evicted } = pinned else {
        panic!("pinned import was refused: {pinned:?}");
    };
    assert_eq!(evicted.len(), 1);
    let meta = index.get(id).expect("pinned import kept");
    assert_eq!(meta.pin_key, Some('h'));
    assert_eq!(
        (meta.first_copied_ms, meta.last_copied_ms, meta.copy_count),
        (-5, 5, 4)
    );

    let unpinned = index.insert_imported(
        text_clip("old-plain"),
        imported(4, None),
        &settings,
        &settings.compiled_ignore(),
        2_000,
    );
    assert_eq!(
        unpinned,
        InsertOutcome::Skipped(InsertSkipReason::CapacityHeldByPins)
    );
    assert!(
        index
            .ordered(&settings)
            .iter()
            .all(|m| m.preview != "old-plain")
    );
}

#[test]
fn imported_pin_letter_already_taken_falls_back_and_duplicates_merge() {
    let settings = enabled_settings();
    let mut index = ClipIndex::new();
    let InsertOutcome::Inserted { id: mine, .. } = index.insert(
        text_clip("mine"),
        &settings,
        &settings.compiled_ignore(),
        50,
    ) else {
        panic!("insert");
    };
    let taken = index.pin(mine).expect("pin");

    let outcome = index.insert_imported(
        text_clip("theirs"),
        imported(10, Some(taken)),
        &settings,
        &settings.compiled_ignore(),
        60,
    );
    let InsertOutcome::Inserted { id, .. } = outcome else {
        panic!("import refused: {outcome:?}");
    };
    let letter = index.get(id).and_then(|m| m.pin_key).expect("pinned");
    assert_ne!(letter, taken);

    let merged = index.insert_imported(
        text_clip("mine"),
        imported(80, None),
        &settings,
        &settings.compiled_ignore(),
        90,
    );
    let InsertOutcome::Deduplicated {
        id: same,
        copy_count,
        ..
    } = merged
    else {
        panic!("duplicate not merged: {merged:?}");
    };
    assert_eq!((same, copy_count), (mine, 4));
    let meta = index.get(mine).expect("kept");
    assert_eq!((meta.last_copied_ms, meta.pin_key), (80, Some(taken)));
}

#[test]
fn clipboard_settings_switcher_page_full_height_defaults_true_and_roundtrips() {
    let parsed: ClipboardSettings =
        toml::from_str("enabled = true\n").expect("minimal clipboard settings must parse");
    assert!(parsed.switcher_page_full_height);
    assert!(ClipboardSettings::default().switcher_page_full_height);

    let settings = ClipboardSettings {
        switcher_page_full_height: false,
        ..ClipboardSettings::default()
    };
    let toml_text = toml::to_string_pretty(&settings).expect("serialize");
    assert!(toml_text.contains("switcher_page_full_height = false"));
    let back: ClipboardSettings = toml::from_str(&toml_text).expect("roundtrip");
    assert!(!back.switcher_page_full_height);
}

#[test]
fn reuse_records_when_an_item_was_last_used_and_never_moves_it_back() {
    let settings = enabled_settings();
    let mut index = ClipIndex::new();
    let InsertOutcome::Inserted { id, .. } = index.insert(
        text_clip("gamma"),
        &settings,
        &settings.compiled_ignore(),
        1_000,
    ) else {
        panic!("insert gamma");
    };
    let used = |index: &ClipIndex| index.get(id).and_then(|meta| meta.last_used_ms);
    assert_eq!(used(&index), None, "a fresh copy was never used");
    assert!(index.record_reuse(id, &settings, 5_000));
    assert_eq!(used(&index), Some(5_000));
    // A clock that steps back does not make the use older.
    assert!(index.record_reuse(id, &settings, 4_000));
    assert_eq!(used(&index), Some(5_000));
    assert!(!index.record_reuse(id + 99, &settings, 6_000), "unknown id");
}
