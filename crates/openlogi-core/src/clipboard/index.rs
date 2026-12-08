//! Pure in-memory clipboard history index: deduplication, retention, pinning,
//! renaming, deletion, clearing, and highlight-range search.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::clipboard::settings::{
    ClipSearchMode, ClipSort, ClipboardSettings, IgnoreRules, PinsPosition,
};
use crate::clipboard::text::{CompiledQuery, MatchSpan, search_field, truncate_graphemes};
use crate::clipboard::{ClipId, ClipKind, ClipMeta, ContentHash, ImageSize, MAX_PREVIEW_CHARS};

const MS_PER_DAY: i64 = 86_400_000;

/// Ordered pool of unique shortcut letters assigned to pinned items.
///
/// Lowercase ASCII letters come first (`a`..`z`), followed by uppercase ASCII
/// letters (`A`..`Z`) and Greek lowercase letters so pinning never runs out in
/// practice while keeping every key `char::is_alphabetic()`.
pub const PIN_KEYS: &[char] = &[
    'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p', 'q', 'r', 's',
    't', 'u', 'v', 'w', 'x', 'y', 'z', 'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L',
    'M', 'N', 'O', 'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z', 'α', 'β', 'γ', 'δ', 'ε',
    'ζ', 'η', 'θ', 'ι', 'κ', 'λ', 'μ', 'ν', 'ξ', 'ο', 'π', 'ρ', 'σ', 'τ', 'υ', 'φ', 'χ', 'ψ', 'ω',
];

/// One entry stored inside [`ClipIndex`]: its metadata plus its content digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexedClip {
    /// Item metadata.
    pub meta: ClipMeta,
    /// SHA-256 digest of the canonical clipboard representations.
    pub content_hash: ContentHash,
}

/// Candidate clipboard item passed to [`ClipIndex::insert`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewClip {
    /// Semantic item kind.
    pub kind: ClipKind,
    /// Content hash used for deduplication.
    pub content_hash: ContentHash,
    /// Raw or pre-formatted preview text (truncated to [`MAX_PREVIEW_CHARS`]
    /// graphemes on insert).
    pub preview: String,
    /// Source application identifier, if known.
    pub source_app_id: Option<String>,
    /// Source application display name, if known.
    pub source_app_name: Option<String>,
    /// Total byte size across captured representations.
    pub byte_size: u64,
    /// Pixel dimensions when [`Self::kind`] is [`ClipKind::Image`].
    pub image_size: Option<ImageSize>,
    /// OCR text if already available at insert time.
    pub ocr_text: Option<String>,
    /// Number of files when [`Self::kind`] is [`ClipKind::Files`].
    pub file_count: u32,
}

/// History an imported item carries over from the manager it came from,
/// passed to [`ClipIndex::insert_imported`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportedHistory {
    /// When it was first copied, Unix milliseconds.
    pub first_copied_ms: i64,
    /// When it was last copied, Unix milliseconds.
    pub last_copied_ms: i64,
    /// How many times it was copied.
    pub copy_count: u32,
    /// The title the user gave it.
    pub title: Option<String>,
    /// Its pin letter there; `Some` pins it, keeping the letter when free.
    pub pin: Option<char>,
}

/// Why [`ClipIndex::insert`] declined a candidate item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertSkipReason {
    /// Clipboard capture is disabled in settings.
    Disabled,
    /// The item's [`ClipKind`] is turned off in `kept_kinds`.
    KindExcluded,
    /// The item's `byte_size` exceeds `max_item_bytes` or `max_store_bytes`.
    ItemTooLarge,
    /// The source application is excluded by `app_filter_mode` / `ignored_apps`.
    AppFiltered,
    /// The text matched one of `ignored_regexes`.
    MatchedIgnoredRegex,
    /// Pinned items alone already consume `max_items` or `max_store_bytes`.
    CapacityHeldByPins,
}

