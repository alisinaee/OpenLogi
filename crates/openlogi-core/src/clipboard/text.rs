//! Grapheme-safe truncation, RTL/LTR base-direction detection, Persian/Arabic
//! character and digit folding, and highlight-range search.

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use unicode_bidi::{BidiClass, bidi_class};
use unicode_segmentation::UnicodeSegmentation;

use crate::clipboard::settings::ClipSearchMode;

/// Base paragraph direction of a clipboard row.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextDirection {
    /// Left-to-right (Latin, Cyrillic, CJK, digits-only, or empty).
    #[default]
    Ltr,
    /// Right-to-left (Persian, Arabic, Hebrew, etc.).
    Rtl,
}

/// Detect the natural base direction of `text` using the UAX #9 P2/P3
/// first-strong character rule.
#[must_use]
pub fn text_direction(text: &str) -> TextDirection {
    for ch in text.chars() {
        match bidi_class(ch) {
            BidiClass::R | BidiClass::AL => return TextDirection::Rtl,
            BidiClass::L => return TextDirection::Ltr,
            _ => {}
        }
    }
    TextDirection::Ltr
}

/// Remove the last extended grapheme cluster of `text`, if any.
pub fn drop_last_grapheme(text: &mut String) {
    if let Some((start, _)) = text.grapheme_indices(true).next_back() {
        text.truncate(start);
    }
}

/// Truncate `text` to at most `max_graphemes` extended grapheme clusters
/// without ever splitting a surrogate, combining sequence, ZWNJ cluster, or
/// emoji ZWJ sequence. When truncated and `max_graphemes >= 1`, the final
/// grapheme is `'…'` so the total grapheme count stays `<= max_graphemes`.
#[must_use]
pub fn truncate_graphemes(text: &str, max_graphemes: usize) -> String {
    if max_graphemes == 0 {
        return String::new();
    }
    let mut iter = text.grapheme_indices(true);
    for (count, (byte_idx, g)) in (&mut iter).enumerate() {
        if count + 1 == max_graphemes {
            let keep_before_ellipsis_end = byte_idx;
            let exact_end = byte_idx + g.len();
            if iter.next().is_none() {
                return text[..exact_end].to_owned();
            }
            let mut out = String::with_capacity(keep_before_ellipsis_end + '…'.len_utf8());
            out.push_str(&text[..keep_before_ellipsis_end]);
            out.push('…');
            return out;
        }
    }
    text.to_owned()
}

/// Collapse runs of newlines/tabs into single spaces for compact preview text,
/// then truncate on grapheme boundaries to `max_graphemes`.
#[must_use]
pub fn collapse_preview(text: &str, max_graphemes: usize) -> String {
    let trimmed = text.trim();
    let mut collapsed = String::with_capacity(trimmed.len().min(max_graphemes * 4));
    let mut prev_space = false;
    for ch in trimmed.chars() {
        if ch == '\r' || ch == '\n' || ch == '\t' {
            if !prev_space && !collapsed.is_empty() {
                collapsed.push(' ');
                prev_space = true;
            }
        } else {
            prev_space = ch == ' ';
            collapsed.push(ch);
        }
    }
    truncate_graphemes(&collapsed, max_graphemes)
}

/// Fold a single character for case-insensitive, Persian/Arabic-equivalent, and
/// digit-equivalent matching:
///
/// - Arabic Yeh (`ي` U+064A), Alef Maksura (`ى` U+0649), and Urdu Barree Yeh
///   (`ے` U+06D2) → Persian Yeh (`ی` U+06CC)
/// - Arabic Kaf (`ك` U+0643) → Persian Keheh (`ک` U+06A9)
/// - Extended Arabic-Indic / Persian digits (`۰`..`۹` U+06F0..U+06F9) and
///   Arabic-Indic digits (`٠`..`٩` U+0660..U+0669) → ASCII `'0'`..`'9'`
/// - Unicode lowercase folding for single-char lowercase mappings.
#[must_use]
pub fn fold_char(ch: char) -> char {
    match ch {
        '\u{064A}' | '\u{0649}' | '\u{06CC}' | '\u{06D2}' => '\u{06CC}',
        '\u{0643}' | '\u{06A9}' => '\u{06A9}',
        '\u{06F0}'..='\u{06F9}' => {
            char::from_u32(u32::from(b'0') + (u32::from(ch) - 0x06F0)).unwrap_or(ch)
        }
        '\u{0660}'..='\u{0669}' => {
            char::from_u32(u32::from(b'0') + (u32::from(ch) - 0x0660)).unwrap_or(ch)
        }
        other => {
            let mut lower = other.to_lowercase();
            let first = lower.next().unwrap_or(other);
            if lower.next().is_none() { first } else { other }
        }
    }
}

