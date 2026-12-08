//! The designer's live feed: the agent's switcher sources, read every
//! [`POLL_EVERY`] while the window is open. An unreachable agent gives the
//! sample instead, and the stage says so.

use std::time::Duration;

use gpui::{Context, Task};
use openlogi_core::clipboard::{ClipKind, ClipSummary, TextDirection};
use openlogi_core::switcher_layout::{
    AiTool, ClockStyle, Freshness, MonthGrid, Reading, Rgb, SwitcherSources, Widget,
};
use tokio::sync::{mpsc::UnboundedSender, oneshot};

use super::SwitcherDesignerView;
use crate::services::ipc::{Command, ReadSwitcherSources};
use crate::windows::settings::pinned_apps::discover_installed;

/// How often the designer reads the agent's sources.
pub(crate) const POLL_EVERY: Duration = Duration::from_secs(2);

/// Read the installed apps once, then the agent's sources on every tick, for
/// as long as the window exists.
pub(super) fn spawn_poll(
    cx: &mut Context<SwitcherDesignerView>,
    sender: Option<UnboundedSender<Command>>,
) -> Task<()> {
    cx.spawn(async move |view, cx| {
        let installed = discover_installed(cx).await;
        if view
            .update(cx, |view, cx| {
                view.installed = installed;
                cx.notify();
            })
            .is_err()
        {
            return;
        }
        loop {
            let icon_ids = view
                .read_with(cx, super::SwitcherDesignerView::icon_ids)
                .unwrap_or_default();
            let fetched = match &sender {
                Some(sender) => fetch(sender.clone(), icon_ids).await,
                None => None,
            };
            if view
                .update(cx, |view, cx| {
                    if view.receive_sources(fetched) {
                        cx.notify();
                    }
                })
                .is_err()
            {
                return;
            }
            cx.background_executor().timer(POLL_EVERY).await;
        }
    })
}

/// Ask the agent for its sources. `None` when the IPC thread is gone or the
/// agent could not answer.
async fn fetch(sender: UnboundedSender<Command>, icon_ids: Vec<String>) -> Option<SwitcherSources> {
    let (reply, answer) = oneshot::channel();
    sender
        .send(ReadSwitcherSources { icon_ids, reply }.into())
        .ok()?;
    answer.await.ok().flatten()
}

/// `sources` with a fixed sample reading for every widget of this phase the
/// agent has not sampled yet, so the stage never shows an empty tile. The
/// designer starts no sampler of its own; the real overlay shows real values.
pub(super) fn with_sample_readings(mut sources: SwitcherSources) -> SwitcherSources {
    fill_sample_widget_readings(&mut sources);
    fill_sample_clipboard(&mut sources);
    sources
}

/// Fixed sample readings for every widget the agent has not sampled yet.
fn fill_sample_widget_readings(sources: &mut SwitcherSources) {
    let sample = |primary: &str, secondary: &str, percent: Option<u8>| Reading {
        primary: primary.to_owned(),
        secondary: secondary.to_owned(),
        percent,
        freshness: Freshness::Fresh,
        ..Reading::default()
    };
    let samples = [
        (
            Widget::Clock(ClockStyle::H24),
            sample("14:05", "Tue 10 Nov", None),
        ),
        (
            Widget::Clock(ClockStyle::H12),
            sample("2:05 PM", "Tue 10 Nov", None),
        ),
        (Widget::Cpu, sample("37%", "", Some(37))),
        (Widget::Memory, sample("62%", "9.9 of 16 GB", Some(62))),
        (
            Widget::Storage,
            sample("212 GB", "free of 500 GB", Some(58)),
        ),
        (Widget::Network, sample("↓ 1.2 MB/s", "↑ 80 KB/s", None)),
        (
            Widget::DeviceBattery,
            sample("85%", "MX Master 3S", Some(85)),
        ),
        (Widget::NowPlaying, sample("Midnight City", "M83", None)),
        (Widget::KeyboardLayout, sample("US", "", None)),
        (
            Widget::PersianCalendar,
            Reading {
                month: Some(MonthGrid {
                    first_weekday: 1,
                    days: 30,
                    today: 3,
                    holidays: vec![13],
                }),
                ..sample("۳ آذر ۱۴۰۵", "", None)
            },
        ),
        (Widget::Connections, sample("Wi-Fi", "No VPN", None)),
        (
            Widget::DataUsage,
            sample("2.4 GB", "↓ 2.1 GB  ↑ 310 MB", None),
        ),
        (
            Widget::AiUsage(AiTool::Claude),
            sample("1.2M", "tokens today", None),
        ),
        (
            Widget::AiUsage(AiTool::Antigravity),
            sample("29%", "Gemini week", Some(29)),
        ),
        (
            Widget::AiUsage(AiTool::Codex),
            sample("12%", "5h", Some(12)),
        ),
        (Widget::KeepAwake, sample("Off", "", None)),
        (Widget::Volume, sample("42%", "", Some(42))),
        (Widget::Clipboard, sample("Meeting notes", "3 items", None)),
        (Widget::Workspace, sample("Coding", "4 profiles", None)),
    ];
    for (widget, reading) in samples {
        sources.readings.entry(widget).or_insert(reading);
    }
}

/// A sample clipboard list, used only while the agent has no clipboard items.
fn fill_sample_clipboard(sources: &mut SwitcherSources) {
    if sources.clipboard.items.is_empty() {
        sources.clipboard.enabled = true;
        sources.clipboard.total_items = 6;
        let sample_clip =
            |id: u64, kind: ClipKind, preview: &str, pin_key: Option<char>, swatch: Option<Rgb>| {
                ClipSummary {
                    id,
                    kind,
                    preview: preview.to_owned(),
                    direction: TextDirection::Ltr,
                    source_app_id: Some("com.apple.Notes".to_owned()),
                    source_app_name: Some("Notes".to_owned()),
                    first_copied_ms: 0,
                    last_copied_ms: 0,
                    copy_count: 1,
                    byte_size: preview.len() as u64,
                    pin_key,
                    custom_title: None,
                    image_size: None,
                    file_count: 0,
                    swatch,
                    thumbnail_path: None,
                    preview_matches: Vec::new(),
                    title_matches: Vec::new(),
                    last_used_ms: None,
                }
            };
        sources.clipboard.items = vec![
            sample_clip(
                1,
                ClipKind::Text,
                "cargo test -p openlogi-core switcher_layout",
                Some('1'),
                None,
            ),
            sample_clip(
                2,
                ClipKind::Color,
                "#3B82F6",
                Some('2'),
                Some(Rgb {
                    r: 0x3B,
                    g: 0x82,
                    b: 0xF6,
                }),
            ),
            sample_clip(3, ClipKind::Link, "https://openlogi.app/docs", None, None),
            sample_clip(4, ClipKind::Text, "Meeting notes — Q4 roadmap", None, None),
            sample_clip(5, ClipKind::RichText, "Release checklist", None, None),
            sample_clip(6, ClipKind::Text, "git status --short", None, None),
        ];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_readings_fill_gaps_and_keep_real_ones() {
        let mut real = SwitcherSources::default();
        real.readings.insert(
            Widget::Cpu,
            Reading {
                primary: "5%".to_owned(),
                freshness: Freshness::Fresh,
                ..Reading::default()
            },
        );
        let filled = with_sample_readings(real);
        assert_eq!(filled.readings[&Widget::Cpu].primary, "5%");
        assert_eq!(filled.readings[&Widget::Memory].primary, "62%");
    }
}