/// Result of inserting a [`NewClip`] into [`ClipIndex`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InsertOutcome {
    /// A brand-new item was recorded, possibly evicting older unpinned items.
    Inserted {
        /// Assigned [`ClipId`].
        id: ClipId,
        /// Unpinned [`ClipId`]s evicted by retention rules.
        evicted: Vec<ClipId>,
    },
    /// An existing item with the same [`ContentHash`] was updated, moved to the
    /// front of recency, and counted.
    Deduplicated {
        /// Existing item's [`ClipId`].
        id: ClipId,
        /// Updated copy count.
        copy_count: u32,
        /// Unpinned [`ClipId`]s evicted by retention rules.
        evicted: Vec<ClipId>,
    },
    /// The candidate was rejected before entering the index.
    Skipped(InsertSkipReason),
}

/// One matched item returned by [`ClipIndex::search`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipSearchHit {
    /// Matched item metadata.
    pub meta: ClipMeta,
    /// Highlighted UTF-8 byte spans inside `meta.preview`.
    pub preview_matches: Vec<MatchSpan>,
    /// Highlighted UTF-8 byte spans inside `meta.custom_title` (when set).
    pub title_matches: Vec<MatchSpan>,
}

/// Output of [`ClipIndex::search`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipSearchResult {
    /// Ordered matching items.
    pub hits: Vec<ClipSearchHit>,
    /// Non-`None` when `mode == ClipSearchMode::Regex` and the query was not a
    /// valid regular expression.
    pub regex_error: Option<String>,
}

/// Summary counts and byte usage of a [`ClipIndex`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipIndexStats {
    /// Total items (pinned + unpinned).
    pub total_items: u32,
    /// Number of pinned items.
    pub pinned_items: u32,
    /// Sum of `byte_size` across all items.
    pub total_bytes: u64,
}

/// Pure in-memory index of clipboard history items.
#[derive(Clone, Debug, Default)]
pub struct ClipIndex {
    /// Items kept in recency order (newest first at index 0).
    entries: Vec<IndexedClip>,
    next_id: ClipId,
}