/// Normalize an entire string using [`fold_char`].
#[must_use]
pub fn normalize_for_search(text: &str) -> String {
    text.chars().map(fold_char).collect()
}

/// UTF-8 byte span `(start, end)` inside the original searched string, aligned
/// to extended grapheme boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MatchSpan {
    /// Inclusive UTF-8 start byte index in the original string.
    pub start: u32,
    /// Exclusive UTF-8 end byte index in the original string.
    pub end: u32,
}

impl MatchSpan {
    /// Convert to `usize` range for slicing.
    #[must_use]
    pub const fn as_range(self) -> std::ops::Range<usize> {
        (self.start as usize)..(self.end as usize)
    }
}

/// Mapping from folded string offsets back to original UTF-8 byte spans.
struct FoldedText<'a> {
    original: &'a str,
    folded: String,
    /// For each character in `folded`, `(folded_byte_start, orig_byte_start, orig_byte_end)`.
    chars: Vec<(usize, usize, usize)>,
    /// Sorted grapheme boundary byte indices in `original` (including `0` and `original.len()`).
    grapheme_bounds: Vec<usize>,
}

impl<'a> FoldedText<'a> {
    fn new(original: &'a str) -> Self {
        let mut folded = String::with_capacity(original.len());
        let mut chars = Vec::new();
        for (orig_start, ch) in original.char_indices() {
            let orig_end = orig_start + ch.len_utf8();
            let f_start = folded.len();
            let mapped = fold_char(ch);
            folded.push(mapped);
            chars.push((f_start, orig_start, orig_end));
        }
        let mut grapheme_bounds: Vec<usize> = original
            .grapheme_indices(true)
            .map(|(idx, _)| idx)
            .collect();
        grapheme_bounds.push(original.len());
        Self {
            original,
            folded,
            chars,
            grapheme_bounds,
        }
    }

    /// Map a UTF-8 byte range `[f_start..f_end]` inside `self.folded` back to a
    /// grapheme-aligned [`MatchSpan`] in `self.original`.
    fn map_folded_byte_range(&self, f_start: usize, f_end: usize) -> Option<MatchSpan> {
        if f_start >= f_end || self.chars.is_empty() {
            return None;
        }
        let first_idx = self.chars.partition_point(|&(b, _, _)| b < f_start);
        let last_idx = self.chars.partition_point(|&(b, _, _)| b < f_end);
        if first_idx >= self.chars.len() || last_idx == 0 || first_idx >= last_idx {
            return None;
        }
        let raw_start = self.chars[first_idx].1;
        let raw_end = self.chars[last_idx - 1].2;
        self.snap_to_graphemes(raw_start, raw_end)
    }

    fn snap_to_graphemes(&self, raw_start: usize, raw_end: usize) -> Option<MatchSpan> {
        if raw_start >= raw_end || raw_end > self.original.len() {
            return None;
        }
        // Snap `start` down to the containing grapheme start, and `end` up to
        // the containing grapheme end so combining marks / ZWNJ / ZWJ are never split.
        let start_pos = self
            .grapheme_bounds
            .partition_point(|&b| b <= raw_start)
            .saturating_sub(1);
        let end_pos = self.grapheme_bounds.partition_point(|&b| b < raw_end);
        let start = self.grapheme_bounds.get(start_pos).copied()?;
        let end = self
            .grapheme_bounds
            .get(end_pos)
            .copied()
            .unwrap_or(self.original.len());
        let start_u32 = u32::try_from(start).ok()?;
        let end_u32 = u32::try_from(end).ok()?;
        (start_u32 < end_u32).then_some(MatchSpan {
            start: start_u32,
            end: end_u32,
        })
    }
}

