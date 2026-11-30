//! AI tool usage. OpenLogi reads no credentials: Antigravity is asked through
//! its own `agy` usage report, limits of the others come from `CodexBar` when the
//! user has installed it, and Claude's tokens come from its local logs.

use std::collections::{BTreeSet, HashSet};
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Local, Utc};
use openlogi_core::switcher_layout::{AiTool, Reading, ReadingRow, Widget};
use serde_json::Value;

use super::script::run_for;
use super::system::fresh;
use crate::observable::ObservableState;

/// How long a usage command may take; they ask a server.
const COMMAND_LIMIT: Duration = Duration::from_secs(20);

/// Most bytes kept of a usage report.
const REPORT_CAP: usize = 256 * 1024;

/// The tools being sampled now. A report takes seconds, so each is taken on its
/// own thread and the other tiles keep up.
static RUNNING: Mutex<BTreeSet<AiTool>> = Mutex::new(BTreeSet::new());

/// Take the reading of `tool` in the background and store it on the live board,
/// unless that is already under way.
pub(super) fn start(observable: &Arc<ObservableState>, tool: AiTool) {
    if !RUNNING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(tool)
    {
        return;
    }
    let observable = Arc::clone(observable);
    // Moved into the thread, so it also clears the mark when the sampler panics
    // or the thread never starts.
    let marked = Marked(tool);
    let spawned = std::thread::Builder::new()
        .name("openlogi-ai-usage".into())
        .spawn(move || {
            let _marked = marked;
            let reading = sample(tool);
            observable
                .live()
                .store(Widget::AiUsage(tool), reading, Instant::now());
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start the AI usage sampler");
    }
}

/// Holds `tool`'s mark in [`RUNNING`] while its sample is under way; dropping it
/// clears the mark.
struct Marked(AiTool);

impl Drop for Marked {
    fn drop(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

fn sample(tool: AiTool) -> Reading {
    let rows = match tool {
        AiTool::Antigravity => antigravity(),
        AiTool::Claude => codexbar("claude"),
        AiTool::Codex => codexbar("codex"),
    };
    let tokens = (tool == AiTool::Claude).then(claude_tokens_today).flatten();
    reading(rows, tokens)
}

/// The tile for `rows` of limits, the fullest one in front. Without limits it
/// shows `tokens`.
fn reading(mut rows: Vec<ReadingRow>, tokens: Option<u64>) -> Reading {
    let token_text = tokens.map(|count| format!("{} tokens today", short_count(count)));
    let fullest = rows
        .iter()
        .filter(|row| row.percent.is_some())
        .max_by_key(|row| row.percent)
        .cloned();
    let Some(fullest) = fullest else {
        return match tokens {
            Some(count) => fresh(short_count(count), "tokens today".to_owned(), None),
            None => Reading::unavailable(),
        };
    };
    if let Some(value) = tokens.map(short_count) {
        rows.push(ReadingRow {
            label: "Tokens today".to_owned(),
            value,
            percent: None,
        });
    }
    let secondary = token_text.unwrap_or_else(|| format!("{} {}", fullest.label, fullest.value));
    Reading {
        rows,
        ..fresh(
            format!("{}%", fullest.percent.unwrap_or(0)),
            secondary,
            fullest.percent,
        )
    }
}

/// `950`, `12.3K`, `4.5M`, `1.2B`.
fn short_count(count: u64) -> String {
    #[expect(clippy::cast_precision_loss, reason = "display only")]
    let value = count as f64;
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => format!("{:.1}K", value / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1}M", value / 1e6),
        _ => format!("{:.1}B", value / 1e9),
    }
}

/// A command line tool in the places installers put them. The agent is started
/// by launchd, so the user's `PATH` is not its own.
fn tool_path(name: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    home.iter()
        .flat_map(|home| [home.join(".local/bin"), home.join("bin")])
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

fn run_json(tool: &Path, args: &[&str]) -> Option<Value> {
    let tool = tool.to_str()?;
    let output = run_for(
        tool,
        args,
        &[("AGY_CLI_DISABLE_AUTO_UPDATE", "true")],
        COMMAND_LIMIT,
        REPORT_CAP,
    )?;
    serde_json::from_str(&output).ok()
}

fn antigravity() -> Vec<ReadingRow> {
    tool_path("agy")
        .and_then(|agy| run_json(&agy, &["-p", "/usage", "--output-format", "json"]))
        .map(|report| antigravity_rows(&report, Utc::now()))
        .unwrap_or_default()
}

/// The used share of every limit in `agy`'s report.
fn antigravity_rows(report: &Value, now: DateTime<Utc>) -> Vec<ReadingRow> {
    let mut rows = Vec::new();
    let groups = report
        .pointer("/command/data/groups")
        .and_then(Value::as_array);
    for group in groups.into_iter().flatten() {
        let name = group["name"].as_str().unwrap_or("");
        let name = name.split_whitespace().next().unwrap_or(name);
        for bucket in group["buckets"].as_array().into_iter().flatten() {
            let Some(left) = bucket["remaining_fraction"].as_f64() else {
                continue;
            };
            let percent = whole_percent((1.0 - left) * 100.0);
            let window = match bucket["window"].as_str() {
                Some("weekly") => "week",
                Some(other) => other,
                None => "",
            };
            rows.push(limit_row(
                format!("{name} {window}"),
                percent,
                bucket["reset_time"].as_str(),
                now,
            ));
        }
    }
    rows
}

fn codexbar(provider: &str) -> Vec<ReadingRow> {
    tool_path("codexbar")
        .and_then(|tool| {
            run_json(
                &tool,
                &["usage", "--provider", provider, "--format", "json"],
            )
        })
        .map(|report| codexbar_rows(&report, Utc::now()))
        .unwrap_or_default()
}

/// The limits of `CodexBar`'s report: the session, the week, and a third one.
fn codexbar_rows(report: &Value, now: DateTime<Utc>) -> Vec<ReadingRow> {
    let usage = report
        .pointer("/0/usage")
        .unwrap_or_else(|| &report["usage"]);
    [
        ("primary", "5h"),
        ("secondary", "week"),
        ("tertiary", "other"),
    ]
    .into_iter()
    .filter_map(|(key, label)| {
        let window = usage.get(key)?;
        let percent = whole_percent(window["usedPercent"].as_f64()?);
        Some(limit_row(
            label.to_owned(),
            percent,
            window["resetsAt"].as_str(),
            now,
        ))
    })
    .collect()
}

fn whole_percent(value: f64) -> u8 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=100 first"
    )]
    let percent = value.round().clamp(0.0, 100.0) as u8;
    percent
}