impl ClipIndex {
    /// Create an empty index.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_id: 1,
        }
    }

    /// Reconstruct an index from persisted entries loaded from disk.
    #[must_use]
    pub fn from_persisted(mut entries: Vec<IndexedClip>) -> Self {
        entries.sort_by(|a, b| {
            b.meta
                .last_copied_ms
                .cmp(&a.meta.last_copied_ms)
                .then_with(|| b.meta.id.cmp(&a.meta.id))
        });
        // Deduplicate any corrupt duplicate IDs or duplicate pin keys defensively.
        let mut seen_ids = std::collections::HashSet::with_capacity(entries.len());
        let mut seen_pins = std::collections::HashSet::new();
        entries.retain_mut(|entry| {
            if entry.meta.id == 0 || !seen_ids.insert(entry.meta.id) {
                return false;
            }
            if let Some(pin) = entry.meta.pin_key
                && !seen_pins.insert(pin)
            {
                entry.meta.pin_key = None;
            }
            entry.meta.preview = truncate_graphemes(&entry.meta.preview, MAX_PREVIEW_CHARS);
            true
        });
        let next_id = entries
            .iter()
            .map(|e| e.meta.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .max(1);
        Self { entries, next_id }
    }

    /// Number of items currently in the index.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index holds no items.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Aggregate item counts and byte totals.
    #[must_use]
    pub fn stats(&self) -> ClipIndexStats {
        let total_items = u32::try_from(self.entries.len()).unwrap_or(u32::MAX);
        let pinned_items =
            u32::try_from(self.entries.iter().filter(|e| e.meta.is_pinned()).count())
                .unwrap_or(u32::MAX);
        let total_bytes = self
            .entries
            .iter()
            .fold(0u64, |acc, e| acc.saturating_add(e.meta.byte_size));
        ClipIndexStats {
            total_items,
            pinned_items,
            total_bytes,
        }
    }

    /// Borrow all indexed entries in internal recency order.
    #[must_use]
    pub fn entries(&self) -> &[IndexedClip] {
        &self.entries
    }

    /// Look up one entry by [`ClipId`].
    #[must_use]
    pub fn get(&self, id: ClipId) -> Option<&ClipMeta> {
        self.entries
            .iter()
            .find(|e| e.meta.id == id)
            .map(|e| &e.meta)
    }

    /// Look up one full indexed entry (including content hash) by [`ClipId`].
    #[must_use]
    pub fn get_indexed(&self, id: ClipId) -> Option<&IndexedClip> {
        self.entries.iter().find(|e| e.meta.id == id)
    }

    /// Insert `clip` at `now_ms`, deduplicating by [`ContentHash`] and applying
    /// `settings` filters and retention limits.
    pub fn insert(
        &mut self,
        clip: NewClip,
        settings: &ClipboardSettings,
        ignore: &IgnoreRules,
        now_ms: i64,
    ) -> InsertOutcome {
        if let Some(reason) = admission_refusal(&clip, settings, ignore) {
            return InsertOutcome::Skipped(reason);
        }

        let preview = truncate_graphemes(&clip.preview, MAX_PREVIEW_CHARS);

        if let Some(pos) = self
            .entries
            .iter()
            .position(|e| e.content_hash == clip.content_hash)
        {
            let mut existing = self.entries.remove(pos);
            existing.meta.copy_count = existing.meta.copy_count.saturating_add(1);
            existing.meta.last_copied_ms = now_ms.max(existing.meta.last_copied_ms);
            existing.meta.preview = preview;
            existing.meta.byte_size = clip.byte_size;
            existing.meta.kind = clip.kind;
            existing.meta.image_size = clip.image_size;
            existing.meta.file_count = clip.file_count;
            if clip.source_app_id.is_some() {
                existing.meta.source_app_id = clip.source_app_id;
            }
            if clip.source_app_name.is_some() {
                existing.meta.source_app_name = clip.source_app_name;
            }
            if clip.ocr_text.is_some() {
                existing.meta.ocr_text = clip.ocr_text;
            }
            let id = existing.meta.id;
            let copy_count = existing.meta.copy_count;
            self.entries.insert(0, existing);
            let evicted = self.enforce_retention_preserving(settings, now_ms, Some(id));
            return InsertOutcome::Deduplicated {
                id,
                copy_count,
                evicted,
            };
        }

        // Ensure pinned items alone do not already leave zero room for a new unpinned entry.
        let pinned_count = self.entries.iter().filter(|e| e.meta.is_pinned()).count();
        let pinned_bytes = self
            .entries
            .iter()
            .filter(|e| e.meta.is_pinned())
            .fold(0u64, |acc, e| acc.saturating_add(e.meta.byte_size));
        if pinned_count >= usize::from(settings.max_items.get())
            || pinned_bytes.saturating_add(clip.byte_size) > settings.max_store_bytes
        {
            return InsertOutcome::Skipped(InsertSkipReason::CapacityHeldByPins);
        }

        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        let entry = IndexedClip {
            meta: ClipMeta {
                id,
                kind: clip.kind,
                preview,
                source_app_id: clip.source_app_id,
                source_app_name: clip.source_app_name,
                first_copied_ms: now_ms,
                last_copied_ms: now_ms,
                copy_count: 1,
                byte_size: clip.byte_size,
                pin_key: None,
                custom_title: None,
                image_size: clip.image_size,
                ocr_text: clip.ocr_text,
                file_count: clip.file_count,
                last_used_ms: None,
            },
            content_hash: clip.content_hash,
        };
        self.entries.insert(0, entry);
        let evicted = self.enforce_retention_preserving(settings, now_ms, None);
        InsertOutcome::Inserted { id, evicted }
    }

    /// Insert an item imported from another clipboard manager, keeping its own
    /// history: when it was first and last copied, how often, its title and
    /// its pin. The pin is part of the insert, so retention never sees a pinned
    /// import as an evictable unpinned one. The item lands at its place in
    /// recency by `history.last_copied_ms`, not at the front, and retention runs
    /// at `now_ms`, the real time of the import.
    ///
    /// An item already present (same [`ContentHash`]) is merged: the wider
    /// copied-at range, the higher count, and the import's title and pin only
    /// where the existing item has none.
    pub fn insert_imported(
        &mut self,
        clip: NewClip,
        history: ImportedHistory,
        settings: &ClipboardSettings,
        ignore: &IgnoreRules,
        now_ms: i64,
    ) -> InsertOutcome {
        if let Some(reason) = admission_refusal(&clip, settings, ignore) {
            return InsertOutcome::Skipped(reason);
        }
        let first_ms = history.first_copied_ms.min(history.last_copied_ms);
        let last_ms = history.last_copied_ms;
        let title = history
            .title
            .map(|t| truncate_graphemes(t.trim(), MAX_PREVIEW_CHARS))
            .filter(|t| !t.is_empty());

        if let Some(pos) = self
            .entries
            .iter()
            .position(|e| e.content_hash == clip.content_hash)
        {
            let wants_pin = history.pin.is_some() && !self.entries[pos].meta.is_pinned();
            let pin_key = wants_pin
                .then(|| self.pin_letter_for(history.pin))
                .flatten();
            let meta = &mut self.entries[pos].meta;
            meta.first_copied_ms = meta.first_copied_ms.min(first_ms);
            meta.last_copied_ms = meta.last_copied_ms.max(last_ms);
            meta.copy_count = meta.copy_count.max(history.copy_count.max(1));
            if meta.custom_title.is_none() {
                meta.custom_title = title;
            }
            if pin_key.is_some() {
                meta.pin_key = pin_key;
            }
            let id = meta.id;
            let copy_count = meta.copy_count;
            let evicted = self.enforce_retention_preserving(settings, now_ms, Some(id));
            return InsertOutcome::Deduplicated {
                id,
                copy_count,
                evicted,
            };
        }

        let pinned_count = self.entries.iter().filter(|e| e.meta.is_pinned()).count();
        if pinned_count >= usize::from(settings.max_items.get()) {
            return InsertOutcome::Skipped(InsertSkipReason::CapacityHeldByPins);
        }
        let pin_key = history
            .pin
            .is_some()
            .then(|| self.pin_letter_for(history.pin))
            .flatten();
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        let entry = IndexedClip {
            meta: ClipMeta {
                id,
                kind: clip.kind,
                preview: truncate_graphemes(&clip.preview, MAX_PREVIEW_CHARS),
                source_app_id: clip.source_app_id,
                source_app_name: clip.source_app_name,
                first_copied_ms: first_ms,
                last_copied_ms: last_ms,
                copy_count: history.copy_count.max(1),
                byte_size: clip.byte_size,
                pin_key,
                custom_title: title,
                image_size: clip.image_size,
                ocr_text: clip.ocr_text,
                file_count: clip.file_count,
                last_used_ms: None,
            },
            content_hash: clip.content_hash,
        };
        let at = self
            .entries
            .iter()
            .position(|e| e.meta.last_copied_ms < last_ms)
            .unwrap_or(self.entries.len());
        self.entries.insert(at, entry);
        let evicted = self.enforce_retention_preserving(settings, now_ms, Some(id));
        if evicted.contains(&id) {
            return InsertOutcome::Skipped(InsertSkipReason::CapacityHeldByPins);
        }
        InsertOutcome::Inserted { id, evicted }
    }

    /// `wanted` when it is a valid, free pin letter, otherwise the next free one.
    fn pin_letter_for(&self, wanted: Option<char>) -> Option<char> {
        wanted
            .filter(|c| c.is_alphabetic())
            .filter(|c| !self.entries.iter().any(|e| e.meta.pin_key == Some(*c)))
            .or_else(|| self.next_available_pin_letter())
    }

    /// Record that `id` was chosen/reused from history at `now_ms`, which
    /// sets its `last_used_ms`.
    ///
    /// When `settings.move_to_top_on_reuse` is enabled, moves `id` to the front
    /// of recency and updates `last_copied_ms`. Returns `true` if `id` exists.
    pub fn record_reuse(&mut self, id: ClipId, settings: &ClipboardSettings, now_ms: i64) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.meta.id == id) else {
            return false;
        };
        let used = &mut self.entries[pos].meta.last_used_ms;
        *used = Some(used.map_or(now_ms, |then| then.max(now_ms)));
        if settings.move_to_top_on_reuse {
            let mut entry = self.entries.remove(pos);
            entry.meta.last_copied_ms = now_ms.max(entry.meta.last_copied_ms);
            self.entries.insert(0, entry);
        }
        true
    }

    /// Enforce `max_age_days`, `max_items`, and `max_store_bytes`, returning the
    /// [`ClipId`]s of evicted unpinned items.
    ///
    /// **Pins never expire:** items with `pin_key.is_some()` are never evicted
    /// by age, count, or byte budget.
    pub fn enforce_retention(&mut self, settings: &ClipboardSettings, now_ms: i64) -> Vec<ClipId> {
        self.enforce_retention_preserving(settings, now_ms, None)
    }

    fn enforce_retention_preserving(
        &mut self,
        settings: &ClipboardSettings,
        now_ms: i64,
        protect_from_age: Option<ClipId>,
    ) -> Vec<ClipId> {
        let mut evicted = Vec::new();

        // 1. Age limit (0 = forever). Never evict pinned items.
        if settings.max_age_days > 0 {
            let max_age_ms = i64::from(settings.max_age_days).saturating_mul(MS_PER_DAY);
            let cutoff = now_ms.saturating_sub(max_age_ms);
            self.entries.retain(|entry| {
                if entry.meta.is_pinned()
                    || Some(entry.meta.id) == protect_from_age
                    || entry.meta.last_copied_ms >= cutoff
                {
                    true
                } else {
                    evicted.push(entry.meta.id);
                    false
                }
            });
        }

        // 2. Item count limit (`max_items` in 1..=999). Evict oldest unpinned
        //    entries from the tail until `len <= max_items` or only pinned
        //    entries remain.
        let max_items = usize::from(settings.max_items.get());
        while self.entries.len() > max_items {
            let Some(victim_idx) = self.oldest_unpinned_index() else {
                break;
            };
            let removed = self.entries.remove(victim_idx);
            evicted.push(removed.meta.id);
        }

        // 3. Total store byte budget (`max_store_bytes`). Evict oldest unpinned
        //    entries while total bytes exceed the budget.
        loop {
            let total_bytes = self
                .entries
                .iter()
                .fold(0u64, |acc, e| acc.saturating_add(e.meta.byte_size));
            if total_bytes <= settings.max_store_bytes {
                break;
            }
            let Some(victim_idx) = self.oldest_unpinned_index() else {
                break;
            };
            let removed = self.entries.remove(victim_idx);
            evicted.push(removed.meta.id);
        }

        evicted
    }

    fn oldest_unpinned_index(&self) -> Option<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.meta.is_pinned())
            .min_by(|(idx_a, a), (idx_b, b)| {
                a.meta
                    .last_copied_ms
                    .cmp(&b.meta.last_copied_ms)
                    .then_with(|| idx_b.cmp(idx_a))
            })
            .map(|(idx, _)| idx)
    }

    /// Pin `id` with a deterministic, stable, unique letter.
    ///
    /// If `id` is already pinned, its existing letter is returned unchanged.
    /// Never modifies any other item's assigned pin letter.
    pub fn pin(&mut self, id: ClipId) -> Option<char> {
        let existing_pin = self.get(id)?.pin_key;
        if let Some(ch) = existing_pin {
            return Some(ch);
        }
        let chosen = self.next_available_pin_letter()?;
        let entry = self.entries.iter_mut().find(|e| e.meta.id == id)?;
        entry.meta.pin_key = Some(chosen);
        Some(chosen)
    }

    /// Unpin `id`, freeing its shortcut letter without changing any other item's
    /// pin letter. Returns `true` if `id` was pinned.
    pub fn unpin(&mut self, id: ClipId) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.meta.id == id) else {
            return false;
        };
        entry.meta.pin_key.take().is_some()
    }

    /// Toggle the pinned state of `id`, returning the resulting `pin_key` (or
    /// `None` if `id` does not exist).
    pub fn toggle_pin(&mut self, id: ClipId) -> Option<Option<char>> {
        let is_pinned = self.get(id)?.is_pinned();
        if is_pinned {
            self.unpin(id);
            Some(None)
        } else {
            Some(self.pin(id))
        }
    }

    fn next_available_pin_letter(&self) -> Option<char> {
        for &candidate in PIN_KEYS {
            if !self
                .entries
                .iter()
                .any(|e| e.meta.pin_key == Some(candidate))
            {
                return Some(candidate);
            }
        }
        // Fallback beyond the 76-letter table: find the first unused alphabetic
        // BMP character starting from U+0100 (Latin Extended-A).
        (0x0100u32..=0x024F)
            .filter_map(char::from_u32)
            .filter(|c| c.is_alphabetic())
            .find(|&candidate| {
                !self
                    .entries
                    .iter()
                    .any(|e| e.meta.pin_key == Some(candidate))
            })
    }

    /// Delete one item by `id` (pinned or unpinned). Returns `true` if removed.
    pub fn delete(&mut self, id: ClipId) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.meta.id == id) else {
            return false;
        };
        self.entries.remove(pos);
        true
    }

    /// Remove all unpinned items, keeping every pinned item intact. Returns the
    /// removed [`ClipId`]s.
    pub fn clear_unpinned(&mut self) -> Vec<ClipId> {
        let mut removed = Vec::new();
        self.entries.retain(|entry| {
            if entry.meta.is_pinned() {
                true
            } else {
                removed.push(entry.meta.id);
                false
            }
        });
        removed
    }

    /// Remove every item in the index, pinned and unpinned alike. Returns all
    /// removed [`ClipId`]s.
    pub fn clear_all(&mut self) -> Vec<ClipId> {
        self.entries.drain(..).map(|e| e.meta.id).collect()
    }

    /// Set or clear a custom title on `id` (whitespace-only clears the title).
    /// Returns `true` if `id` exists.
    pub fn rename(&mut self, id: ClipId, title: Option<String>) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.meta.id == id) else {
            return false;
        };
        entry.meta.custom_title = title
            .map(|t| truncate_graphemes(t.trim(), MAX_PREVIEW_CHARS))
            .filter(|t| !t.is_empty());
        true
    }

    /// Store background OCR text on `id` so subsequent searches match image text.
    /// Returns `true` if `id` exists.
    pub fn set_ocr_text(&mut self, id: ClipId, ocr_text: Option<String>) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.meta.id == id) else {
            return false;
        };
        entry.meta.ocr_text = ocr_text
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty());
        true
    }

    /// Return all items ordered according to `settings.sort_by` and
    /// `settings.pins_position`.
    #[must_use]
    pub fn ordered(&self, settings: &ClipboardSettings) -> Vec<&ClipMeta> {
        let mut refs: Vec<(usize, &ClipMeta)> = self
            .entries
            .iter()
            .enumerate()
            .map(|(idx, e)| (idx, &e.meta))
            .collect();
        refs.sort_by(|(idx_a, a), (idx_b, b)| {
            compare_meta(
                a,
                *idx_a,
                b,
                *idx_b,
                settings.sort_by,
                settings.pins_position,
            )
        });
        refs.into_iter().map(|(_, meta)| meta).collect()
    }

    /// Search the index with `query`, using `mode_override` (or
    /// `settings.search_mode` when `None`), returning ordered hits with UTF-8
    /// byte highlight ranges.
    ///
    /// Invalid regex queries never panic: they return an empty hit list and set
    /// [`ClipSearchResult::regex_error`].
    #[must_use]
    pub fn search(
        &self,
        query: &str,
        settings: &ClipboardSettings,
        mode_override: Option<ClipSearchMode>,
    ) -> ClipSearchResult {
        let mode = mode_override.unwrap_or(settings.search_mode);
        let trimmed = query.trim();
        if trimmed.is_empty() {
            let hits = self
                .ordered(settings)
                .into_iter()
                .cloned()
                .map(|meta| ClipSearchHit {
                    meta,
                    preview_matches: Vec::new(),
                    title_matches: Vec::new(),
                })
                .collect();
            return ClipSearchResult {
                hits,
                regex_error: None,
            };
        }

        let compiled = match CompiledQuery::new(trimmed, mode) {
            Ok(compiled) => compiled,
            Err(err) => {
                return ClipSearchResult {
                    hits: Vec::new(),
                    regex_error: Some(err),
                };
            }
        };

        // Matches carry only an index into `entries` and their spans; metadata is
        // cloned once the final order is known.
        let mut scored: Vec<(usize, i64, Vec<MatchSpan>, Vec<MatchSpan>)> = Vec::new();
        for (entry_idx, entry) in self.entries.iter().enumerate() {
            let meta = &entry.meta;

            let preview_res = search_field(&meta.preview, &compiled);
            let title_res = meta
                .custom_title
                .as_deref()
                .and_then(|title| search_field(title, &compiled));
            let ocr_res = meta
                .ocr_text
                .as_deref()
                .and_then(|ocr| search_field(ocr, &compiled));
            let app_res = meta
                .source_app_name
                .as_deref()
                .and_then(|app| search_field(app, &compiled));

            let best_score = [
                title_res.as_ref().map(|(s, _)| *s + 200),
                preview_res.as_ref().map(|(s, _)| *s),
                ocr_res.as_ref().map(|(s, _)| *s - 50),
                app_res.as_ref().map(|(s, _)| *s - 100),
            ]
            .into_iter()
            .flatten()
            .max();

            if let Some(score) = best_score {
                scored.push((
                    entry_idx,
                    score,
                    preview_res.map_or_else(Vec::new, |(_, m)| m),
                    title_res.map_or_else(Vec::new, |(_, m)| m),
                ));
            }
        }

        scored.sort_by(|a, b| {
            let (meta_a, meta_b) = (&self.entries[a.0].meta, &self.entries[b.0].meta);
            pin_group_order(
                meta_a.is_pinned(),
                meta_b.is_pinned(),
                settings.pins_position,
            )
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| compare_within_group(meta_a, a.0, meta_b, b.0, settings.sort_by))
        });

        ClipSearchResult {
            hits: scored
                .into_iter()
                .map(
                    |(entry_idx, _, preview_matches, title_matches)| ClipSearchHit {
                        meta: self.entries[entry_idx].meta.clone(),
                        preview_matches,
                        title_matches,
                    },
                )
                .collect(),
            regex_error: None,
        }
    }
}