/// Merge overlapping or adjacent [`MatchSpan`]s in ascending order.
pub(crate) fn merge_spans(mut spans: Vec<MatchSpan>) -> Vec<MatchSpan> {
    if spans.len() <= 1 {
        return spans;
    }
    spans.sort_unstable();
    let mut merged: Vec<MatchSpan> = Vec::with_capacity(spans.len());
    for span in spans {
        if let Some(last) = merged.last_mut()
            && span.start <= last.end
        {
            last.end = last.end.max(span.end);
        } else {
            merged.push(span);
        }
    }
    merged
}

/// A search query prepared once per search pass, so that regex queries are
/// compiled (and rejected) a single time instead of once per field.
#[derive(Debug)]
pub struct CompiledQuery {
    matcher: Option<Matcher>,
}

#[derive(Debug)]
enum Matcher {
    Exact(String),
    Fuzzy(String),
    Regex(Regex),
    Mixed(String),
}

impl CompiledQuery {
    /// Trim and prepare `query` for `mode`. Returns `Err(regex_error)` only when
    /// `mode == ClipSearchMode::Regex` and `query` is not a valid regex.
    pub fn new(query: &str, mode: ClipSearchMode) -> Result<Self, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Self { matcher: None });
        }
        let matcher = match mode {
            ClipSearchMode::Exact => Matcher::Exact(normalize_for_search(trimmed)),
            ClipSearchMode::Fuzzy => Matcher::Fuzzy(normalize_for_search(trimmed)),
            ClipSearchMode::Regex => Matcher::Regex(
                RegexBuilder::new(&fold_regex_pattern(trimmed))
                    .case_insensitive(true)
                    .size_limit(1 << 20)
                    .build()
                    .map_err(|err| err.to_string())?,
            ),
            ClipSearchMode::Mixed => Matcher::Mixed(trimmed.to_owned()),
        };
        Ok(Self {
            matcher: Some(matcher),
        })
    }
}

/// Outcome of matching one text field against a prepared query: `(score, spans)`.
///
/// Higher score means stronger match.
#[must_use]
pub fn search_field(text: &str, query: &CompiledQuery) -> Option<(i64, Vec<MatchSpan>)> {
    let Some(matcher) = &query.matcher else {
        return Some((0, Vec::new()));
    };
    let folded = FoldedText::new(text);
    match matcher {
        Matcher::Exact(needle) => match_exact(&folded, needle),
        Matcher::Fuzzy(needle) => match_fuzzy(&folded, needle),
        Matcher::Regex(re) => match_regex(&folded, re),
        Matcher::Mixed(query) => match_mixed(&folded, query),
    }
}

fn match_exact(folded: &FoldedText<'_>, needle: &str) -> Option<(i64, Vec<MatchSpan>)> {
    if needle.is_empty() {
        return Some((0, Vec::new()));
    }
    let mut spans = Vec::new();
    let mut first_pos = None;
    let mut offset = 0usize;
    while let Some(rel) = folded.folded[offset..].find(needle) {
        let start = offset + rel;
        let end = start + needle.len();
        if first_pos.is_none() {
            first_pos = Some(start);
        }
        if let Some(span) = folded.map_folded_byte_range(start, end) {
            spans.push(span);
        }
        offset = end;
    }
    let first = first_pos?;
    let first_penalty = i64::try_from(first.min(10_000)).unwrap_or(10_000);
    let count_bonus = i64::try_from(spans.len().min(16)).unwrap_or(16) * 10;
    let prefix_bonus = if first == 0 { 500 } else { 0 };
    Some((
        10_000 + prefix_bonus + count_bonus - first_penalty,
        merge_spans(spans),
    ))
}

