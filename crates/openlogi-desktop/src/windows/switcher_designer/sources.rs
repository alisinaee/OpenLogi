//! The designer's live feed: the agent's switcher sources, read every
//! [`POLL_EVERY`] while the window is open. An unreachable agent gives the
//! sample instead, and the stage says so.

use std::time::Duration;

use gpui::{Context, Task};
use openlogi_core::switcher_layout::SwitcherSources;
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