fn pin_group_order(a_pinned: bool, b_pinned: bool, pins_position: PinsPosition) -> Ordering {
    if a_pinned == b_pinned {
        return Ordering::Equal;
    }
    match pins_position {
        PinsPosition::Top => b_pinned.cmp(&a_pinned),
        PinsPosition::Bottom => a_pinned.cmp(&b_pinned),
    }
}

fn compare_within_group(
    a: &ClipMeta,
    idx_a: usize,
    b: &ClipMeta,
    idx_b: usize,
    sort_by: ClipSort,
) -> Ordering {
    match sort_by {
        ClipSort::LastCopied => b
            .last_copied_ms
            .cmp(&a.last_copied_ms)
            .then_with(|| idx_a.cmp(&idx_b))
            .then_with(|| b.id.cmp(&a.id)),
        ClipSort::FirstCopied => b
            .first_copied_ms
            .cmp(&a.first_copied_ms)
            .then_with(|| b.id.cmp(&a.id)),
        ClipSort::Count => b
            .copy_count
            .cmp(&a.copy_count)
            .then_with(|| b.last_copied_ms.cmp(&a.last_copied_ms))
            .then_with(|| idx_a.cmp(&idx_b))
            .then_with(|| b.id.cmp(&a.id)),
    }
}

/// Why `settings` refuse `clip` before it reaches the index, if they do.
fn admission_refusal(
    clip: &NewClip,
    settings: &ClipboardSettings,
    ignore: &IgnoreRules,
) -> Option<InsertSkipReason> {
    if !settings.enabled {
        return Some(InsertSkipReason::Disabled);
    }
    if !settings.kept_kinds.allows(clip.kind) {
        return Some(InsertSkipReason::KindExcluded);
    }
    if !settings.allows_app(clip.source_app_id.as_deref()) {
        return Some(InsertSkipReason::AppFiltered);
    }
    if matches!(
        clip.kind,
        ClipKind::Text | ClipKind::RichText | ClipKind::Link | ClipKind::Color
    ) && ignore.should_skip(&clip.preview)
    {
        return Some(InsertSkipReason::MatchedIgnoredRegex);
    }
    if clip.byte_size > settings.max_item_bytes || clip.byte_size > settings.max_store_bytes {
        return Some(InsertSkipReason::ItemTooLarge);
    }
    None
}

fn compare_meta(
    a: &ClipMeta,
    idx_a: usize,
    b: &ClipMeta,
    idx_b: usize,
    sort_by: ClipSort,
    pins_position: PinsPosition,
) -> Ordering {
    pin_group_order(a.is_pinned(), b.is_pinned(), pins_position)
        .then_with(|| compare_within_group(a, idx_a, b, idx_b, sort_by))
}
