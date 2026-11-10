//! The designer's live feed: the agent's switcher sources, read every
//! [`POLL_EVERY`] while the window is open. An unreachable agent gives the
//! sample instead, and the stage says so.

use std::time::Duration;

use gpui::{Context, Task};
use openlogi_core::switcher_layout::{ClockStyle, Freshness, Reading, SwitcherSources, Widget};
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
                .read_with(cx, |view, _| view.icon_ids())
                .unwrap_or_default();
            let fetched = match &sender {
                Some(sender) => fetch(sender.clone(), icon_ids).await,
                None => None,
            };
            if view
                .update(cx, |view, cx| {
                    view.receive_sources(fetched);
                    cx.notify();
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
    let sample = |primary: &str, secondary: &str, percent: Option<u8>| Reading {
        primary: primary.to_owned(),
        secondary: secondary.to_owned(),
        percent,
        freshness: Freshness::Fresh,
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
    ];
    for (widget, reading) in samples {
        sources.readings.entry(widget).or_insert(reading);
    }
    sources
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