fn match_fuzzy(folded: &FoldedText<'_>, needle: &str) -> Option<(i64, Vec<MatchSpan>)> {
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.is_empty() {
        return Some((0, Vec::new()));
    }
    let hay_chars: Vec<(usize, char)> = folded.folded.char_indices().collect();
    if needle_chars.len() > hay_chars.len() {
        return None;
    }

    let mut matched_char_indices = Vec::with_capacity(needle_chars.len());
    let mut h_idx = 0usize;
    let mut score: i64 = 1_000;
    let mut prev_match: Option<usize> = None;

    for &nc in &needle_chars {
        let mut found = None;
        while h_idx < hay_chars.len() {
            if hay_chars[h_idx].1 == nc {
                found = Some(h_idx);
                h_idx += 1;
                break;
            }
            h_idx += 1;
        }
        let pos = found?;
        if let Some(prev) = prev_match {
            if pos == prev + 1 {
                score += 40;
            } else {
                let gap = i64::try_from(pos - prev - 1).unwrap_or(500).min(500);
                score -= gap;
            }
        } else if pos == 0 {
            score += 120;
        } else {
            score -= i64::try_from(pos.min(300)).unwrap_or(300);
        }
        // Word-boundary bonus.
        if pos == 0
            || hay_chars
                .get(pos.wrapping_sub(1))
                .is_some_and(|(_, prev_ch)| !prev_ch.is_alphanumeric())
        {
            score += 25;
        }
        prev_match = Some(pos);
        matched_char_indices.push(pos);
    }

    let mut spans = Vec::with_capacity(matched_char_indices.len());
    for pos in matched_char_indices {
        let f_start = hay_chars[pos].0;
        let f_end = f_start + hay_chars[pos].1.len_utf8();
        if let Some(span) = folded.map_folded_byte_range(f_start, f_end) {
            spans.push(span);
        }
    }
    Some((score, merge_spans(spans)))
}

/// Fold Persian/Arabic letters and Persian/Arabic digits in a regex pattern
/// without touching ASCII regex syntax or escapes.
fn fold_regex_pattern(pattern: &str) -> String {
    pattern
        .chars()
        .map(|ch| if ch.is_ascii() { ch } else { fold_char(ch) })
        .collect()
}

fn match_regex(folded: &FoldedText<'_>, re: &Regex) -> Option<(i64, Vec<MatchSpan>)> {
    let mut spans = Vec::new();
    let mut first_start = None;
    let mut matched_any = false;
    for m in re.find_iter(&folded.folded) {
        matched_any = true;
        if first_start.is_none() {
            first_start = Some(m.start());
        }
        if m.start() < m.end()
            && let Some(span) = folded.map_folded_byte_range(m.start(), m.end())
        {
            spans.push(span);
        }
    }
    if !matched_any {
        return None;
    }
    let first_penalty = i64::try_from(first_start.unwrap_or(0).min(10_000)).unwrap_or(10_000);
    Some((8_000 - first_penalty, merge_spans(spans)))
}

fn match_mixed(folded: &FoldedText<'_>, query: &str) -> Option<(i64, Vec<MatchSpan>)> {
    let normalized = normalize_for_search(query);
    if let Some((exact_score, exact_spans)) = match_exact(folded, &normalized) {
        return Some((exact_score + 2_000, exact_spans));
    }
    let tokens: Vec<&str> = normalized.split_whitespace().collect();
    if tokens.is_empty() {
        return Some((0, Vec::new()));
    }
    let mut total_score = 0i64;
    let mut all_spans = Vec::new();
    for token in tokens {
        if let Some((s, spans)) = match_exact(folded, token) {
            total_score += s;
            all_spans.extend(spans);
        } else if let Some((s, spans)) = match_fuzzy(folded, token) {
            total_score += s;
            all_spans.extend(spans);
        } else {
            return None;
        }
    }
    Some((total_score, merge_spans(all_spans)))
}