fn limit_row(label: String, percent: u8, reset: Option<&str>, now: DateTime<Utc>) -> ReadingRow {
    let left = reset
        .and_then(|reset| DateTime::parse_from_rfc3339(reset).ok())
        .map(|reset| reset.with_timezone(&Utc) - now)
        .filter(|left| left.num_minutes() > 0)
        .map(|left| match (left.num_days(), left.num_hours()) {
            (0, 0) => format!(" · {}m", left.num_minutes()),
            (0, hours) => format!(" · {hours}h"),
            (days, _) => format!(" · {days}d"),
        })
        .unwrap_or_default();
    ReadingRow {
        label,
        value: format!("{percent}%{left}"),
        percent: Some(percent),
    }
}

/// Tokens Claude Code sent and received today, cache reads left out: they are
/// counted again on every turn and would hide the rest. `None` without logs.
fn claude_tokens_today() -> Option<u64> {
    let root = PathBuf::from(std::env::var_os("HOME")?).join(".claude/projects");
    let midnight = Local::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)?
        .and_local_timezone(Local)
        .earliest()?;
    let changed_after = SystemTime::from(midnight);
    let mut files = Vec::new();
    log_files(&root, changed_after, 0, &mut files);
    let mut seen = HashSet::new();
    let mut total = 0u64;
    for file in files {
        let Ok(file) = std::fs::File::open(file) else {
            continue;
        };
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            total = total.saturating_add(line_tokens(&line, midnight.to_utc(), &mut seen));
        }
    }
    root.is_dir().then_some(total)
}

fn log_files(dir: &Path, changed_after: SystemTime, depth: u8, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            log_files(&path, changed_after, depth + 1, out);
        } else if path.extension().is_some_and(|ext| ext == "jsonl")
            && meta.modified().is_ok_and(|at| at >= changed_after)
        {
            out.push(path);
        }
    }
}

/// The tokens one log line adds, counting each message once.
fn line_tokens(line: &str, since: DateTime<Utc>, seen: &mut HashSet<String>) -> u64 {
    if !line.contains("\"usage\"") {
        return 0;
    }
    let Ok(entry) = serde_json::from_str::<Value>(line) else {
        return 0;
    };
    let today = entry["timestamp"]
        .as_str()
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .is_some_and(|at| at.with_timezone(&Utc) >= since);
    let message = &entry["message"];
    let Some(id) = message["id"].as_str().filter(|_| today) else {
        return 0;
    };
    if !seen.insert(id.to_owned()) {
        return 0;
    }
    [
        "input_tokens",
        "output_tokens",
        "cache_creation_input_tokens",
    ]
    .into_iter()
    .filter_map(|key| message["usage"][key].as_u64())
    .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .expect("a valid time")
            .with_timezone(&Utc)
    }

    #[test]
    fn antigravity_report_becomes_used_shares() {
        let report = json!({"command": {"data": {"groups": [{
            "name": "Gemini Models",
            "buckets": [
                {"window": "weekly", "remaining_fraction": 0.71, "reset_time": "2026-12-01T04:00:00Z"},
                {"window": "5h", "remaining_fraction": 0, "reset_time": "2026-11-24T18:30:00Z"},
            ],
        }]}}});
        let rows = antigravity_rows(&report, at("2026-11-24T16:00:00Z"));
        assert_eq!(rows[0].label, "Gemini week");
        assert_eq!(rows[0].value, "29% · 6d");
        assert_eq!(rows[1].value, "100% · 2h");
        assert_eq!(reading(rows, None).primary, "100%");
    }

    #[test]
    fn codexbar_report_is_read_and_absence_falls_back_to_tokens() {
        let report = json!([{"usage": {"primary": {"usedPercent": 42.4}, "secondary": null}}]);
        let rows = codexbar_rows(&report, at("2026-11-24T16:00:00Z"));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].value, "42%");
        assert_eq!(reading(Vec::new(), Some(1_500)).primary, "1.5K");
        assert_eq!(
            reading(Vec::new(), None).freshness,
            openlogi_core::switcher_layout::Freshness::Unavailable
        );
    }

    #[test]
    fn each_message_of_today_counts_once() {
        let mut seen = HashSet::new();
        let since = at("2026-11-24T00:00:00Z");
        let line = r#"{"timestamp":"2026-11-24T01:00:00Z","message":{"id":"m","usage":{"input_tokens":2,"output_tokens":3,"cache_read_input_tokens":99}}}"#;
        assert_eq!(line_tokens(line, since, &mut seen), 5);
        assert_eq!(line_tokens(line, since, &mut seen), 0);
        let old = line.replace("11-24", "11-23").replace("\"m\"", "\"n\"");
        assert_eq!(line_tokens(&old, since, &mut seen), 0);
    }
}
